use super::*;
use crate::picker::{GainSetting, RtlProfile};
use std::fs;

fn rtl(endpoint: String) -> Selection {
    Selection::RtlTcp {
        endpoint,
        profile: RtlProfile::Tuner,
        converter_offset_hz: None,
    }
}

fn receiver(rate_hz: u32, center_hz: i64) -> Receiver {
    Receiver {
        rate_hz,
        center_hz,
        offset_hz: 24_000,
        gain: Some(GainSetting::ManualDb(19.7)),
    }
}

#[cfg(feature = "radio-template")]
#[test]
fn generic_driver_selection_opens_the_registered_receiver() {
    let selection = Selection::Driver {
        driver: "loopback".into(),
        rate_hz: 48_000,
        center_hz: 14_074_000,
        settings: serde_json::json!({"samples": 3, "i": 0.25, "q": -0.5, "start_utc": "2026-12-04T12:00:00Z"}),
    };
    let controller = Controller::default();
    let state = controller.select_source(0, selection).unwrap();
    let requested = state.requested.unwrap();
    assert_eq!(requested.source, "driver");
    assert!(!requested.live);
    assert_eq!(requested.label, "loopback");
    let cancel = Cancel::new();
    let mut source = controller
        .0
        .lock()
        .unwrap()
        .applied
        .as_ref()
        .unwrap()
        .open(&cancel)
        .unwrap();
    assert_eq!(source.info().rf_center_hz, 14_074_000);
    assert_eq!(
        source.read_block(&cancel).unwrap().unwrap().samples.len(),
        3
    );
    assert!(source.read_block(&cancel).unwrap().is_none());
}

#[cfg(feature = "audio-output")]
#[test]
fn ic7760_controller_address_is_rejected_before_probing_devices() {
    let controller = Controller::default();
    let selection = Selection::Ic7760 {
        port: "fixture".into(),
        virtual_port: "a".into(),
        baud: 19_200,
        address: 0xe0,
        ptt_method: "cat".into(),
        audio_device: "fixture".into(),
        audio_channel: 0,
        receiver: "main".into(),
        radio_scope: false,
    };
    let Err(error) = controller.select_source(0, selection) else {
        panic!("accepted the controller's address")
    };
    assert_eq!(error.code, "Config");
    assert_eq!(
        error.message,
        "Invalid radio settings. Check the port, address and baud rate."
    );
    assert_eq!(controller.status().config_revision, 0);
}

#[test]
fn selected_source_and_band_are_persisted_atomically() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("config/last-receiver.json");
    let controller = Controller::default();
    controller.configure_startup(path.clone());
    let initial = controller
        .select_source(0, rtl("127.0.0.1:1234".into()))
        .unwrap();
    let selected = controller.select_band(initial.config_revision, 40).unwrap();
    let saved = fs::read(&path).unwrap();
    let restored = Applied::restore(&path, &Cancel::new())
        .unwrap()
        .unwrap()
        .requested();
    assert_eq!(restored.source, "rtlTcp");
    assert_eq!(restored.dial_hz, 7_074_000);
    assert!(
        controller
            .select_band(selected.config_revision, 99)
            .is_err()
    );
    assert_eq!(fs::read(&path).unwrap(), saved);
    assert!(fs::read_dir(path.parent().unwrap()).unwrap().all(|entry| {
        let name = entry.unwrap().file_name().to_string_lossy().into_owned();
        name == "last-receiver.json" || name.ends_with(".lock")
    }));
}

const IC7760_MAIN: &str = "swl: true
slices: [{name: cw, mode: CW, offset_hz: 0, decoder: cw}]
source:
  type: ic7760
  port: fixture
  virtual_port: a
  baud: 19200
  address: 178
  ptt_method: cat
  audio_device: stereo
  audio_channel: 0
  receiver: main
  rate: 48000
  freq_hz: 14030000
";

fn ic7760_dual_watch() -> String {
    format!("{IC7760_MAIN}  secondary: {{receiver: sub, audio_channel: 1, freq_hz: 7030000}}\n")
}

#[test]
fn dual_watch_import_preserves_the_saved_receiver_and_allows_single_receiver_retry() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("config.yaml");
    let yaml = temp.path().join("radio.yaml");
    let controller = Controller::default().with_offline_reporter(true);
    controller.configure_startup(path.clone());
    let before = controller
        .select_source(0, rtl("127.0.0.1:1234".into()))
        .unwrap();
    let saved = fs::read(&path).unwrap();
    let import = || {
        controller.select_source(
            before.config_revision,
            Selection::File {
                config_path: yaml.clone(),
            },
        )
    };

    fs::write(&yaml, ic7760_dual_watch()).unwrap();
    let result = import();
    assert!(fs::read(&path).unwrap() == saved, "saved receiver changed");
    let error = result.err().expect("desktop accepted Dual Watch");
    assert_eq!(error.code, "Config");
    for hint in ["Dual Watch", "Main", "Sub"] {
        assert!(error.message.contains(hint), "{}", error.message);
    }
    let after = controller.snapshot();
    assert_eq!(after.config_revision, before.config_revision);
    assert_eq!(after.plan_revision, before.plan_revision);
    assert_eq!(
        serde_json::to_value(&after.requested).unwrap(),
        serde_json::to_value(&before.requested).unwrap()
    );

    fs::write(&yaml, IC7760_MAIN).unwrap();
    let selected = import().unwrap();
    assert_eq!(selected.config_revision, before.config_revision + 1);
    let requested = selected.requested.unwrap();
    assert_eq!(requested.source, "ic7760");
    assert_eq!(requested.dial_hz, 14_030_000);
    let saved = SettingsFile::load(&path).unwrap().settings;
    assert_eq!(saved.imported_config, Some(yaml));
    assert!(matches!(
        saved.source,
        Some(tdigi_core::config::Source::Ic7760 {
            receiver, audio_channel: 0, freq_hz: 14_030_000, secondary: None, ..
        }) if receiver == "main"
    ));
}

#[test]
fn dual_watch_reload_preserves_the_external_file_and_active_plan() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("config.yaml");
    let controller = Controller::default().with_offline_reporter(true);
    controller.configure_startup(path.clone());
    let before = controller
        .select_source(0, rtl("127.0.0.1:1234".into()))
        .unwrap();
    let external = ic7760_dual_watch();
    fs::write(&path, &external).unwrap();
    let error = controller.reload_settings().unwrap_err();
    assert!(error.message.contains("Dual Watch"), "{}", error.message);
    assert_eq!(fs::read_to_string(&path).unwrap(), external);
    let after = controller.snapshot();
    assert_eq!(after.config_revision, before.config_revision);
    assert_eq!(after.plan_revision, before.plan_revision);
    assert_eq!(after.requested.as_ref().unwrap().source, "rtlTcp");
}

#[test]
fn band_presets_decode_multiple_modes_on_the_same_receiver() {
    let controller = Controller::default();
    let selected = controller
        .select_source(0, rtl("127.0.0.1:1234".into()))
        .unwrap();
    let requested = selected.requested.as_ref().unwrap();
    if tdigi_core::js8::available() {
        assert!(
            requested
                .slices
                .iter()
                .any(|slice| slice.mode == "JS8Call" && slice.dial_hz == 14_078_000)
        );
    } else {
        assert_eq!(requested.planned_slices.len(), 1);
        let js8 = &requested.planned_slices[0];
        assert_eq!(js8.mode, "JS8Call");
        assert_eq!(js8.dial_hz, 14_078_000);
        assert!(matches!(
            js8.inactive_reason,
            Some(tdigi_core::config::InactiveReason::MissingJs8Helpers)
        ));
    }
    let dials = || {
        let inner = controller.0.lock().unwrap();
        let config = &inner.applied.as_ref().unwrap().config;
        let (_, center) = config.source.rate_and_center();
        config
            .slices
            .iter()
            .map(|slice| (slice.mode, slice.offset_hz, center + slice.offset_hz))
            .collect::<Vec<_>>()
    };
    use tdigi_core::decoder::Mode;
    let dials = || {
        dials()
            .into_iter()
            .filter(|(mode, _, _)| *mode != Mode::Js8)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        dials(),
        vec![
            (Mode::Ft8, 24_000, 14_074_000),
            (Mode::Ft4, 30_000, 14_080_000),
            (Mode::Cw, 9_300, 14_059_300),
            (Mode::Rtty, 33_000, 14_083_000),
            (Mode::Psk31, 20_000, 14_070_000),
            (Mode::Olivia, 57_000, 14_107_000),
        ]
    );
    let selected = controller
        .set_receiver(selected.config_revision, receiver(240_000, 7_050_000))
        .unwrap();
    assert_eq!(
        dials(),
        vec![
            (Mode::Ft8, 24_000, 7_074_000),
            (Mode::Ft4, -2_500, 7_047_500),
            (Mode::Cw, -20_700, 7_029_300),
            (Mode::Rtty, -5_000, 7_045_000),
            (Mode::Psk31, 20_000, 7_070_000),
            (Mode::Olivia, 22_000, 7_072_000),
        ]
    );
    controller
        .set_receiver(selected.config_revision, receiver(240_000, 14_050_000))
        .unwrap();
    assert_eq!(
        dials(),
        vec![
            (Mode::Ft8, 24_000, 14_074_000),
            (Mode::Ft4, 30_000, 14_080_000),
            (Mode::Cw, 9_300, 14_059_300),
            (Mode::Rtty, 33_000, 14_083_000),
            (Mode::Psk31, 20_000, 14_070_000),
            (Mode::Olivia, 57_000, 14_107_000),
        ]
    );
}

#[test]
fn ic7760_selection_keeps_only_working_frequencies_on_the_radio_dial() {
    use tdigi_core::{
        config::{Config, Slice, Source},
        decoder::{Depth, Mode},
    };

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.yaml");
    let mut settings = Settings::default();
    settings.decode.depth = Depth::Deep;
    for (dial, mode) in [
        (14_074_000, Mode::Ft8),
        (14_080_000, Mode::Ft4),
        (14_059_300, Mode::Cw),
        (7_047_500, Mode::Ft4),
        (7_074_001, Mode::Ft8),
    ] {
        let source = Source::Ic7760 {
            port: "fixture".into(),
            virtual_port: "a".into(),
            baud: 19200,
            address: 0xb2,
            ptt_method: "cat".into(),
            audio_device: "stereo".into(),
            audio_channel: 1,
            receiver: "sub".into(),
            rate: 48_000,
            freq_hz: dial,
            secondary: None,
            radio_scope: false,
        };
        let initial = Config::new(
            source,
            vec![Slice {
                name: "ft8".into(),
                mode: Mode::Ft8,
                offset_hz: 0,
                decoder: "jt9".into(),
            }],
        );
        let plan = Applied::from_config(initial, None, &Cancel::new()).unwrap();
        let (selected, candidate) = select_runtime(&settings, plan).unwrap();
        assert_eq!(selected.requested().dial_hz, dial);
        SettingsFile::load(&path).unwrap().save(candidate).unwrap();
        settings = Settings::load(&path, true).unwrap();
        let restored = settings.runtime().unwrap();
        assert_eq!(restored.depth, Depth::Deep);
        assert!(matches!(&restored.source,
            Source::Ic7760 { freq_hz, receiver, audio_channel: 1, .. }
            if *freq_hz == dial && receiver == "sub"));
        assert_eq!(restored.slices.len(), 1);
        assert_eq!(restored.slices[0].mode, mode);
        assert_eq!(restored.slices[0].offset_hz, 0);
        if dial == 14_080_000 {
            let mut edited = settings.clone();
            edited.decode.hidden_modes.push(Mode::Ft4);
            assert!(edited.runtime().is_err());
            edited.decode.hidden_modes.clear();
            edited.working_frequencies.push(WorkingFrequency {
                region: 3,
                meters: 20,
                mode: Mode::Ft4,
                dial_hz: dial,
                enabled: false,
            });
            assert!(edited.runtime().is_err());
            edited.working_frequencies[0].enabled = true;
            edited.working_frequencies[0].dial_hz += 500;
            assert!(edited.runtime().is_err());
        }
    }
}

#[test]
fn loaded_multi_slice_plan_preserves_secondary_offsets() {
    let controller = Controller::default();
    let root = tempfile::tempdir().unwrap();
    let yaml = root.path().join("multi.yaml");
    fs::write(
        &yaml,
        include_str!("../../../../examples/m1-file.yaml").replace(
            "decoder: jt9}]",
            "decoder: jt9}, {name: custom, mode: FT4, offset_hz: 31000, decoder: jt9}]",
        ),
    )
    .unwrap();
    let selected = controller
        .select_source(0, Selection::File { config_path: yaml })
        .unwrap();
    controller
        .set_receiver(
            selected.config_revision,
            Receiver {
                rate_hz: 240_000,
                center_hz: 14_050_000,
                offset_hz: 20_000,
                gain: None,
            },
        )
        .unwrap();
    let inner = controller.0.lock().unwrap();
    let slices = &inner.applied.as_ref().unwrap().config.slices;
    assert_eq!(slices[0].offset_hz, 20_000);
    assert_eq!(slices[1].name, "custom");
    assert_eq!(slices[1].mode, tdigi_core::decoder::Mode::Ft4);
    assert_eq!(slices[1].offset_hz, 31_000);
}

#[test]
fn picker_applies_receive_plans_atomically_and_locks_swl() {
    let controller = Controller::default();
    let selected = controller
        .select_source(0, rtl("127.0.0.1:1234".into()))
        .unwrap();
    assert!(selected.swl_locked);
    assert_eq!(selected.requested.unwrap().dial_hz, 14_074_000);
    let changed = controller
        .set_receiver(selected.config_revision, receiver(240_000, 7_050_000))
        .unwrap();
    assert!(changed.swl_locked);
    assert_eq!(changed.requested.unwrap().dial_hz, 7_074_000);
    assert!(
        controller
            .set_receiver(selected.config_revision, receiver(240_000, 14_050_000))
            .is_err()
    );
    assert!(
        controller
            .start_selected(selected.config_revision, None, PathBuf::new())
            .is_err()
    );
    assert!(
        controller
            .set_receiver(changed.config_revision, receiver(400_000, 14_050_000))
            .is_err()
    );
    let after = controller.snapshot();
    assert_eq!(after.config_revision, changed.config_revision);
    assert_eq!(after.requested.as_ref().unwrap().center_hz, 7_050_000);

    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("powered.yaml");
    fs::write(
        &path,
        include_str!("../../../../examples/m1-rtl-tcp.yaml")
            .replace("bias_tee: false", "bias_tee: true"),
    )
    .unwrap();
    let rejection = controller
        .select_source(after.config_revision, Selection::File { config_path: path })
        .err()
        .unwrap();
    assert_eq!(rejection.field, Some("biasTee"));
    assert_eq!(controller.snapshot().config_revision, after.config_revision);

    let injected = serde_json::json!({"type":"rtlTcp","endpoint":"127.0.0.1:1234","profile":"tuner","swl":false});
    assert!(serde_json::from_value::<Selection>(injected).is_err());
}

#[test]
fn applied_receiver_reports_direct_sampling_only_for_direct_q() {
    let controller = Controller::default();
    for profile in ["directQ", "tuner", "converter"] {
        let selection = serde_json::json!({"type":"rtlTcp", "endpoint":"127.0.0.1:1234", "profile":profile,
            "converterOffsetHz": if profile == "converter" { 125_000_000 } else { 0 }});
        let selected = controller
            .select_source(
                controller.snapshot().config_revision,
                serde_json::from_value(selection).unwrap(),
            )
            .unwrap();
        let requested = serde_json::to_value(selected.requested.unwrap()).unwrap();
        assert_eq!(requested["directSampling"], profile == "directQ");
    }
}

#[test]
fn close_waits_for_probe_and_blocks_concurrent_start() {
    let controller = Controller::default();
    let probe = controller.reserve_probe(Some(0)).unwrap();
    assert!(controller.working());
    assert!(controller.list_sources().is_err());
    assert!(controller.start_selected(0, None, PathBuf::new()).is_err());
    controller.close();
    assert!(probe.cancel.is_cancelled());
    drop(probe);
    assert!(!controller.working());
    assert!(
        controller
            .select_source(0, rtl("127.0.0.1:1234".into()))
            .is_err()
    );
}

#[cfg(not(feature = "soapy"))]
#[test]
fn native_unavailable_keeps_file_and_network_sources_usable() {
    let controller = Controller::default();
    let scan = controller.list_sources().unwrap();
    assert!(!scan.soapy_available);
    assert!(scan.devices.is_empty());
    let err = controller
        .select_source(
            0,
            Selection::Soapy {
                id: "1/0".into(),
                channel: 0,
            },
        )
        .err()
        .unwrap();
    assert_eq!(err.code, "Unavailable");
    assert!(err.message.contains("rtl_tcp"));
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("replay.yaml");
    fs::write(&path, include_str!("../../../../examples/m1-file.yaml")).unwrap();
    let file = controller
        .select_source(0, Selection::File { config_path: path })
        .unwrap();
    assert!(file.swl_locked);
    assert_eq!(file.requested.unwrap().source, "file");
    let network = controller
        .select_source(file.config_revision, rtl("127.0.0.1:1234".into()))
        .unwrap();
    assert_eq!(network.requested.unwrap().source, "rtlTcp");
}

#[cfg(all(any(target_os = "linux", target_os = "macos"), feature = "soapy"))]
mod native {
    use super::*;
    use std::{
        env,
        io::{Read, Write},
        net::TcpListener,
    };
    mod fixture {
        include!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../tdigi-cli/tests/soapy/harness.rs"
        ));
    }

    fn wait_for(controller: &Controller, phase: Phase) -> Snapshot {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let state = controller.snapshot();
            if state.phase == phase {
                return state;
            }
            assert!(
                state.phase != Phase::Failed && Instant::now() < deadline,
                "expected {phase:?}, got {:?}: {:?}",
                state.phase,
                state.last_error
            );
            thread::sleep(Duration::from_millis(3));
        }
    }

    fn stream_id(scan: &Scan) -> String {
        let json = serde_json::to_value(scan).unwrap();
        json["devices"]
            .as_array()
            .unwrap()
            .iter()
            .find(|d| d["serial"] == "stream-stall" && d["driver"] == "tdigi_fixture")
            .unwrap()["id"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    fn soapy(id: &str) -> Selection {
        Selection::Soapy {
            id: id.into(),
            channel: 0,
        }
    }

    fn exercise(dir: &Path) {
        let yaml = dir.join("file.yaml");
        fs::write(
            &yaml,
            include_str!("../../../../examples/m1-file.yaml")
                .replace("../demo-iq/sample.cf32", "sample.cf32"),
        )
        .unwrap();
        let decoder = dir.join("jt9");
        crate::test_script::write(
            &decoder,
            "#!/bin/sh\n[ \"$1\" = --help ] && exit 0\nexit 91\n",
        );
        let controller = Controller::default();
        let scan = controller.list_sources().unwrap();
        let json = serde_json::to_value(&scan).unwrap();
        let lite = json["devices"]
            .as_array()
            .unwrap()
            .iter()
            .find(|d| d["serial"] == "v4l")
            .unwrap();
        let label = "RTL-SDR Blog V4 Lite — tuner mode, bias tee off";
        assert_eq!(lite["label"], label);
        assert_eq!(lite["model"], "blogV4Lite");
        let selected = controller
            .select_source(0, soapy(lite["id"].as_str().unwrap()))
            .unwrap();
        assert!(selected.requested.unwrap().label.contains(label));
        let saved = serde_json::to_value(controller.settings_view()).unwrap();
        assert_eq!(saved["soapyModel"], lite["model"]);
        assert_eq!(saved["settings"]["source"]["serial"], lite["serial"]);
        let expired = stream_id(&scan);
        let device = stream_id(&controller.list_sources().unwrap());
        assert_eq!(
            controller
                .select_source(selected.config_revision, soapy(&expired))
                .err()
                .unwrap()
                .code,
            "StaleDevice"
        );
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let endpoint = listener.local_addr().unwrap().to_string();
        let mut previous = 0;
        for _ in 0..50 {
            let file = controller
                .select_source(
                    controller.snapshot().config_revision,
                    Selection::File {
                        config_path: yaml.clone(),
                    },
                )
                .unwrap();
            let start = controller
                .start_selected(file.config_revision, Some(decoder.clone()), dir.to_owned())
                .unwrap();
            assert!(
                start.session_id > previous
                    && controller.snapshot().records.is_empty()
                    && start.last_error.is_none()
            );
            let finished = wait_for(&controller, Phase::Finished);
            assert_eq!(finished.counters.as_ref().unwrap().captured_samples, 3001);
            assert_eq!(
                finished.effective.as_ref().unwrap().readback,
                "fileMetadata"
            );

            let network = controller
                .select_source(file.config_revision, rtl(endpoint.clone()))
                .unwrap();
            let plan = controller
                .set_receiver(network.config_revision, receiver(240_000, 7_050_000))
                .unwrap();
            let start = controller
                .start_selected(plan.config_revision, Some(decoder.clone()), dir.to_owned())
                .unwrap();
            thread::scope(|scope| {
                let peer = scope.spawn(|| {
                    let (mut stream, _) = listener.accept().unwrap();
                    stream
                        .set_read_timeout(Some(Duration::from_secs(5)))
                        .unwrap();
                    stream.write_all(b"RTL0\0\0\0\0\0\0\0\0").unwrap();
                    let mut commands = [0; 35]; // seven tuner commands with manual gain
                    stream.read_exact(&mut commands).unwrap();
                    stream
                        .write_all(&vec![128; 2 * (240_000 + 16_384)])
                        .unwrap();
                    assert_eq!(stream.read(&mut [0]).unwrap(), 0);
                });
                let running = wait_for(&controller, Phase::Running);
                assert!(running.swl_locked);
                assert!(running.records.is_empty() && running.last_error.is_none());
                assert_eq!(running.effective.as_ref().unwrap().readback, "requested");
                controller.stop(start.session_id);
                wait_for(&controller, Phase::Idle);
                peer.join().unwrap();
            });
            let native = controller
                .select_source(plan.config_revision, soapy(&device))
                .unwrap();
            let failed = controller.set_receiver(
                native.config_revision,
                Receiver {
                    gain: Some(GainSetting::ManualDb(100.0)),
                    ..receiver(240_000, 14_050_000)
                },
            );
            assert!(failed.is_err());
            let plan = controller
                .set_receiver(native.config_revision, receiver(240_000, 14_050_000))
                .unwrap();
            let start = controller
                .start_selected(plan.config_revision, Some(decoder.clone()), dir.to_owned())
                .unwrap();
            let running = wait_for(&controller, Phase::Running);
            assert!(running.swl_locked);
            let effective = running.effective.as_ref().unwrap();
            assert_eq!(effective.readback, "driver");
            assert_eq!(effective.rate_hz, 240_000);
            assert_eq!(effective.gain_db, Some(19.7));
            assert_eq!(controller.stop(previous).phase, Phase::Running);
            controller.stop(start.session_id);
            let idle = wait_for(&controller, Phase::Idle);
            assert!(idle.records.is_empty() && idle.last_error.is_none());
            previous = start.session_id;
        }
        let log = fs::read_to_string(dir.join("stream-stall.log")).unwrap();
        let count = |event: &str| log.lines().filter(|s| *s == event).count();
        assert_eq!(count("make"), count("unmake"));
        assert_eq!(count("activate"), 50);
        assert_eq!(count("deactivate"), 50);
    }

    #[test]
    fn startup_detects_blog_restores_plan_and_fails_once_for_busy_or_missing() {
        let Some(dir) = env::var_os("TDIGI_TEST_SOAPY_DIR") else {
            let temp = tempfile::tempdir().unwrap();
            fs::write(temp.path().join("sample.cf32"), vec![0u8; 3001 * 8]).unwrap();
            fixture::run_isolated(
                temp.path(),
                "controller::picker_tests::native::startup_detects_blog_restores_plan_and_fails_once_for_busy_or_missing",
            );
            return;
        };
        let dir = Path::new(&dir);
        let resource = dir.join("decoders/ws");
        fs::create_dir_all(&resource).unwrap();
        let decoder = resource.join(discovery::BASENAME);
        crate::test_script::write(&decoder, "#!/bin/sh\necho '<DecodeFinished> 0 0 0'\n");
        let config = dir.join("startup/last-receiver.json");
        let controller = Controller::default();
        controller.configure_startup(config.clone());
        controller.auto_start(dir.into()).unwrap();
        let running = wait_for(&controller, Phase::Running);
        assert!(
            running
                .requested
                .as_ref()
                .unwrap()
                .label
                .contains("RTL-SDR Blog V4 Lite")
        );
        assert_eq!(running.effective.as_ref().unwrap().center_hz, 14_050_000);
        assert!(config.is_file());
        controller.stop(running.session_id);
        wait_for(&controller, Phase::Idle);

        // Store a different source and centre, then start a fresh controller from disk.
        let scan = controller.list_sources().unwrap();
        let json = serde_json::to_value(scan).unwrap();
        let id = json["devices"]
            .as_array()
            .unwrap()
            .iter()
            .find(|d| d["serial"] == "retune-ok")
            .unwrap()["id"]
            .as_str()
            .unwrap();
        let selected = controller
            .select_source(controller.status().config_revision, soapy(id))
            .unwrap();
        controller
            .set_receiver(selected.config_revision, receiver(240_000, 7_050_000))
            .unwrap();
        let mut cw = Applied::restore(&config, &Cancel::new()).unwrap().unwrap();
        cw.config.slices.truncate(1);
        cw.config.slices[0].mode = tdigi_core::decoder::Mode::Cw;
        cw.config.slices[0].decoder = "cw".into();
        cw.persist(&config).unwrap();
        let restored = Controller::default();
        restored.configure_startup(config.clone());
        restored.auto_start(dir.into()).unwrap();
        let running = wait_for(&restored, Phase::Running);
        assert!(
            running
                .requested
                .as_ref()
                .unwrap()
                .label
                .contains("retune-ok")
        );
        assert_eq!(running.effective.as_ref().unwrap().dial_hz, 7_074_000);
        assert!(
            running
                .effective
                .as_ref()
                .unwrap()
                .decoder_path
                .as_os_str()
                .is_empty()
        );
        let id = running.session_id;
        restored.select_band(running.config_revision, 20).unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let state = restored.snapshot();
            assert_eq!(state.phase, Phase::Running, "{:?}", state.last_error);
            assert_eq!(state.session_id, id);
            if !state.retuning && state.effective.as_ref().unwrap().dial_hz == 14_074_000 {
                assert_eq!(
                    state.effective.as_ref().unwrap().decoder_path,
                    decoder.canonicalize().unwrap()
                );
                assert!(!state.decoding_paused);
                break;
            }
            assert!(Instant::now() < deadline);
            thread::sleep(Duration::from_millis(10));
        }
        restored.stop(id);
        wait_for(&restored, Phase::Idle);
        let restored_config = Applied::restore(&config, &Cancel::new()).unwrap().unwrap();
        assert_eq!(restored_config.requested().dial_hz, 14_074_000);
        assert!(
            fs::read_to_string(dir.join("retune-ok.log"))
                .unwrap()
                .contains("RF 14050000")
        );

        // A mismatched hardware readback invalidates the old live state but
        // keeps the attempted band as the next editable request.
        let profile = dir.join("failed-retune/config.yaml");
        let bad = Controller::default().with_settings_smoke(true);
        bad.configure_startup(profile.clone());
        let scan = serde_json::to_value(bad.list_sources().unwrap()).unwrap();
        let id = scan["devices"]
            .as_array()
            .unwrap()
            .iter()
            .find(|d| d["serial"] == "retune-bad")
            .unwrap()["id"]
            .as_str()
            .unwrap();
        let selected = bad.select_source(0, soapy(id)).unwrap();
        bad.start_selected(selected.config_revision, None, dir.into())
            .unwrap();
        let running = wait_for(&bad, Phase::Running);
        bad.select_band(running.config_revision, 40).unwrap();
        let failed = wait_for(&bad, Phase::Failed);
        assert!(failed.effective.is_none());
        assert!(
            failed
                .session_requested
                .as_ref()
                .unwrap()
                .slices
                .iter()
                .all(|s| !s.decoder_available)
        );
        assert_eq!(failed.requested.as_ref().unwrap().dial_hz, 7_074_000);
        let mut preferences = bad.settings_view().settings;
        preferences.station.antenna = "Dipole".into();
        bad.apply_settings(failed.config_revision, preferences)
            .unwrap();
        let saved = SettingsFile::load(&profile).unwrap().settings;
        assert_eq!(saved.station.antenna, "Dipole");
        assert!(matches!(
            saved.receive_plan,
            Some(ReceivePlan::Band { meters: 20 })
        ));
        assert_eq!(saved.source.unwrap().rate_and_center().1, 14_050_000);

        bad.start_selected(bad.status().config_revision, None, dir.into())
            .unwrap();
        let retry = wait_for(&bad, Phase::Running);
        assert_eq!(retry.effective.as_ref().unwrap().dial_hz, 7_074_000);
        bad.stop(retry.session_id);
        let idle = wait_for(&bad, Phase::Idle);
        bad.set_receiver(idle.config_revision, receiver(240_000, 7_050_000))
            .unwrap();
        let saved = SettingsFile::load(&profile).unwrap().settings;
        assert!(matches!(
            saved.receive_plan,
            Some(ReceivePlan::Band { meters: 40 })
        ));
        assert_eq!(saved.source.unwrap().rate_and_center().1, 7_050_000);

        // Missing saved device: retain the selection on disk, fail once, no fallback or retry.
        fs::write(dir.join("autostart-none"), []).unwrap();
        let missing = Controller::default();
        missing.configure_startup(config.clone());
        let failed = missing.auto_start(dir.into()).unwrap();
        assert_eq!(failed.phase, Phase::Failed);
        let sequence = failed.sequence;
        assert_eq!(missing.auto_start(dir.into()).unwrap().sequence, sequence);
        let idle = Controller::default();
        idle.configure_startup(dir.join("absent.json"));
        assert_eq!(idle.auto_start(dir.into()).unwrap().phase, Phase::Idle);
        fs::remove_file(dir.join("autostart-none")).unwrap();
        fs::write(dir.join("autostart-busy"), []).unwrap();
        let busy = Controller::default();
        busy.configure_startup(dir.join("busy.json"));
        let failed = busy.auto_start(dir.into()).unwrap();
        assert_eq!(failed.phase, Phase::Failed);
        assert_eq!(
            busy.auto_start(dir.into()).unwrap().sequence,
            failed.sequence
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    #[ignore = "macOS packaging runs this with the weak-linked SoapySDR library removed"]
    fn missing_soapy_runtime_keeps_receiver_selection_available() {
        use tdigi_core::source::soapy::{self, MISSING_RUNTIME};

        assert!(!soapy::runtime_available());
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("station.yaml");
        let controller = Controller::default().with_offline_reporter(true);
        controller.configure_startup(path.clone());
        let failed = controller.auto_start(temp.path().into()).unwrap();
        assert_eq!(failed.phase, Phase::Failed);
        let startup = failed.last_error.unwrap();
        assert_eq!(startup.code, "Probe");
        assert_eq!(startup.message, MISSING_RUNTIME);

        let scan = controller.list_sources().err().expect("missing runtime");
        assert_eq!(scan.code, "Probe");
        assert_eq!(scan.message, MISSING_RUNTIME);
        let cancel = Cancel::new();
        assert_eq!(
            soapy::resolve("rtlsdr", "saved", &cancel)
                .unwrap_err()
                .to_string(),
            MISSING_RUNTIME
        );
        assert_eq!(
            soapy::explain_empty_scan().as_deref(),
            Some(MISSING_RUNTIME)
        );

        cancel.cancel();
        assert!(
            soapy::enumerate(&cancel)
                .unwrap_err()
                .is::<tdigi_core::Cancelled>()
        );
        assert!(!path.exists());
        let selected = controller
            .select_source(failed.config_revision, rtl("127.0.0.1:1234".into()))
            .unwrap();
        assert_eq!(selected.requested.unwrap().source, "rtlTcp");
        assert!(path.is_file());
    }

    #[test]
    fn stop_during_live_band_decoder_discovery() {
        check_band_probe(
            false,
            "controller::picker_tests::native::stop_during_live_band_decoder_discovery",
        );
    }

    #[test]
    fn stop_during_first_band_decoder_discovery() {
        check_band_probe(
            true,
            "controller::picker_tests::native::stop_during_first_band_decoder_discovery",
        );
    }

    fn check_band_probe(start_on_cw: bool, test: &str) {
        let Some(dir) = env::var_os("TDIGI_TEST_SOAPY_DIR") else {
            let temp = tempfile::tempdir().unwrap();
            fs::write(temp.path().join("sample.cf32"), vec![0u8; 3001 * 8]).unwrap();
            fixture::run_isolated(temp.path(), test);
            return;
        };
        let dir = Path::new(&dir);
        let decoder = discovery::tests::create(&dir.join("active-jt9"));
        let bundled = dir.join("decoders/ws").join(discovery::BASENAME);
        fs::create_dir_all(bundled.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(&decoder, &bundled).unwrap();
        fs::write(
            &decoder,
            r#"#!/bin/sh
if [ "$1" = --help ] && [ -f "$0.hold" ]; then
    echo probe >> "$0.ready"
    exec sleep 30
fi
echo '<DecodeFinished> 0 0 0'
"#,
        )
        .unwrap();
        let profile = dir.join("config.yaml");
        let controller = Controller::default().with_offline_reporter(true);
        controller.configure_startup(profile.clone());
        let scan = serde_json::to_value(controller.list_sources().unwrap()).unwrap();
        let device = scan["devices"]
            .as_array()
            .unwrap()
            .iter()
            .find(|d| d["serial"] == "retune-ok")
            .unwrap();
        let selected = controller
            .select_source(0, soapy(device["id"].as_str().unwrap()))
            .unwrap();
        let controller = if start_on_cw {
            let mut cw = Applied::restore(&profile, &Cancel::new()).unwrap().unwrap();
            cw.config.slices.truncate(1);
            cw.config.slices[0].mode = tdigi_core::decoder::Mode::Cw;
            cw.config.slices[0].decoder = "cw".into();
            cw.persist(&profile).unwrap();
            let restored = Controller::default().with_offline_reporter(true);
            restored.configure_startup(profile.clone());
            restored.auto_start(dir.into()).unwrap();
            restored
        } else {
            controller
                .start_selected(selected.config_revision, None, dir.into())
                .unwrap();
            controller
        };
        let saved = fs::read(&profile).unwrap();
        let running = wait_for(&controller, Phase::Running);
        let revision = running.config_revision;
        if start_on_cw {
            assert!(
                running
                    .effective
                    .as_ref()
                    .unwrap()
                    .decoder_path
                    .as_os_str()
                    .is_empty()
            );
        } else {
            assert_eq!(running.effective.as_ref().unwrap().decoder_path, decoder);
            // A new decoder appearing at the discovery location must not take
            // over a running session when its selected executable disappears.
            fs::remove_file(&bundled).unwrap();
            discovery::tests::create(&bundled);
            let backup = dir.join("saved-helper");
            fs::rename(&decoder, &backup).unwrap();
            controller.select_band(revision, 40).unwrap();
            let deadline = Instant::now() + Duration::from_secs(5);
            while controller.status().retuning {
                assert!(Instant::now() < deadline);
                thread::sleep(Duration::from_millis(5));
            }
            let rejected = controller.status();
            assert_eq!(rejected.phase, Phase::Running);
            assert_eq!(rejected.effective.as_ref().unwrap().dial_hz, 14_074_000);
            assert!(rejected.last_error.unwrap().message.contains("active-jt9"));
            assert_eq!(fs::read(&profile).unwrap(), saved);
            fs::rename(backup, &decoder).unwrap();
            #[cfg(feature = "audio-output")]
            assert!(
                controller
                    .transmit_context(revision, running.session_id, tdigi_core::decoder::Mode::Ft8)
                    .is_ok()
            );
        }
        let marker = decoder.with_extension("ready");
        fs::write(decoder.with_extension("hold"), []).unwrap();
        let idle = thread::scope(|scope| {
            let probe = scope.spawn(|| {
                let deadline = Instant::now() + Duration::from_secs(5);
                while fs::read_to_string(&marker).unwrap_or_default().is_empty() {
                    assert!(Instant::now() < deadline, "jt9 probe did not start");
                    thread::sleep(Duration::from_millis(5));
                }
                Instant::now()
            });
            let accepted = controller.select_band(revision, 40).unwrap();
            let started = probe.join().unwrap();
            let during = controller.snapshot();
            #[cfg(feature = "audio-output")]
            let arm = controller.transmit_context(
                revision,
                running.session_id,
                tdigi_core::decoder::Mode::Ft8,
            );
            let stopping = controller.stop(running.session_id);
            let idle = wait_for(&controller, Phase::Idle);
            // Stop must interrupt the live probe before its two-second timeout.
            assert!(
                started.elapsed() < Duration::from_secs(1),
                "Band selection or Stop waited for jt9 discovery"
            );
            assert!(accepted.retuning && during.retuning);
            assert_eq!(during.phase, Phase::Running);
            assert_eq!(during.effective.as_ref().unwrap().dial_hz, 14_074_000);
            assert_eq!(
                during.listen.as_ref().unwrap().rf_epoch,
                running.listen.as_ref().unwrap().rf_epoch
            );
            #[cfg(feature = "audio-output")]
            assert!(arm.is_err());
            assert_eq!(stopping.phase, Phase::Stopping);
            idle
        });
        assert!(!idle.retuning && idle.last_error.is_none());
        assert_eq!(idle.config_revision, revision);
        assert_eq!(idle.requested.as_ref().unwrap().dial_hz, 14_074_000);
        assert_eq!(fs::read_to_string(marker).unwrap(), "probe\n");
        assert_eq!(fs::read(profile).unwrap(), saved);
        let log = fs::read_to_string(dir.join("retune-ok.log")).unwrap();
        assert_eq!(
            log.lines()
                .filter(|line| line.starts_with("RF "))
                .collect::<Vec<_>>(),
            ["RF 14050000"]
        );
    }

    #[test]
    fn empty_scan_names_rejected_plugins_but_not_missing_hardware() {
        let Some(dir) = env::var_os("TDIGI_TEST_SOAPY_DIR") else {
            let temp = tempfile::tempdir().unwrap();
            fixture::run_isolated(
                temp.path(),
                "controller::picker_tests::native::empty_scan_names_rejected_plugins_but_not_missing_hardware",
            );
            return;
        };
        let dir = Path::new(&dir);
        fs::write(dir.join("enumerate-none"), []).unwrap();
        let controller = Controller::default();
        let scan = serde_json::to_value(controller.list_sources().unwrap()).unwrap();
        assert_eq!(scan["devices"].as_array().unwrap().len(), 0);

        fs::write(dir.join("brokenSupport.so"), b"not a shared library").unwrap();
        let error = controller.list_sources().err().unwrap();
        assert_eq!(error.code, "Probe");
        assert!(
            error.message.contains("brokenSupport.so"),
            "{}",
            error.message
        );
        assert!(
            !error.message.contains("fixtureSupport.so"),
            "{}",
            error.message
        );

        fs::remove_file(dir.join("enumerate-none")).unwrap();
        let scan = serde_json::to_value(controller.list_sources().unwrap()).unwrap();
        assert!(
            !scan["devices"].as_array().unwrap().is_empty(),
            "a rejected plugin must not hide devices from the working ones"
        );
    }

    #[test]
    fn ordered_source_switches() {
        if let Some(dir) = env::var_os("TDIGI_TEST_SOAPY_DIR") {
            exercise(Path::new(&dir));
            return;
        }
        let temp = tempfile::tempdir().unwrap();
        fs::write(temp.path().join("sample.cf32"), vec![0u8; 3001 * 8]).unwrap();
        fixture::run_isolated(
            temp.path(),
            "controller::picker_tests::native::ordered_source_switches",
        );
    }
}

#[test]
fn band_presets_apply_supported_slices_and_preserve_swl() {
    let controller = Controller::default();
    let mut selected = controller
        .select_source(0, rtl("127.0.0.1:1234".into()))
        .unwrap();
    for band in tdigi_core::bands::PRESETS {
        selected = controller
            .select_band(selected.config_revision, band.meters)
            .unwrap();
        let plan = selected.requested.as_ref().unwrap();
        assert!(selected.swl_locked);
        assert_eq!(plan.center_hz, band.center_hz);
        assert_eq!(plan.rate_hz, tdigi_core::bands::PRESET_RATE);
        assert_eq!(plan.dial_hz, band.ft8_hz);
        let ft4 = plan
            .slices
            .iter()
            .find(|s| s.mode == "FT4")
            .map(|s| s.dial_hz);
        assert_eq!(ft4, band.ft4_hz);
        assert_eq!(
            plan.slices.len(),
            5 + usize::from(band.ft4_hz.is_some())
                + usize::from(band.js8_hz.is_some() && tdigi_core::js8::available())
        );
        assert!(plan.slices.iter().all(|slice| !slice.decoder_available));
        let cw = plan.slices.iter().find(|slice| slice.mode == "CW").unwrap();
        assert!(!cw.decoder_available);
        assert_eq!(cw.decoder, "cw");
        assert_eq!(cw.dial_hz + tdigi_core::bands::CW_AUDIO_HZ, band.cw_hz);
        assert_eq!(plan.center_hz + cw.offset_hz, cw.dial_hz);
    }
    assert!(
        controller
            .select_band(selected.config_revision, 99)
            .is_err()
    );
    assert_eq!(
        controller.status().config_revision,
        selected.config_revision
    );
}

#[test]
fn settings_apply_resolves_ft4_only_and_rejects_empty_or_invalid_plan() {
    use tdigi_core::{decoder::Mode, settings::WorkingFrequency};
    let controller = Controller::default();
    let initial = controller
        .select_source(0, rtl("127.0.0.1:1234".into()))
        .unwrap();
    let mut candidate = controller.0.lock().unwrap().settings.clone();
    candidate.decode.hidden_modes = vec![Mode::Js8, Mode::Rtty, Mode::Psk31, Mode::Olivia];
    for (mode, dial_hz, enabled) in [
        (Mode::Ft8, 14_074_000, false),
        (Mode::Ft4, 14_080_500, true),
        (Mode::Cw, 14_059_300, false),
    ] {
        candidate.working_frequencies.push(WorkingFrequency {
            region: 3,
            meters: 20,
            mode,
            dial_hz,
            enabled,
        });
    }
    controller
        .apply_settings(initial.config_revision, candidate.clone())
        .unwrap();
    let status = controller.snapshot();
    let requested = status.requested.as_ref().unwrap();
    assert_eq!(requested.slices.len(), 1);
    assert_eq!(requested.slices[0].mode, "FT4");
    assert_eq!(requested.slices[0].dial_hz, 14_080_500);
    assert_eq!(requested.slices[0].offset_hz, 30_500);
    candidate.working_frequencies[1].enabled = false;
    assert!(
        controller
            .apply_settings(status.config_revision, candidate)
            .is_err()
    );
    assert_eq!(
        controller.snapshot().config_revision,
        status.config_revision
    );
    assert_eq!(
        controller.snapshot().requested.as_ref().unwrap().dial_hz,
        14_080_500
    );
}

#[test]
fn enabling_wsjtx_mid_session_announces_quiet_slices_in_session_order() {
    use tdigi_core::{
        decoder::{Mode, Provenance},
        session::SlicePhase,
        wsjt_udp::{encode, parse_decode},
    };

    let listener = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    listener
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let receive = || {
        let mut buf = [0; 2048];
        let len = listener.recv(&mut buf).expect("WSJT-X datagram");
        buf[..len].to_vec()
    };
    let controller = Controller::default().with_offline_reporter(true);
    let selected = controller
        .select_source(0, rtl("127.0.0.1:1234".into()))
        .unwrap();
    // The actual centre differs from the request. Map order would put FT4 first.
    let slices = [
        ("ft8", Mode::Ft8, 14_074_500, "TDIGI"),
        ("ft4", Mode::Ft4, 14_080_500, "TDIGI-2"),
    ];
    let (udp, mut settings) = {
        let mut inner = controller.0.lock().unwrap();
        inner.state.phase = Phase::Running;
        inner.state.session_id = 1;
        inner.state.session_requested = selected.requested;
        inner.wsjtx = crate::wsjtx_udp::Broadcaster::with_interval(Duration::from_secs(60));
        inner.wsjtx.begin_session(true);
        for (name, mode, dial_hz, _) in slices {
            let slice = SliceState {
                slice: name.into(),
                mode,
                phase: SlicePhase::Capturing,
                receiver_id: "default".into(),
                session_id: 1,
                rf_epoch: 0,
                dial_hz,
                offset_hz: Some(dial_hz - 14_050_500),
            };
            inner
                .wsjtx
                .on_event(&SessionEvent::SliceState(slice.clone()));
            inner.state.slice_states.insert(name.into(), slice);
        }
        (inner.wsjtx.clone(), inner.settings.clone())
    };
    settings.reporting.wsjtx_udp.port = listener.local_addr().unwrap().port();
    settings.reporting.wsjtx_udp.enabled = true;
    controller
        .apply_settings(selected.config_revision, settings.clone())
        .unwrap();

    for (_, mode, dial_hz, id) in slices {
        let mut heartbeat = encode::Writer::default();
        heartbeat.u32(encode::HEARTBEAT);
        heartbeat.utf8(Some(id)).unwrap();
        assert!(receive()[8..].starts_with(&heartbeat.into_bytes()));

        let mut status = encode::Writer::default();
        status.u32(encode::STATUS);
        status.utf8(Some(id)).unwrap();
        status.u64(dial_hz as u64);
        status.utf8(Some(&mode.to_string())).unwrap();
        assert!(
            receive()[8..].starts_with(&status.into_bytes()),
            "{id} {mode}"
        );
    }

    // Applying an unrelated preference must leave the announced IDs in place.
    settings.highlights.cq.enabled = false;
    controller
        .apply_settings(controller.status().config_revision, settings)
        .unwrap();
    udp.on_event(&SessionEvent::Decode(ReceiveRecord::Digital(Decode {
        lower_sideband: false,
        slot_utc: time::OffsetDateTime::UNIX_EPOCH,
        slice: "ft4".into(),
        mode: Mode::Ft4,
        dial_hz: 14_080_500,
        df_hz: 1200,
        snr_db: -10,
        dt_s: 0.0,
        message: "CQ W1AW FN31".into(),
        low_confidence: false,
        off_air: None,
        provenance: Provenance::Live,
        js8: None,
    })));
    let first = parse_decode(&receive()).unwrap().unwrap();
    assert_eq!(first.id, "TDIGI-2");
    assert_eq!(first.mode, Mode::Ft4);
    assert_eq!(first.off_air, Some(false));
}

fn controller_with_reporting(path: &Path) -> Controller {
    let controller = Controller::default()
        .with_settings_smoke(true)
        .with_offline_reporter(true);
    controller.configure_startup(path.to_owned());
    let mut candidate = controller.settings_view().settings;
    candidate.station.call = "N1DQ".into();
    candidate.station.grid = "FN42hn".into();
    candidate.reporting.psk_reporter.enabled = true;
    controller.apply_settings(0, candidate).unwrap();
    let mut saved = controller.settings_view();
    assert!(!saved.reporter.enabled);
    saved.settings.reporting.psk_reporter.enabled = true;
    controller
        .apply_settings(saved.revision, saved.settings)
        .unwrap();
    assert!(controller.settings_view().reporter.enabled);
    controller
}

#[test]
fn failed_retune_stays_out_of_preference_and_consent_saves() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("config.yaml");
    let controller = controller_with_reporting(&path);
    let revision = controller.status().config_revision;
    controller
        .select_source(revision, rtl("127.0.0.1:1234".into()))
        .unwrap();
    let saved = || SettingsFile::load(&path).unwrap().settings;
    let receiver_fields = |s: &Settings| serde_json::json!([s.source, s.receive_plan]);
    let original = receiver_fields(&saved());
    {
        let mut inner = controller.0.lock().unwrap();
        let band = tdigi_core::bands::preset(40).unwrap();
        let (plan, candidate) = Controller::band_candidate(&inner, band, 2_048_000, None).unwrap();
        inner.pending_band = Some((plan, candidate, Arc::new(OnceLock::new())));
        inner.retain_failed_retune();
    }
    let mut preferences = controller.settings_view();
    let retry = receiver_fields(&preferences.settings);
    assert_ne!(retry, original);
    preferences.settings.station.antenna = "Dipole".into();
    controller
        .apply_settings(preferences.revision, preferences.settings)
        .unwrap();
    let updated = saved();
    assert_eq!(updated.station.antenna, "Dipole");
    assert!(updated.reporting.psk_reporter.eligible(&updated.station));
    assert_eq!(receiver_fields(&updated), original);

    controller.revoke_reporting().unwrap();
    let revoked = saved();
    assert_eq!(revoked.reporting.psk_reporter, Default::default());
    assert_eq!(receiver_fields(&revoked), original);
    assert_eq!(receiver_fields(&controller.settings_view().settings), retry);
    assert_eq!(controller.status().requested.unwrap().dial_hz, 7_074_000);

    controller.reload_settings().unwrap();
    let restored = controller.settings_view();
    assert_eq!(receiver_fields(&restored.settings), original);
    assert_eq!(restored.settings.station.antenna, "Dipole");
    assert!(!restored.reporter.enabled);
}

#[test]
fn failed_opt_out_rejects_a_stale_enabled_snapshot() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("config.yaml");
    let controller = controller_with_reporting(&path);
    let mut enabled = controller.settings_view();
    let persisted = SettingsFile::load(&path).unwrap().settings;
    assert!(persisted.reporting.psk_reporter.enabled);

    let mut invalid = enabled.settings.clone();
    invalid.reporting.psk_reporter.enabled = false;
    invalid.station.iaru_region = 0;
    let error = controller
        .apply_settings(enabled.revision, invalid)
        .unwrap_err();
    assert!(error.message.contains("IARU Region"));
    let revoked = controller.settings_view();
    assert!(!revoked.reporter.enabled);
    assert!(!revoked.settings.reporting.psk_reporter.enabled);
    assert_eq!(revoked.settings.station, persisted.station);

    let before_retry = fs::read(&path).unwrap();
    enabled.settings.station.antenna = "New antenna".into();
    let error = controller
        .apply_settings(enabled.revision, enabled.settings)
        .unwrap_err();
    assert_eq!(error.code, "StaleRevision");
    assert!(revoked.revision > enabled.revision);
    let mut fresh = controller.settings_view();
    assert!(!fresh.reporter.enabled);
    assert_eq!(fresh.revision, revoked.revision);
    assert_eq!(fresh.settings.station, persisted.station);
    assert_eq!(fs::read(&path).unwrap(), before_retry);

    fresh.settings.reporting.psk_reporter.enabled = true;
    controller
        .apply_settings(fresh.revision, fresh.settings)
        .unwrap();
    let mut current = controller.settings_view();
    assert!(current.reporter.enabled);
    current.settings.reporting.psk_reporter.enabled = false;
    current.settings.station.iaru_region = 2;
    controller
        .apply_settings(current.revision, current.settings)
        .unwrap();
    assert!(!controller.settings_view().reporter.enabled);
    let saved = SettingsFile::load(&path).unwrap().settings;
    assert!(!saved.reporting.psk_reporter.enabled);
    assert_eq!(saved.station.iaru_region, 2);
}

#[test]
fn settings_consent_is_identity_bound_and_revoked_even_when_save_fails() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("config.yaml");
    let controller = controller_with_reporting(&path);
    let enabled = controller.settings_view();
    let mut stale = enabled.settings;
    stale.reporting.psk_reporter.enabled = false;
    assert!(
        controller
            .apply_settings(enabled.revision - 1, stale)
            .is_err()
    );
    let mut revoked = controller.settings_view();
    assert!(!revoked.reporter.enabled);
    assert!(revoked.revision > enabled.revision);
    revoked.settings.reporting.psk_reporter.enabled = true;
    controller
        .apply_settings(revoked.revision, revoked.settings)
        .unwrap();
    let mut reenabled = controller.settings_view();
    assert!(reenabled.reporter.enabled);
    let bytes = fs::read(&path).unwrap();
    let other = [bytes.as_slice(), b"\n# separate writer\n"].concat();
    fs::write(&path, &other).unwrap();
    reenabled.settings.reporting.psk_reporter.enabled = false;
    let error = controller
        .apply_settings(reenabled.revision, reenabled.settings)
        .unwrap_err();
    assert!(error.message.contains("config changed on disk"));
    let revoked = controller.settings_view();
    assert!(!revoked.reporter.enabled);
    assert!(revoked.revision > reenabled.revision);
    assert_eq!(fs::read(&path).unwrap(), other);
}

fn imported_rtl_plan(endpoint: &str) -> String {
    include_str!("../../../../examples/m1-rtl-tcp.yaml")
        .replace("127.0.0.1:1234", endpoint)
        .replace("name: ft8", "name: imported-ft8")
        .replace(
            "decoder: jt9}]",
            "decoder: jt9}, {name: imported-ft4, mode: FT4, offset_hz: 31000, decoder: jt9}]",
        )
}

#[test]
fn receiver_edits_preserve_hidden_imported_slices() {
    use tdigi_core::{config::Slice, decoder::Mode};

    for (hidden, visible, offset_hz, ft4_offset) in [
        (Mode::Ft4, "imported-ft8", 24_000, 31_000),
        (Mode::Ft8, "imported-ft4", 32_000, 32_000),
    ] {
        let temp = tempfile::tempdir().unwrap();
        let saved = temp.path().join("config.yaml");
        let yaml = temp.path().join("custom.yaml");
        fs::write(&yaml, imported_rtl_plan("127.0.0.1:1234")).unwrap();
        let controller = Controller::default().with_settings_smoke(true);
        controller.configure_startup(saved.clone());
        controller
            .select_source(
                0,
                Selection::File {
                    config_path: yaml.clone(),
                },
            )
            .unwrap();
        let mut view = controller.settings_view();
        view.settings.decode.hidden_modes = vec![hidden];
        controller
            .apply_settings(view.revision, view.settings)
            .unwrap();
        let edited = controller
            .set_receiver(
                controller.status().config_revision,
                Receiver {
                    offset_hz,
                    ..receiver(2_048_000, 14_050_000)
                },
            )
            .unwrap();
        let active = edited.requested.unwrap();
        assert_eq!(active.slices.len(), 1);
        assert_eq!(active.slices[0].name, visible);
        assert_eq!(active.offset_hz, offset_hz);

        let check_plan = |slices: &[Slice]| {
            assert_eq!(
                slices
                    .iter()
                    .map(|s| (s.name.as_str(), s.mode, s.offset_hz, s.decoder.as_str()))
                    .collect::<Vec<_>>(),
                [
                    ("imported-ft8", Mode::Ft8, 24_000, "jt9"),
                    ("imported-ft4", Mode::Ft4, ft4_offset, "jt9"),
                ]
            );
        };
        let mut persisted = Settings::load(&saved, true).unwrap();
        assert_eq!(persisted.decode.hidden_modes, [hidden]);
        let Some(ReceivePlan::Explicit { slices }) = &persisted.receive_plan else {
            panic!("imported plan must remain explicit");
        };
        check_plan(slices);
        persisted.decode.hidden_modes.clear();
        controller
            .apply_settings(edited.config_revision, persisted)
            .unwrap();
        let restored = Applied::restore(&saved, &Cancel::new()).unwrap().unwrap();
        assert_eq!(restored.path, Some(yaml));
        assert!(matches!(restored.requested().gain, Some(GainSetting::ManualDb(db)) if db == 19.7));
        check_plan(&restored.config.slices);
    }
}

#[test]
fn offset_edit_keeps_a_hidden_secondary_in_an_explicit_plan() {
    use tdigi_core::{config::Source, decoder::Mode};

    let temp = tempfile::tempdir().unwrap();
    let saved = temp.path().join("config.yaml");
    let yaml = temp.path().join("explicit.yaml");
    fs::write(
        &yaml,
        r#"version: 1
swl: true
source:
  type: web_sdr
  url: "ws://first.example:8073"
  rate: 12000
  freq_hz: 14075000
  opted_in: true
  extra_slices:
    - url: "ws://second.example:8073"
      center_hz: 14030000
      slices: [{name: morse, mode: CW, decoder: cw, offset_hz: 0}]
receive_plan: {kind: explicit, slices: [{name: dig, mode: FT8, decoder: jt9, offset_hz: -1000}]}
decode: {hidden_modes: [CW]}
"#,
    )
    .unwrap();
    let controller = Controller::default().with_settings_smoke(true);
    controller.configure_startup(saved.clone());
    let initial = controller
        .select_source(0, Selection::File { config_path: yaml })
        .unwrap();
    assert_eq!(initial.requested.unwrap().slices.len(), 1);
    let edited = controller
        .set_receiver(
            initial.config_revision,
            Receiver {
                rate_hz: 12_000,
                center_hz: 14_075_000,
                offset_hz: -1_500,
                gain: None,
            },
        )
        .unwrap();
    assert_eq!(edited.requested.unwrap().dial_hz, 14_073_500);
    let mut profile = Settings::load(&saved, true).unwrap();
    profile.decode.hidden_modes.clear();
    let Source::WebSdr { extra_slices, .. } = profile.runtime().unwrap().source else {
        panic!("expected KiwiSDR");
    };
    assert_eq!(extra_slices.len(), 1);
    assert_eq!(extra_slices[0].url, "ws://second.example:8073");
    assert_eq!(extra_slices[0].slices[0].mode, Mode::Cw);
    assert_eq!(extra_slices[0].center_hz, 14_030_000);
}

#[test]
fn restored_import_keeps_named_slices_when_gain_changes() {
    let temp = tempfile::tempdir().unwrap();
    let saved = temp.path().join("last-receiver.json");
    let yaml = temp.path().join("custom.yaml");
    let socket = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = socket.local_addr().unwrap().to_string();
    drop(socket);
    fs::write(&yaml, imported_rtl_plan(&endpoint)).unwrap();
    let controller = Controller::default();
    controller.configure_startup(saved.clone());
    let state = controller
        .select_source(
            0,
            Selection::File {
                config_path: yaml.clone(),
            },
        )
        .unwrap();
    assert_eq!(state.requested.unwrap().slices[1].name, "imported-ft4");
    drop(controller);
    let restarted = Controller::default();
    restarted.configure_startup(saved.clone());
    restarted.auto_start(temp.path().into()).unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while restarted.snapshot().phase != Phase::Failed {
        assert!(Instant::now() < deadline);
        thread::sleep(Duration::from_millis(10));
    }
    let revision = restarted.snapshot().config_revision;
    let edited = restarted
        .set_receiver(revision, receiver(2_048_000, 14_050_000))
        .unwrap()
        .requested
        .unwrap();
    assert_eq!(
        edited
            .slices
            .iter()
            .map(|s| (s.name.as_str(), s.offset_hz))
            .collect::<Vec<_>>(),
        vec![("imported-ft8", 24000), ("imported-ft4", 31000)]
    );
    assert_eq!(
        Applied::restore(&saved, &Cancel::new())
            .unwrap()
            .unwrap()
            .path,
        Some(yaml)
    );
}

#[cfg(unix)]
#[test]
fn auto_start_restores_custom_decoder_fallback() {
    const CHILD: &str = "TDIGI_TEST_FALLBACK_DIR";
    if let Some(dir) = std::env::var_os(CHILD) {
        let dir = PathBuf::from(dir);
        let saved = dir.join("last-receiver.json");
        let restarted = Controller::default();
        restarted.configure_startup(saved);
        restarted.auto_start(dir.clone()).unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        while restarted.snapshot().phase.active() {
            assert!(Instant::now() < deadline);
            thread::sleep(Duration::from_millis(10));
        }
        let state = restarted.snapshot();
        assert_eq!(state.phase, Phase::Finished, "{:?}", state.last_error);
        assert_eq!(
            state.session_requested.as_ref().unwrap().decoder_fallback,
            Some(dir.join("custom-decoder"))
        );
        assert!(
            tdigi_core::decoder::probe_executable(&state.effective.as_ref().unwrap().decoder_path)
                .is_ok()
        );
        return;
    }
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let decoder = dir.join("custom-decoder");
    crate::test_script::write(&decoder, "#!/bin/sh\nexit 0\n");
    fs::write(dir.join("sample.cf32"), vec![0u8; 2048 * 8]).unwrap();
    let yaml = dir.join("custom.yaml");
    fs::write(
        &yaml,
        include_str!("../../../../examples/m1-file.yaml")
            .replace("../demo-iq/sample.cf32", "sample.cf32"),
    )
    .unwrap();
    let controller = Controller::default();
    controller.configure_startup(dir.join("last-receiver.json"));
    let selected = controller
        .select_source(0, Selection::File { config_path: yaml })
        .unwrap();
    let selected = controller
        .set_receiver_with_fallback(
            selected.config_revision,
            Receiver {
                rate_hz: 240_000,
                center_hz: 14_050_000,
                offset_hz: 24_000,
                gain: None,
            },
            Some(decoder.clone()),
        )
        .unwrap();
    assert_eq!(selected.requested.unwrap().decoder_fallback, Some(decoder));
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "controller::picker_tests::auto_start_restores_custom_decoder_fallback",
            "--nocapture",
        ])
        .env(CHILD, dir)
        .env("PATH", dir)
        .status()
        .unwrap();
    assert!(status.success());
}

#[test]
fn dedicated_revoke_wins_during_apply() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("config.yaml");
    let listener = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let controller = Controller::default().with_settings_smoke(true);
    controller
        .set_loopback_reporter(listener.local_addr().unwrap())
        .unwrap();
    controller.configure_startup(path.clone());
    let mut candidate = controller.settings_view().settings;
    candidate.station.call = "N1DQ".into();
    candidate.station.grid = "FN42".into();
    controller.apply_settings(0, candidate).unwrap();
    let mut candidate = controller.settings_view().settings;
    candidate.reporting.psk_reporter.enabled = true;
    controller.apply_settings(1, candidate.clone()).unwrap();
    let reporter = controller.0.lock().unwrap().reporter.clone();
    use tdigi_core::{
        decoder::{Mode, Provenance},
        session::SlicePhase,
    };
    reporter.set_session_live(true);
    reporter.on_event(&SessionEvent::SliceState(SliceState {
        slice: "ft8".into(),
        mode: Mode::Ft8,
        phase: SlicePhase::Capturing,
        receiver_id: "test".into(),
        session_id: 1,
        rf_epoch: 0,
        dial_hz: 14_074_000,
        offset_hz: Some(24_000),
    }));
    assert!(reporter.status().eligible);
    candidate.station.antenna = "New antenna".into();
    let (held, writing) = std::sync::mpsc::channel();
    let (release, resume) = std::sync::mpsc::channel();
    let apply = controller.clone();
    let writer = thread::spawn(move || {
        apply.apply_settings_with(2, candidate, || {
            held.send(()).unwrap();
            resume.recv().unwrap();
        })
    });
    writing.recv().unwrap();

    let inner = controller.0.lock().unwrap();
    let revoke = controller.clone();
    let disabler = thread::spawn(move || revoke.revoke_reporting());
    // Only closing the local gate is time-sensitive. No disk I/O can start
    // until this thread lets Apply continue.
    let (inner, _) = controller
        .1
        .wait_timeout_while(inner, Duration::from_secs(2), |inner| {
            inner.settings.reporting.psk_reporter.enabled
        })
        .unwrap();
    assert!(!inner.settings.reporting.psk_reporter.enabled);
    assert!(inner.writing_settings);
    assert!(!disabler.is_finished());
    drop(inner);
    assert!(!reporter.status().enabled);
    assert!(!reporter.status().eligible);
    // An event from the still-live session must be rejected even while
    // revocation is waiting for the file.
    reporter.on_event(&SessionEvent::DecodeInEpoch {
        context: RfContext {
            receiver_id: "test".into(),
            session_id: 1,
            rf_epoch: 0,
            slice_id: "ft8".into(),
        },
        record: ReceiveRecord::Digital(Decode {
            lower_sideband: false,
            slot_utc: time::OffsetDateTime::now_utc(),
            snr_db: -10,
            dt_s: 0.0,
            df_hz: 1200,
            mode: Mode::Ft8,
            message: "CQ W1AW FN31".into(),
            slice: "ft8".into(),
            dial_hz: 14_074_000,
            low_confidence: false,
            off_air: None,
            provenance: Provenance::Live,
            js8: None,
        }),
    });
    assert_eq!(reporter.status().queued, 0);
    release.send(()).unwrap();
    disabler.join().unwrap().unwrap();

    // Acknowledgement promises a durable opt-out even before joining Apply.
    let fresh = Controller::default()
        .with_settings_smoke(true)
        .with_offline_reporter(true);
    fresh.configure_startup(path.clone());
    let reopened = fresh.settings_view();
    assert!(reopened.error.is_none(), "{:?}", reopened.error);
    assert_eq!(reopened.settings.station.antenna, "New antenna");
    assert!(!reopened.settings.reporting.psk_reporter.enabled);
    assert!(!reopened.reporter.enabled);
    writer.join().unwrap().unwrap();
    assert!(!controller.settings_view().reporter.enabled);
    assert_eq!(reporter.status().sent, 0);
    assert_eq!(
        listener.recv(&mut [0; 952]).unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
    let saved = SettingsFile::load(&path).unwrap().settings;
    assert_eq!(saved.station.antenna, "New antenna");
    assert!(!saved.reporting.psk_reporter.enabled);
}

#[test]
fn startup_detection_uses_current_consent() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("config.yaml");
    let controller = Controller::default()
        .with_settings_smoke(true)
        .with_offline_reporter(true);
    controller.configure_startup(path.clone());
    let mut candidate = controller.settings_view().settings;
    candidate.station.call = "N1DQ".into();
    candidate.station.grid = "FN42".into();
    controller.apply_settings(0, candidate).unwrap();
    let mut candidate = controller.settings_view().settings;
    candidate.reporting.psk_reporter.enabled = true;
    controller.apply_settings(1, candidate).unwrap();
    controller
        .auto_start_with(temp.path().into(), |cancel| {
            controller.revoke_reporting().unwrap();
            Applied::select(
                rtl("127.0.0.1:1234".into()),
                &Catalog::default(),
                true,
                cancel,
            )
            .map(Some)
        })
        .unwrap();
    assert!(!controller.settings_view().reporter.enabled);
    assert!(
        !SettingsFile::load(&path)
            .unwrap()
            .settings
            .reporting
            .psk_reporter
            .enabled
    );
    controller.stop(controller.snapshot().session_id);
}

fn kiwi_selection(two: bool) -> Selection {
    Selection::WebSdr {
        url: "https://first.invalid".into(),
        password: Some("private-password".into()),
        opted_in: true,
        allow_shared_receiver: false,
        extra_slices: if two {
            vec![crate::picker::ExtraKiwiSelection {
                url: "https://second.invalid".into(),
                mode: tdigi_core::decoder::Mode::Cw,
            }]
        } else {
            vec![]
        },
    }
}

fn assert_kiwi_identity(path: &Path, two: bool, saved: &str, effective: &str) {
    use tdigi_core::source::multi_kiwi::MultiKiwiSource;
    let plan = Applied::restore(path, &Cancel::new()).unwrap().unwrap();
    assert_eq!(plan.config.source.kiwi_config().unwrap().callsign, saved);
    let source = plan.connection_source();
    assert_eq!(source.kiwi_config().unwrap().callsign, effective);
    if two {
        let multi = MultiKiwiSource::from_config(&source, &plan.config.slices).unwrap();
        assert_eq!(multi.plans().len(), 2);
        assert_eq!(multi.plans()[1].receiver.callsign, effective);
    }
}

#[test]
fn kiwi_callsign_preferences_check_the_connection_identity_before_saving() {
    for two in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.yaml");
        let app = Controller::default().with_settings_smoke(true);
        app.configure_startup(path.clone());
        let selected = app.select_source(0, kiwi_selection(two)).unwrap();
        let mut draft = app.settings_view().settings;
        draft.station.call = " k1abc/mobile/tes ".into();
        app.apply_settings(selected.config_revision, draft).unwrap();
        let valid = app.status();
        let bytes = fs::read(&path).unwrap();
        assert_kiwi_identity(&path, two, "", "K1ABC/MOBILE/TES");

        let mut draft = app.settings_view().settings;
        draft.station.call = "K1ABC/MOBILE/TEST".into();
        let error = app
            .apply_settings(valid.config_revision, draft)
            .unwrap_err();
        assert_eq!(error.field, Some("call"));
        assert!(error.message.contains("16"));
        for private in ["K1ABC", "first.invalid", "private-password"] {
            assert!(!error.message.contains(private));
        }
        assert_eq!(fs::read(&path).unwrap(), bytes);
        let after = app.status();
        assert_eq!(after.config_revision, valid.config_revision);
        assert_eq!(after.plan_revision, valid.plan_revision);
        assert_eq!(
            app.settings_view().settings.station.call,
            "K1ABC/MOBILE/TES"
        );
    }
}

#[test]
fn kiwi_callsign_rejects_switch_without_changing_the_previous_receiver() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.yaml");
    let app = Controller::default().with_settings_smoke(true);
    app.configure_startup(path.clone());
    let selected = app.select_source(0, rtl("127.0.0.1:1234".into())).unwrap();
    let mut draft = app.settings_view().settings;
    draft.station.call = "K1ABC/MOBILE/TEST".into();
    app.apply_settings(selected.config_revision, draft).unwrap();
    let valid = app.status();
    let bytes = fs::read(&path).unwrap();
    for two in [false, true] {
        let Err(error) = app.select_source(valid.config_revision, kiwi_selection(two)) else {
            panic!("accepted an invalid KiwiSDR station callsign");
        };
        assert_eq!(error.field, Some("call"));
        assert_eq!(fs::read(&path).unwrap(), bytes);
        let after = app.status();
        assert_eq!(after.config_revision, valid.config_revision);
        assert_eq!(after.plan_revision, valid.plan_revision);
        assert_eq!(after.requested.unwrap().source, "rtlTcp");
    }
}

#[test]
fn kiwi_callsign_startup_can_be_repaired_without_losing_the_source_callsign() {
    for (two, call) in [(false, "K1ABC/MOBILE/TEST"), (true, "K1ABC#BAD")] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.yaml");
        let plan = Applied::select(
            kiwi_selection(two),
            &Catalog::default(),
            true,
            &Cancel::new(),
        )
        .unwrap();
        let mut settings = Settings::from_config(plan.config);
        let Some(tdigi_core::config::Source::WebSdr { callsign, .. }) = &mut settings.source else {
            unreachable!()
        };
        *callsign = "W1AW".into();
        settings.station.call = call.into();
        SettingsFile::load(&path).unwrap().save(settings).unwrap();
        let bytes = fs::read(&path).unwrap();
        assert!(Applied::restore(&path, &Cancel::new()).is_err());

        let app = Controller::default().with_settings_smoke(true);
        app.configure_startup(path.clone());
        let failed = app
            .auto_start_with(dir.path().into(), |_| unreachable!())
            .unwrap();
        assert_eq!(failed.phase, Phase::Failed);
        assert_eq!(failed.last_error.unwrap().field, Some("call"));
        assert_eq!(failed.session_id, 0);
        assert!(failed.requested.is_none());
        let revision = failed.config_revision;
        let mut draft = app.settings_view().settings;
        draft.station.antenna = "Dipole".into();
        assert!(app.apply_settings(revision, draft.clone()).is_err());
        assert_eq!(fs::read(&path).unwrap(), bytes);

        draft.station.call = "K1ABC".into();
        app.apply_settings(revision, draft.clone()).unwrap();
        let repaired = app.status();
        assert_eq!(repaired.phase, Phase::Idle);
        assert!(repaired.last_error.is_none());
        assert_eq!(repaired.requested.unwrap().source, "webSdr");
        assert_kiwi_identity(&path, two, "W1AW", "K1ABC");
        draft.station.call.clear();
        app.apply_settings(repaired.config_revision, draft).unwrap();
        assert_kiwi_identity(&path, two, "W1AW", "W1AW");
    }
}

#[test]
fn receiver_apply_rejects_silent_primary_dial_change() {
    let controller = Controller::default().with_settings_smoke(true);
    let selected = controller
        .select_source(0, rtl("127.0.0.1:1234".into()))
        .unwrap();
    let mut request = receiver(240_000, 14_050_000);
    request.offset_hz = 30_000;
    assert!(
        controller
            .set_receiver(selected.config_revision, request)
            .is_err()
    );
    assert_eq!(
        controller.snapshot().requested.as_ref().unwrap().dial_hz,
        14_074_000
    );
    assert_eq!(
        controller.snapshot().config_revision,
        selected.config_revision
    );
}

#[test]
fn presentation_apply_keeps_receive_plan_revision() {
    let controller = Controller::default().with_settings_smoke(true);
    let selected = controller
        .select_source(0, rtl("127.0.0.1:1234".into()))
        .unwrap();
    let mut candidate = controller.settings_view().settings;
    candidate.highlights.cq.enabled = false;
    controller
        .apply_settings(selected.config_revision, candidate)
        .unwrap();
    assert_eq!(controller.snapshot().plan_revision, selected.plan_revision);
}

#[test]
fn stale_writer_can_reload_and_reapply() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("config.yaml");
    let controller = Controller::default().with_settings_smoke(true);
    controller.configure_startup(path.clone());
    let mut writer = SettingsFile::load(&path).unwrap();
    let mut candidate = writer.settings.clone();
    candidate.station.antenna = "Other writer".into();
    writer.save(candidate).unwrap();
    let mut draft = controller.settings_view().settings;
    draft.station.antenna = "My draft".into();
    assert!(controller.apply_settings(0, draft.clone()).is_err());
    let valid = fs::read(&path).unwrap();
    fs::write(&path, "swl: false").unwrap();
    assert!(controller.reload_settings().is_err());
    assert_eq!(controller.settings_view().revision, 0);
    fs::write(&path, valid).unwrap();
    controller.reload_settings().unwrap();
    assert_eq!(
        controller.settings_view().settings.station.antenna,
        "Other writer"
    );
    controller
        .apply_settings(controller.settings_view().revision, draft)
        .unwrap();
    assert_eq!(
        SettingsFile::load(&path).unwrap().settings.station.antenna,
        "My draft"
    );
}

#[test]
fn reload_preserves_legacy_receiver_through_first_apply() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("config.yaml");
    let legacy = temp.path().join("last-receiver.json");
    let imported = temp.path().join("import.yaml");
    let decoder = temp.path().join("local-jt9");
    let saved = serde_json::json!({
        "version": 2, "slice_layout": {"kind": "yaml_import"},
        "path": imported, "decoder_fallback": decoder,
        "config": {"swl": true,
            "source": {"type": "rtl_tcp", "endpoint": "127.0.0.1:1234", "rate": 240000,
                "freq_hz": 7010000, "receiver_profile": "tuner", "gain": "auto"},
            "slices": [
                {"name": "custom-ft8", "mode": "FT8", "offset_hz": 64000, "decoder": "jt9"},
                {"name": "custom-ft4", "mode": "FT4", "offset_hz": 37500, "decoder": "jt9"}
            ]}
    });
    fs::write(&legacy, saved.to_string()).unwrap();
    let check_receiver = |settings: &Settings| {
        assert_eq!(settings.imported_config.as_ref(), Some(&imported));
        assert_eq!(settings.decode.fallback_path.as_ref(), Some(&decoder));
        let config = settings.runtime().unwrap();
        let rtl = config.source.rtl_config().unwrap();
        assert_eq!(rtl.endpoint, "127.0.0.1:1234");
        assert_eq!(rtl.rf_center_hz, 7_010_000);
        assert_eq!(serde_json::json!(config.slices), saved["config"]["slices"]);
    };
    let controller = Controller::default().with_settings_smoke(true);
    controller.configure_startup(path.clone());
    let startup = controller.settings_view();
    check_receiver(&startup.settings);
    fs::remove_file(&legacy).unwrap();
    assert_eq!(controller.reload_settings().unwrap_err().code, "Config");
    assert_eq!(controller.settings_view().revision, startup.revision);
    check_receiver(&controller.settings_view().settings);
    fs::write(&legacy, saved.to_string()).unwrap();
    controller.reload_settings().unwrap();
    let mut view = controller.settings_view();
    check_receiver(&view.settings);
    let requested = controller.status().requested.unwrap();
    assert_eq!(requested.decoder_fallback.as_ref(), Some(&decoder));
    assert_eq!(requested.slices.len(), 2);
    assert_eq!(
        controller
            .apply_settings(startup.revision, startup.settings)
            .unwrap_err()
            .code,
        "StaleRevision"
    );
    assert!(!path.exists());
    view.settings.station.antenna = "Dipole".into();
    controller
        .apply_settings(view.revision, view.settings)
        .unwrap();
    assert_eq!(fs::read_to_string(&legacy).unwrap(), saved.to_string());
    let reopened = Controller::default().with_settings_smoke(true);
    reopened.configure_startup(path.clone());
    for settings in [
        SettingsFile::load(&path).unwrap().settings,
        reopened.settings_view().settings,
    ] {
        assert_eq!(settings.station.antenna, "Dipole");
        check_receiver(&settings);
    }

    // Once saved, a missing YAML file must not resurrect the older JSON
    // or clear the receiver, even just after the first Apply.
    for (instance, keep_legacy) in [(&controller, true), (&reopened, false)] {
        if !keep_legacy {
            fs::remove_file(&legacy).unwrap();
        }
        let before = instance.settings_view();
        let requested = serde_json::json!(instance.status().requested);
        let backup = path.with_extension("bak");
        fs::rename(&path, &backup).unwrap();
        let mut draft = before.settings;
        draft.station.antenna = "Loop".into();
        assert!(instance.apply_settings(before.revision, draft).is_err());
        assert_eq!(instance.reload_settings().unwrap_err().code, "Config");
        let after = instance.settings_view();
        assert_eq!(after.revision, before.revision);
        assert_eq!(after.settings.station.antenna, "Dipole");
        check_receiver(&after.settings);
        assert_eq!(serde_json::json!(instance.status().requested), requested);
        assert!(!path.exists());
        fs::rename(&backup, &path).unwrap();
        instance.reload_settings().unwrap();
        check_receiver(&instance.settings_view().settings);
    }
}

#[test]
fn reload_rejects_malformed_legacy_receiver_without_clearing_startup_error() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("config.yaml");
    fs::write(temp.path().join("last-receiver.json"), "{").unwrap();
    let controller = Controller::default().with_settings_smoke(true);
    controller.configure_startup(path.clone());
    let startup = controller.settings_view();
    assert!(startup.error.is_some());
    assert_eq!(controller.reload_settings().unwrap_err().code, "Config");
    let view = controller.settings_view();
    assert_eq!(view.error, startup.error);
    assert_eq!(view.revision, startup.revision);
    assert!(
        controller
            .apply_settings(view.revision, view.settings)
            .is_err()
    );
    assert!(!path.exists());

    fs::write(&path, "version: 1\nswl: true\nstation: {antenna: Loop}\n").unwrap();
    controller.reload_settings().unwrap();
    let recovered = controller.settings_view();
    assert!(recovered.error.is_none());
    assert_eq!(recovered.settings.station.antenna, "Loop");
}

#[test]
fn reload_ignores_legacy_receiver_for_existing_yaml_and_other_paths() {
    let temp = tempfile::tempdir().unwrap();
    fs::write(temp.path().join("last-receiver.json"), "{").unwrap();
    let path = temp.path().join("config.yaml");
    fs::write(&path, "version: 1\nswl: true\nstation: {antenna: Dipole}\n").unwrap();
    for (profile, antenna) in [
        (path, "Dipole"),
        (temp.path().join("other-config.yaml"), ""),
    ] {
        let controller = Controller::default().with_settings_smoke(true);
        controller.configure_startup(profile);
        assert!(controller.settings_view().error.is_none());
        controller.reload_settings().unwrap();
        let view = controller.settings_view();
        assert_eq!(view.settings.station.antenna, antenna);
        assert!(view.settings.source.is_none());
    }
}

#[test]
fn saved_preset_layouts_upgrade_but_explicit_layouts_are_preserved() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("saved.json");
    let config = serde_json::json!({
        "swl": true,
        "source": {
            "type": "rtl_tcp", "endpoint": "127.0.0.1:1234", "rate": 240000,
            "freq_hz": 7010000, "receiver_profile": "tuner", "gain": "197"
        },
        "slices": [{"name": "ft8", "mode": "FT8", "offset_hz": 64000, "decoder": "jt9"},
            {"name": "ft4", "mode": "FT4", "offset_hz": 37500, "decoder": "jt9"}]
    });
    let save =
        |value: &serde_json::Value| fs::write(&path, serde_json::to_vec(value).unwrap()).unwrap();
    let restore = || {
        Applied::from_settings(
            &Settings::load_legacy_desktop(&path).unwrap(),
            &Cancel::new(),
        )
        .unwrap()
    };
    // Unversioned raw config and wrapped v0 files both migrate.
    for value in [
        config.clone(),
        serde_json::json!({"config": config}),
        serde_json::json!({"version": 1, "slice_layout": {"kind": "band_preset", "meters": 40}, "config": config}),
    ] {
        save(&value);
        let restored = restore();
        let requested = restored.requested();
        assert_eq!(requested.center_hz, 7_010_000);
        assert_eq!(requested.rate_hz, 240_000);
        assert!(matches!(requested.gain, Some(GainSetting::ManualDb(db)) if db == 19.7));
        assert_eq!(
            requested
                .slices
                .iter()
                .map(|s| (s.mode.as_str(), s.offset_hz))
                .collect::<Vec<_>>(),
            vec![("FT8", 64_000), ("FT4", 37_500), ("CW", 19_300)]
        );
    }

    // A hand-edited version 1 preset is not regenerated on restart.
    let mut edited = config.clone();
    edited["slices"][0]["offset_hz"] = serde_json::json!(64100);
    save(
        &serde_json::json!({"version": 1, "slice_layout": {"kind": "band_preset", "meters": 40}, "config": edited}),
    );
    assert_eq!(restore().requested().slices[0].offset_hz, 64100);
    assert_eq!(restore().requested().slices[1].offset_hz, 37500);
    let mut renamed = config.clone();
    renamed["slices"][0]["name"] = serde_json::json!("custom-ft8");
    save(&serde_json::json!({"config": renamed}));
    assert_eq!(restore().requested().slices[0].name, "custom-ft8");
    assert_eq!(restore().requested().slices.len(), 2);

    // An explicitly chosen layout must remain unchanged, even if it is a preset subset.
    let mut config = config;
    config["slices"].as_array_mut().unwrap().truncate(1);
    for kind in ["yaml_import", "user_edit"] {
        save(&serde_json::json!({"version": 1, "slice_layout": {"kind": kind}, "config": config}));
        assert_eq!(restore().requested().slices.len(), 1);
    }
    // A v0 wrapped YAML import or custom offset also stays exactly as authored.
    save(&serde_json::json!({"config": config, "path": temp.path().join("import.yaml")}));
    assert_eq!(restore().requested().slices.len(), 1);
    let mut custom = config.clone();
    custom["slices"][0]["name"] = serde_json::json!("custom");
    custom["slices"][0]["offset_hz"] = serde_json::json!(64001);
    save(&custom);
    let restored = restore();
    assert_eq!(restored.requested().slices[0].name, "custom");
    assert_eq!(restored.requested().slices[0].offset_hz, 64001);
    assert_eq!(restored.requested().slices.len(), 1);
}

#[test]
fn saved_user_edit_preserves_secondary_slices_when_primary_offset_changes() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("saved.json");
    fs::write(
        &path,
        serde_json::to_vec(&serde_json::json!({
            "version": 1, "slice_layout": {"kind": "user_edit"},
            "config": {"swl": true,
                "source": {"type": "rtl_tcp", "endpoint": "127.0.0.1:1234", "rate": 240000,
                    "freq_hz": 7010000, "receiver_profile": "tuner", "gain": "auto"},
                "slices": [
                    {"name": "custom-ft8", "mode": "FT8", "offset_hz": 64000, "decoder": "jt9"},
                    {"name": "custom-ft4", "mode": "FT4", "offset_hz": 37500, "decoder": "jt9"},
                    {"name": "custom-cw", "mode": "CW", "offset_hz": 19300, "decoder": "cw"}
                ]}
        }))
        .unwrap(),
    )
    .unwrap();
    let mut settings = Settings::load_legacy_desktop(&path).unwrap();
    let restored = Applied::from_settings(&settings, &Cancel::new()).unwrap();
    let updated = restored
        .updated(Receiver {
            rate_hz: 240000,
            center_hz: 7010000,
            offset_hz: 64100,
            gain: None,
        })
        .unwrap();
    settings.replace_runtime(updated.config);
    let yaml = temp.path().join("config.yaml");
    SettingsFile::load(&yaml).unwrap().save(settings).unwrap();
    let result = Applied::restore(&yaml, &Cancel::new()).unwrap().unwrap();
    assert_eq!(
        result
            .config
            .slices
            .iter()
            .map(|s| (s.name.as_str(), s.offset_hz))
            .collect::<Vec<_>>(),
        vec![
            ("custom-ft8", 64100),
            ("custom-ft4", 37500),
            ("custom-cw", 19300)
        ]
    );
    assert!(
        result
            .updated(Receiver {
                rate_hz: 50000,
                center_hz: 7010000,
                offset_hz: 0,
                gain: None
            })
            .is_err()
    );
}

#[cfg(unix)]
#[test]
fn closing_cancels_single_kiwi_qualification() {
    use std::{env, os::unix::fs::PermissionsExt, process::Command};

    // Keep the helper cache and executable overrides local to this test.
    let Some(ready) = env::var_os("TDIGI_TEST_KIWI_READY") else {
        let temp = tempfile::tempdir().unwrap();
        let helper = temp.path().join("helper");
        let ready = temp.path().join("ready");
        fs::write(
            &helper,
            "#!/bin/sh\n: > \"$TDIGI_TEST_KIWI_READY\"\nexec sleep 10\n",
        )
        .unwrap();
        fs::set_permissions(&helper, fs::Permissions::from_mode(0o700)).unwrap();
        let output = Command::new(env::current_exe().unwrap())
            .args([
                "--exact",
                "controller::picker_tests::closing_cancels_single_kiwi_qualification",
            ])
            .env("TDIGI_TEST_KIWI_READY", &ready)
            .env("TDIGI_JS8", &helper)
            .env("TDIGI_JS8_TEXT", &helper)
            .output()
            .unwrap();
        assert!(output.status.success() && ready.is_file(), "{output:?}");
        return;
    };

    let hidden = Controller::default();
    hidden
        .0
        .lock()
        .unwrap()
        .settings
        .decode
        .hidden_modes
        .push(tdigi_core::decoder::Mode::Js8);
    hidden.select_source(0, kiwi_selection(false)).unwrap();
    assert!(!Path::new(&ready).exists(), "hidden JS8 launched a helper");

    let controller = Controller::default();
    thread::scope(|scope| {
        let worker = scope.spawn(|| controller.select_source(0, kiwi_selection(false)));
        let ready = PathBuf::from(ready);
        let deadline = Instant::now() + Duration::from_secs(10);
        while !ready.is_file() && !worker.is_finished() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(5));
        }
        assert!(ready.is_file(), "JS8 helper did not start");
        controller.close();
        let Err(error) = worker.join().unwrap() else {
            panic!("cancelled selection was applied");
        };
        assert_eq!(error.message, tdigi_core::Cancelled.to_string());
    });
    assert!(!controller.working());
    assert_eq!(controller.status().config_revision, 0);
}

#[test]
fn websdr_requires_opt_in_and_groups_modes() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("settings.yaml");
    let controller = Controller::default().with_settings_smoke(true);
    controller.configure_startup(path.clone());
    let fixture_password = "runtime-only-fixture";
    let Err(denied) = controller.select_source(
        0,
        Selection::WebSdr {
            extra_slices: Vec::new(),
            allow_shared_receiver: false,
            url: "ws://127.0.0.1:8073".into(),
            password: None,
            opted_in: false,
        },
    ) else {
        panic!("web SDR selection without opt-in was accepted");
    };
    assert_eq!(denied.field, Some("optedIn"));
    assert!(!path.exists());
    let selected = controller
        .select_source(
            0,
            Selection::WebSdr {
                extra_slices: Vec::new(),
                allow_shared_receiver: false,
                url: "https://127.0.0.1:8073/1/SND?f=14074usb".into(),
                password: Some(fixture_password.into()),
                opted_in: true,
            },
        )
        .unwrap();
    let requested = selected.requested.as_ref().unwrap();
    assert_eq!(requested.source, "webSdr");
    assert_eq!(requested.center_hz, 14_078_500);
    assert_eq!(requested.offset_hz, -4500);
    assert!(
        requested
            .slices
            .iter()
            .any(|s| s.mode == "FT4" && s.dial_hz == 14_080_000)
    );
    assert!(!requested.label.contains(fixture_password));
    let yaml = fs::read_to_string(&path).unwrap();
    let view = controller.settings_view();
    let json = serde_json::to_string(&view).unwrap();
    let safe = |snapshot: &str| {
        snapshot.contains("wss://127.0.0.1:8073/1/SND")
            && !snapshot.contains("password")
            && !snapshot.contains(fixture_password)
    };
    let (yaml_safe, ipc_safe) = (safe(&yaml), safe(&json));
    assert!(
        yaml_safe && ipc_safe,
        "YAML safe: {yaml_safe}, IPC safe: {ipc_safe}"
    );
    {
        let inner = controller.0.lock().unwrap();
        let source = &inner.applied.as_ref().unwrap().config.source;
        let kiwi = source.kiwi_config().unwrap();
        assert!(kiwi.password.is_some());
        assert!(!format!("{source:?} {kiwi:?}").contains(fixture_password));
    }
    let forty = controller
        .select_band(selected.config_revision, 40)
        .unwrap();
    let plan = forty.requested.unwrap();
    assert_eq!(plan.dial_hz, 7_074_000);
    assert!(!plan.slices.iter().any(|s| s.mode == "FT4"));
    let tuned = controller
        .select_band_mode(
            forty.config_revision,
            40,
            Some(tdigi_core::decoder::Mode::Ft4),
        )
        .unwrap();
    let plan = tuned.requested.unwrap();
    assert_eq!(plan.dial_hz, 7_047_500);
    assert_eq!(plan.slices[0].mode, "FT4");
    assert!(!plan.slices.iter().any(|s| s.mode == "FT8"));
}

#[test]
fn changing_band_keeps_a_hidden_kiwi_receiver_for_later() {
    use crate::picker::ExtraKiwiSelection;
    use tdigi_core::decoder::Mode;

    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("config.yaml");
    let controller = Controller::default().with_settings_smoke(true);
    controller.configure_startup(path.clone());
    controller
        .select_source(
            0,
            Selection::WebSdr {
                url: "http://first.example:8073".into(),
                password: None,
                opted_in: true,
                allow_shared_receiver: false,
                extra_slices: vec![ExtraKiwiSelection {
                    url: "https://second.example/".into(),
                    mode: Mode::Cw,
                }],
            },
        )
        .unwrap();
    let mut view = controller.settings_view();
    view.settings.decode.hidden_modes.push(Mode::Cw);
    controller
        .apply_settings(view.revision, view.settings)
        .unwrap();
    let hidden = controller
        .select_band(controller.status().config_revision, 40)
        .unwrap();
    let active = hidden.requested.unwrap();
    assert_eq!(active.dial_hz, 7_074_000);
    assert!(!active.slices.iter().any(|slice| slice.mode == "CW"));
    let mut saved = Settings::load(&path, true).unwrap();
    saved.decode.hidden_modes.clear();
    let tdigi_core::config::Source::WebSdr { extra_slices, .. } = saved.runtime().unwrap().source
    else {
        panic!("expected KiwiSDR");
    };
    assert_eq!(extra_slices.len(), 1);
    assert_eq!(extra_slices[0].url, "wss://second.example");
    controller
        .apply_settings(hidden.config_revision, saved)
        .unwrap();
    let restored = controller.status().requested.unwrap();
    assert!(
        restored
            .slices
            .iter()
            .any(|slice| slice.name == "kiwi2-cw" && slice.dial_hz == 7_029_300)
    );
}

#[test]
fn multi_kiwi_picker_preserves_one_band_and_requires_shared_slot_opt_in() {
    use crate::picker::ExtraKiwiSelection;
    let controller = Controller::default();
    let select = |shared, url: &str| Selection::WebSdr {
        url: "http://first.example:8073".into(),
        password: None,
        opted_in: true,
        allow_shared_receiver: shared,
        extra_slices: vec![ExtraKiwiSelection {
            url: url.into(),
            mode: tdigi_core::decoder::Mode::Cw,
        }],
    };
    assert!(
        controller
            .select_source(0, select(false, "ws://FIRST.example:8073/"))
            .is_err()
    );
    let status = controller
        .select_source(0, select(false, "https://second.example/"))
        .unwrap();
    let plan = status.requested.unwrap();
    assert_eq!(plan.center_hz, 14_078_500);
    assert!(
        plan.slices
            .iter()
            .any(|slice| slice.name == "kiwi1-ft8" && slice.dial_hz == 14_074_000)
    );
    assert!(
        plan.slices
            .iter()
            .any(|slice| slice.name == "kiwi2-cw" && slice.dial_hz < 14_060_000)
    );
    let status = controller.select_band(status.config_revision, 40).unwrap();
    let plan = status.requested.unwrap();
    assert!(
        plan.slices
            .iter()
            .all(|slice| (7_000_000..7_300_000).contains(&slice.dial_hz))
    );
    let status = controller
        .select_source(
            status.config_revision,
            select(true, "ws://first.example:8073/"),
        )
        .unwrap();
    assert_eq!(status.requested.unwrap().source, "webSdr");
}

#[test]
fn multi_kiwi_reconnect_replaces_only_the_connected_receivers_decoders() {
    use tdigi_core::{config::Slice, decoder::Mode};

    let controller = Controller::default();
    let selected = controller.select_source(0, kiwi_selection(true)).unwrap();
    let saved = selected.requested.unwrap();
    let secondary = saved.slices.last().unwrap();
    assert_eq!(secondary.name, "kiwi2-cw");
    let mut state = controller.status();
    state.begin_multi_kiwi(saved.clone(), None, PathBuf::new());
    let connect = |attempt, center_hz, modes: &[(Mode, i64)]| KiwiSliceStatus {
        id: 0,
        receiver: "wss://first.invalid".into(),
        center_hz,
        rate_hz: 20_250,
        phase: ConnectionPhase::Connected,
        attempt,
        retry_in_ms: None,
        error: None,
        negotiated_slices: modes
            .iter()
            .map(|&(mode, offset_hz)| Slice {
                name: format!("kiwi1-{}", mode.to_string().to_ascii_lowercase()),
                mode,
                offset_hz,
                decoder: mode.decoder_name().into(),
            })
            .collect(),
    };
    state.update_kiwi_slice(connect(1, 14_075_500, &[(Mode::Ft8, -1_500)]));
    let live = state.session_requested.as_ref().unwrap();
    assert_eq!(live.slices.len(), 2);
    assert_eq!(live.slices[0].name, "kiwi1-ft8");
    assert!(live.slices[0].decoder_available);
    assert_eq!(live.slices[1].dial_hz, secondary.dial_hz);
    assert!(!live.slices[1].decoder_available);
    state.update_kiwi_slice(connect(
        2,
        14_078_500,
        &[(Mode::Ft8, -4_500), (Mode::Ft4, 1_500)],
    ));
    state.update_kiwi_slice(connect(1, 14_075_500, &[(Mode::Ft8, -1_500)]));
    let live = state.session_requested.as_ref().unwrap();
    let effective = state.effective.unwrap();
    assert_eq!(
        (effective.center_hz, effective.offset_hz, effective.dial_hz),
        (14_078_500, -4_500, 14_074_000)
    );
    assert_eq!(live.slices.len(), 3);
    assert_eq!(live.slices[1].dial_hz, 14_080_000);
    assert!(live.slices[1].decoder_available);
    assert_eq!(live.slices[2].name, secondary.name);
    assert_eq!(serde_json::json!(state.requested), serde_json::json!(saved));
}

#[test]
fn multi_kiwi_readout_follows_only_current_primary_connections() {
    use ConnectionPhase::{Connected, Connecting, Dropped, Reconnecting, TooBusy};

    let controller = Controller::default();
    let url = "ws://first.example:8073";
    let selected = controller
        .select_source(
            0,
            Selection::WebSdr {
                url: url.into(),
                password: None,
                opted_in: true,
                allow_shared_receiver: true,
                extra_slices: vec![crate::picker::ExtraKiwiSelection {
                    url: url.into(),
                    mode: tdigi_core::decoder::Mode::Ft8,
                }],
            },
        )
        .unwrap();
    let saved = selected.requested.unwrap();
    assert_eq!(saved.rate_hz, 12_000);
    let mut inner = controller.0.lock().unwrap();
    let state = &mut inner.state;
    state.session_revision = Some(selected.plan_revision);
    state.begin_multi_kiwi(saved.clone(), None, PathBuf::new());
    for (id, attempt, phase, rate_hz, expected) in [
        (1, 1, Connected, 24_000, 12_000),
        (0, 1, Connecting, 12_000, 12_000),
        (0, 1, TooBusy, 24_000, 12_000),
        (0, 2, Reconnecting, 12_000, 12_000),
        (0, 2, Connected, 20_250, 20_250),
        (0, 2, Dropped, 12_000, 20_250),
        (0, 2, Reconnecting, 12_000, 20_250),
        (0, 2, Connected, 12_000, 20_250),
        (0, 3, Reconnecting, 12_000, 20_250),
        (0, 2, Connected, 12_000, 20_250),
        (0, 3, Connected, 24_000, 24_000),
        (1, 2, Connected, 12_000, 24_000),
        (0, 2, Connected, 20_250, 24_000),
    ] {
        state.update_kiwi_slice(KiwiSliceStatus {
            id,
            receiver: url.into(),
            center_hz: saved.center_hz,
            rate_hz,
            phase,
            attempt,
            negotiated_slices: Vec::new(),
            retry_in_ms: None,
            error: None,
        });
        assert_eq!(state.effective.as_ref().unwrap().rate_hz, expected);
        assert_eq!(state.session_requested.as_ref().unwrap().rate_hz, expected);
    }
    let primary = state.kiwi_slices[&0].clone();
    state.update_kiwi_slice(KiwiSliceStatus {
        receiver: "ws://other.example:8073".into(),
        attempt: 4,
        rate_hz: 12_000,
        ..primary
    });
    drop(inner);
    let state = controller.status();
    let live = state.session_requested.unwrap();
    let effective = state.effective.unwrap();
    assert_eq!(state.kiwi_slices[&0].attempt, 3);
    assert_eq!((effective.rate_hz, live.rate_hz), (24_000, 24_000));
    assert_eq!(effective.center_hz, saved.center_hz);
    assert_eq!(effective.dial_hz, saved.dial_hz);
    assert_eq!(live.offset_hz, saved.offset_hz);
    assert_eq!(live.slices.len(), saved.slices.len());
    for (actual, expected) in live.slices.iter().zip(&saved.slices) {
        assert_eq!(actual.name, expected.name);
        assert_eq!(actual.dial_hz, expected.dial_hz);
    }
    assert_eq!(serde_json::json!(state.requested), serde_json::json!(saved));
    assert_eq!(state.config_revision, selected.config_revision);
    assert_eq!(state.plan_revision, selected.plan_revision);
    assert_eq!(state.session_revision, Some(selected.plan_revision));
}

#[cfg(feature = "audio-output")]
#[test]
fn usb_audio_picker_preserves_dial_mapping_and_independent_tx_output() {
    let dir = tempfile::tempdir().unwrap();
    for (channel, cat, address) in [
        ("right", "rigctld", "127.0.0.1:4532"),
        ("iq", "rigctld", "127.0.0.1:4532"),
        ("left", "flrig", "127.0.0.1:12345"),
    ] {
        let controller = Controller::default();
        let path = dir.path().join(format!("{channel}.json"));
        controller.configure_startup(path.clone());
        controller.0.lock().unwrap().settings.transmit.output_device = "usb-out".into();
        let selection = serde_json::from_value(
            serde_json::json!({"type":"usbAudio","rateHz":48000,"centerHz":14075000,
        "settings":{"device":"usb-in","channel":channel,"swap":channel=="iq",(cat):address}}),
        )
        .unwrap();
        controller.select_source(0, selection).unwrap();
        assert_eq!(
            Settings::load(&path, true).unwrap().transmit.output_device,
            "usb-out"
        );
        let restored = Applied::restore(&path, &Cancel::new()).unwrap().unwrap();
        let requested = restored.requested();
        assert_eq!(requested.zero_offset_only, channel != "iq");
        assert_eq!(
            (requested.center_hz, requested.offset_hz, requested.rate_hz),
            (14075000, 0, 48000)
        );
        let tdigi_core::config::Source::Driver { settings, .. } = restored.config.source else {
            panic!()
        };
        assert_eq!(settings.0["device"], "usb-in");
        assert_eq!(settings.0["swap"], channel == "iq");
        assert_eq!(settings.0[cat], address);
    }
}

#[cfg(feature = "audio-output")]
#[test]
fn picking_g90_does_not_inherit_an_enabled_ptt_route() {
    use tdigi_core::settings::TransmitPtt;
    let controller = Controller::default();
    let dir = tempfile::tempdir().unwrap();
    controller.configure_startup(dir.path().join("settings.yaml"));
    {
        let mut inner = controller.0.lock().unwrap();
        inner.settings.transmit.enabled = true;
        inner.settings.transmit.ptt = Some(TransmitPtt::Ic705);
    }
    let selection = serde_json::from_value(serde_json::json!({
        "type":"usbAudio","centerHz":14074000,"rateHz":48000,
        "settings":{"device":"codec","channel":"mono","native":{"port":"COM7","model":"xiegu-g90"}}
    }))
    .unwrap();
    controller.select_source(0, selection).unwrap();
    let inner = controller.0.lock().unwrap();
    assert!(!inner.settings.transmit.enabled);
    assert!(inner.settings.transmit.ptt.is_none());
}

#[cfg(feature = "audio-output")]
#[test]
fn native_cat_picker_roundtrips_model_and_config_without_opening_a_port() {
    for (model, label, channel, kind) in [
        ("ic705", "IC-705", "mono", "usbAudio"),
        ("xiegu-g90", "Xiegu G90", "mono", "usbAudio"),
        ("kx3", "KX3", "iq", "usbIq"),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.yaml");
        let controller = Controller::default();
        controller.configure_startup(path.clone());
        let selection=serde_json::from_value(serde_json::json!({
            "type":"usbAudio","centerHz":14074000,"rateHz":48000,
            "settings":{"device":"line","channel":channel,"native":{"port":"not-opened","model":model}}
        })).unwrap();
        let current = controller
            .select_source(0, selection)
            .unwrap()
            .requested
            .unwrap();
        assert_eq!(current.source, kind);
        assert!(current.label.starts_with(label));
        let restored = Applied::restore(&path, &Cancel::new()).unwrap().unwrap();
        assert_eq!(restored.requested().label, current.label);
        let tdigi_core::config::Source::Driver { settings, .. } = restored.config.source else {
            panic!()
        };
        assert_eq!(settings.0["native"]["port"], "not-opened");
        assert_eq!(settings.0["native"]["model"], model);
    }
}

#[test]
fn idle_band_changes_keep_the_selected_iq_driver_rate() {
    let driver = |name: &str, settings| Selection::Driver {
        driver: name.into(),
        settings,
        rate_hz: 192_000,
        center_hz: 14_074_000,
    };
    for selection in [
        driver(
            "openhpsdr",
            serde_json::json!({"endpoint":"127.0.0.1:1024","protocol":2}),
        ),
        driver(
            "tci",
            serde_json::json!({"endpoint":"127.0.0.1:50001","stream":"iq"}),
        ),
        driver(
            "smartsdr",
            serde_json::json!({"address":"127.0.0.1:4992","slice":2}),
        ),
        #[cfg(feature = "audio-output")]
        Selection::UsbAudio {
            settings: serde_json::from_value(serde_json::json!({"device":"usb-in","channel":"iq"}))
                .unwrap(),
            rate_hz: 192_000,
            center_hz: 14_074_000,
        },
    ] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.yaml");
        let controller = Controller::default();
        controller.configure_startup(path.clone());
        let initial = controller.select_source(0, selection).unwrap();
        let selected = controller.select_band(initial.config_revision, 40).unwrap();
        let plan = selected.requested.unwrap();
        assert_eq!(plan.rate_hz, 192_000);
        assert_eq!(plan.dial_hz, 7_074_000);
        let restored = Applied::restore(&path, &Cancel::new())
            .unwrap()
            .unwrap()
            .requested();
        assert_eq!(restored.source, plan.source);
        assert_eq!(restored.rate_hz, plan.rate_hz);
        assert_eq!(restored.dial_hz, plan.dial_hz);
    }
}

#[test]
fn openhpsdr_selection_is_live_and_checks_protocol_before_connecting() {
    let selection = |protocol| Selection::Driver {
        driver: "openhpsdr".into(),
        rate_hz: 96000,
        center_hz: 14074000,
        settings: serde_json::json!({"endpoint":"127.0.0.1:1024","protocol":protocol,"attenuation_db":12}),
    };
    let controller = Controller::default();
    assert!(controller.select_source(0, selection(3)).is_err());
    let requested = controller
        .select_source(0, selection(2))
        .unwrap()
        .requested
        .unwrap();
    assert_eq!(requested.source, "openhpsdr");
    assert_eq!(requested.rate_hz, 96000);
    assert_eq!(requested.dial_hz, 14074000);
    assert!(requested.live);
}

#[test]
fn tci_audio_picker_keeps_a_single_zero_offset_slice() {
    let controller = Controller::default();
    let select = |settings| Selection::Driver {
        driver: "tci".into(),
        rate_hz: 48000,
        center_hz: 14074000,
        settings,
    };
    let bad = select(
        serde_json::json!({"endpoint":"127.0.0.1:50001","stream":"audio","secret":"redacted"}),
    );
    assert!(controller.select_source(0, bad).is_err());
    let audio = select(serde_json::json!({"endpoint":"127.0.0.1:50001","stream":"audio"}));
    let requested = controller
        .select_source(0, audio)
        .unwrap()
        .requested
        .unwrap();
    assert!(requested.live);
    assert_eq!(requested.slices.len(), 1);
    assert_eq!(requested.offset_hz, 0);
    assert!(requested.planned_slices.is_empty());
    assert_eq!(
        serde_json::to_value(&requested).unwrap()["zeroOffsetOnly"],
        true
    );
}

#[test]
fn explicit_network_iq_streams_keep_the_offset_control_without_inventing_dials() {
    for (driver, settings) in [
        (
            "tci",
            serde_json::json!({"endpoint":"127.0.0.1:50001","stream":"iq"}),
        ),
        (
            "smartsdr",
            serde_json::json!({"address":"127.0.0.1:4992","audio":false}),
        ),
    ] {
        let selection = Selection::Driver {
            driver: driver.into(),
            rate_hz: 48_000,
            center_hz: 14_074_000,
            settings,
        };
        let plan = Controller::default()
            .select_source(0, selection)
            .unwrap()
            .requested
            .unwrap();
        assert!(plan.planned_slices.is_empty());
        assert!(!plan.zero_offset_only);
    }
}

#[test]
fn smartsdr_picker_preserves_dax_audio_and_rejects_invalid_rates() {
    let selection = |rate_hz| Selection::Driver {
        driver: "smartsdr".into(),
        rate_hz,
        center_hz: 14_074_000,
        settings: serde_json::json!({"address":"127.0.0.1:4992","audio":true,"slice":2,"mode":"DIGU"}),
    };
    let controller = Controller::default();
    assert!(controller.select_source(0, selection(96_000)).is_err());
    let state = controller.select_source(0, selection(48_000)).unwrap();
    let plan = state.requested.unwrap();
    assert!(plan.live && plan.label.contains("SmartSDR"));
    assert_eq!(plan.dial_hz, 14_074_000);
    assert!(plan.planned_slices.is_empty());
    assert!(plan.zero_offset_only);
    let inner = controller.0.lock().unwrap();
    let source = inner.applied.as_ref().unwrap().connection_source();
    assert!(tdigi_core::radio::smartsdr::is_audio(&source));
}

#[test]
fn kiwi_custom_cuts_use_the_requested_mode_and_do_not_follow_a_new_receiver() {
    let root = tempfile::tempdir().unwrap();
    let config_path = root.path().join("kiwi.yaml");
    fs::write(&config_path, r#"version: 1
swl: true
source: {type: web_sdr, url: "ws://first.example", rate: 12000, freq_hz: 14074000, opted_in: true, low_cut_hz: 0, high_cut_hz: 2000}
receive_plan: {kind: explicit, slices: [{name: cw, mode: CW, decoder: cw, offset_hz: 0}]}
"#).unwrap();
    let controller = Controller::default();
    let imported = controller
        .select_source(0, Selection::File { config_path })
        .unwrap();
    assert!(
        controller
            .select_band(imported.config_revision, 20)
            .is_err()
    );
    let tuned = controller
        .select_band_mode(
            imported.config_revision,
            20,
            Some(tdigi_core::decoder::Mode::Cw),
        )
        .unwrap();
    let cw = tuned.requested.unwrap();
    assert_eq!((cw.dial_hz, cw.offset_hz), (14_059_300, 150));
    let selected = controller
        .select_source(
            tuned.config_revision,
            Selection::WebSdr {
                url: "ws://next.example".into(),
                extra_slices: Vec::new(),
                allow_shared_receiver: false,
                password: None,
                opted_in: true,
            },
        )
        .unwrap();
    let ft8 = selected.requested.unwrap();
    assert_eq!((ft8.center_hz, ft8.dial_hz), (14_078_500, 14_074_000));
}

#[test]
fn band_rtty_captures_baudot_at_the_15m_dial() {
    use std::{f64::consts::TAU, io::Write, net::TcpListener};
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.yaml");
    fs::write(
        &path,
        format!(
            r#"version: 1
swl: true
source: {{type: rtl_tcp, endpoint: "{}", receiver_profile: tuner, rate: 240000, freq_hz: 21030000}}
receive_plan: {{kind: band, meters: 15}}
decode: {{hidden_modes: [FT8, FT4, CW, JS8Call, OLIVIA, PSK31]}}
"#,
            listener.local_addr().unwrap()
        ),
    )
    .unwrap();
    let controller = Controller::default();
    controller.configure_startup(path);
    let start = controller.auto_start(dir.path().into()).unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut stream = loop {
        if let Ok((peer, _)) = listener.accept() {
            break peer;
        }
        assert!(
            Instant::now() < deadline,
            "{:?}",
            controller.snapshot().last_error
        );
        thread::sleep(Duration::from_millis(10));
    };
    stream.write_all(b"RTL0\0\0\0\0\0\0\0\0").unwrap();
    // rtl_tcp discards one second at startup. Send USB Baudot CQ at 21.085 MHz.
    let mut iq = vec![128; 2 * 240_000];
    let mut phase = 0.0_f64;
    let mut tone = |mark, half_bits| {
        let hz = 55_000.0 + if mark { 1585.0 } else { 1415.0 };
        for _ in 0..half_bits * 2640 {
            phase += TAU * hz / 240_000.0;
            iq.extend([phase.cos(), phase.sin()].map(|x| (128.0 + 90.0 * x) as u8));
        }
    };
    tone(true, 28);
    for letter in [14, 23] {
        tone(false, 2);
        for bit in 0..5 {
            tone(letter & (1 << bit) != 0, 2);
        }
        tone(true, 3);
    }
    tone(true, 28);
    for chunk in iq.chunks(32_768) {
        stream.write_all(chunk).unwrap();
        thread::sleep(Duration::from_millis(15));
    }
    loop {
        let state = controller.snapshot();
        let text: String = state
            .records
            .iter()
            .filter(|r| r.mode == "RTTY" && r.dial_hz == 21_085_000)
            .map(|r| r.message.as_str())
            .collect();
        if text == "CQ" {
            assert_eq!(state.phase, Phase::Running);
            assert!(state.session_requested.as_ref().unwrap().slices[0].decoder_available);
            assert_eq!(
                state.slice_states["rtty"].phase,
                tdigi_core::session::SlicePhase::Capturing
            );
            break;
        }
        assert!(Instant::now() < deadline, "{text:?} {:?}", state.last_error);
        thread::sleep(Duration::from_millis(10));
    }
    controller.stop(start.session_id);
}

#[test]
fn ic7760_iq_picker_selects_a_fixed_rate_without_opening_cat() {
    let selection = serde_json::from_str(r#"{"type":"ic7760-iq"}"#).unwrap();
    let controller = Controller::default();
    let state = controller.select_source(0, selection).unwrap();
    let requested = state.requested.unwrap();
    assert_eq!(requested.source, "ic7760-iq");
    assert_eq!(requested.rate_hz, 1_920_000);
    assert!(requested.live);
    assert!(!requested.zero_offset_only);
    assert!(requested.gain.is_none());
    assert!(controller.select_band(state.config_revision, 40).is_err());
}

#[test]
fn cw_choice_updates_the_running_plan_and_survives_restart() {
    use tdigi_core::settings::CwDecoderChoice;
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("config.yaml");
    fs::write(&path, IC7760_MAIN).unwrap();
    let controller = Controller::default().with_offline_reporter(true);
    controller.configure_startup(path.clone());
    controller.reload_settings().unwrap();
    let (revision, mut settings) = {
        let mut inner = controller.0.lock().unwrap();
        let state = &mut inner.state;
        state.phase = Phase::Running;
        state.session_requested = state.requested.clone();
        state.session_revision = Some(state.plan_revision);
        assert_eq!(state.requested.as_ref().unwrap().slices[0].decoder, "cw");
        (state.config_revision, inner.settings.clone())
    };
    settings
        .decode
        .cw_decoders
        .insert("cw".into(), CwDecoderChoice::Vail);
    controller.apply_settings(revision, settings).unwrap();
    let state = controller.status();
    assert_eq!(state.session_revision, Some(state.plan_revision));
    assert_eq!(state.session_requested.unwrap().slices[0].decoder, "vail");
    assert_eq!(
        Applied::restore(&path, &Cancel::new())
            .unwrap()
            .unwrap()
            .config
            .slices[0]
            .decoder,
        "vail"
    );
}
