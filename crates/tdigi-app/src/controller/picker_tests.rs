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

#[test]
fn band_presets_decode_three_modes_on_the_same_receiver() {
    let controller = Controller::default();
    let selected = controller
        .select_source(0, rtl("127.0.0.1:1234".into()))
        .unwrap();
    let requested = selected.requested.as_ref().unwrap();
    assert_eq!(requested.planned_slices.len(), 1);
    assert_eq!(requested.planned_slices[0].mode, "JS8Call");
    assert_eq!(requested.planned_slices[0].dial_hz, 14_078_000);
    assert!(!requested.planned_slices[0].decoder_available);
    assert!(!requested.slices.iter().any(|slice| slice.mode == "JS8Call"));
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
            (Mode::Cw, 9_300, 14_059_300)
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
            (Mode::Cw, -20_700, 7_029_300)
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
            (Mode::Cw, 9_300, 14_059_300)
        ]
    );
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
        os::unix::fs::PermissionsExt,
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
        fs::write(
            &decoder,
            "#!/bin/sh\n[ \"$1\" = --help ] && exit 0\nexit 91\n",
        )
        .unwrap();
        fs::set_permissions(&decoder, fs::Permissions::from_mode(0o755)).unwrap();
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
        let selected = controller
            .select_source(0, soapy(lite["id"].as_str().unwrap()))
            .unwrap();
        assert!(selected.requested.unwrap().label.contains(label));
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
        fs::write(&decoder, "#!/bin/sh\necho '<DecodeFinished> 0 0 0'\n").unwrap();
        fs::set_permissions(&decoder, fs::Permissions::from_mode(0o700)).unwrap();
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
        let bad = Controller::default();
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
        bad.start_selected(failed.config_revision, None, dir.into())
            .unwrap();
        let retry = wait_for(&bad, Phase::Running);
        assert_eq!(retry.effective.as_ref().unwrap().dial_hz, 7_074_000);
        bad.stop(retry.session_id);
        wait_for(&bad, Phase::Idle);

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
    while [ ! -f "$0.release" ]; do sleep 0.01; done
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
                    .transmit_context(revision, tdigi_core::decoder::Mode::Ft8)
                    .is_ok()
            );
        }
        let marker = decoder.with_extension("ready");
        fs::write(decoder.with_extension("hold"), []).unwrap();
        let (ready, started) = std::sync::mpsc::channel();
        let (release, resume) = std::sync::mpsc::channel();
        let idle = thread::scope(|scope| {
            let marker = &marker;
            let gate = scope.spawn(move || {
                let deadline = Instant::now() + Duration::from_secs(5);
                while fs::read_to_string(marker).unwrap_or_default().is_empty() {
                    assert!(Instant::now() < deadline, "jt9 probe did not start");
                    thread::sleep(Duration::from_millis(5));
                }
                ready.send(()).unwrap();
                // Release even a blocked command before the probe's two-second timeout.
                let stopped = resume.recv_timeout(Duration::from_secs(1)).is_ok();
                fs::write(decoder.with_extension("release"), []).unwrap();
                stopped
            });
            let accepted = controller.select_band(revision, 40);
            started.recv_timeout(Duration::from_secs(6)).unwrap();
            let during = controller.snapshot();
            #[cfg(feature = "audio-output")]
            let arm = controller.transmit_context(revision, tdigi_core::decoder::Mode::Ft8);
            let stopping = controller.stop(running.session_id);
            let _ = release.send(());
            let responsive = gate.join().unwrap();
            let idle = wait_for(&controller, Phase::Idle);
            assert!(
                responsive,
                "Band selection or Stop waited for jt9 discovery"
            );
            assert!(accepted.unwrap().retuning && during.retuning);
            assert_eq!(during.phase, Phase::Running);
            assert_eq!(during.effective.as_ref().unwrap().dial_hz, 14_074_000);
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
        assert!(
            !fs::read_to_string(dir.join("retune-ok.log"))
                .unwrap()
                .contains("RF 7010000")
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
            2 + usize::from(band.ft4_hz.is_some())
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
fn settings_consent_is_identity_bound_and_revoked_even_when_save_fails() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("config.yaml");
    let controller = Controller::default().with_offline_reporter(true);
    controller.configure_startup(path.clone());
    let mut candidate = controller.0.lock().unwrap().settings.clone();
    candidate.station.call = "N1DQ".into();
    candidate.station.grid = "FN42hn".into();
    candidate.reporting.psk_reporter.enabled = true;
    controller.apply_settings(0, candidate).unwrap();
    assert!(!controller.0.lock().unwrap().reporter.status().enabled);
    let mut candidate = controller.0.lock().unwrap().settings.clone();
    candidate.reporting.psk_reporter.enabled = true;
    controller.apply_settings(1, candidate).unwrap();
    assert!(controller.0.lock().unwrap().reporter.status().enabled);
    let mut stale = controller.0.lock().unwrap().settings.clone();
    stale.reporting.psk_reporter.enabled = false;
    assert!(controller.apply_settings(1, stale).is_err());
    assert!(!controller.0.lock().unwrap().reporter.status().enabled);
    let mut reenabled = controller.0.lock().unwrap().settings.clone();
    reenabled.reporting.psk_reporter.enabled = true;
    controller.apply_settings(2, reenabled).unwrap();
    assert!(controller.0.lock().unwrap().reporter.status().enabled);
    let bytes = fs::read(&path).unwrap();
    fs::write(&path, [bytes.as_slice(), b"\n# separate writer\n"].concat()).unwrap();
    let mut candidate = controller.0.lock().unwrap().settings.clone();
    candidate.reporting.psk_reporter.enabled = false;
    assert!(controller.apply_settings(3, candidate).is_err());
    assert!(!controller.0.lock().unwrap().reporter.status().enabled);
}

#[test]
fn restored_import_keeps_named_slices_when_gain_changes() {
    let temp = tempfile::tempdir().unwrap();
    let saved = temp.path().join("last-receiver.json");
    let yaml = temp.path().join("custom.yaml");
    let socket = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = socket.local_addr().unwrap().to_string();
    drop(socket);
    fs::write(
        &yaml,
        include_str!("../../../../examples/m1-rtl-tcp.yaml")
            .replace("127.0.0.1:1234", &endpoint)
            .replace("name: ft8", "name: imported-ft8")
            .replace(
                "decoder: jt9}]",
                "decoder: jt9}, {name: imported-ft4, mode: FT4, offset_hz: 31000, decoder: jt9}]",
            ),
    )
    .unwrap();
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
    use std::os::unix::fs::PermissionsExt;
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
    fs::write(&decoder, "#!/bin/sh\nexit 0\n").unwrap();
    fs::set_permissions(&decoder, fs::Permissions::from_mode(0o755)).unwrap();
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
    listener
        .set_read_timeout(Some(Duration::from_millis(600)))
        .unwrap();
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
    reporter.on_event(&SessionEvent::DecodeInEpoch {
        context: RfContext {
            receiver_id: "test".into(),
            session_id: 1,
            rf_epoch: 0,
            slice_id: "ft8".into(),
        },
        record: ReceiveRecord::Digital(Decode {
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
    assert_eq!(reporter.status().queued, 1);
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
    writing.recv_timeout(Duration::from_secs(2)).unwrap();
    let revoke = controller.clone();
    let reopened_path = path.clone();
    let (done, completed) = std::sync::mpsc::channel();
    let disabler = thread::spawn(move || {
        revoke.revoke_reporting().unwrap();
        let fresh = Controller::default().with_offline_reporter(true);
        fresh.configure_startup(reopened_path);
        done.send(fresh.settings_view().reporter.enabled).unwrap();
    });
    let deadline = Instant::now() + Duration::from_secs(2);
    while controller.settings_view().reporter.enabled && Instant::now() < deadline {
        thread::yield_now();
    }
    assert!(!controller.settings_view().reporter.enabled);
    assert!(completed.recv_timeout(Duration::from_millis(100)).is_err());
    release.send(()).unwrap();
    assert!(!completed.recv_timeout(Duration::from_secs(2)).unwrap());
    disabler.join().unwrap();
    writer.join().unwrap().unwrap();
    assert!(!controller.settings_view().reporter.enabled);
    assert!(listener.recv(&mut [0; 952]).is_err());
    assert_eq!(reporter.status().queued, 0);
    assert!(
        !SettingsFile::load(&path)
            .unwrap()
            .settings
            .reporting
            .psk_reporter
            .enabled
    );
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
            Applied::select(rtl("127.0.0.1:1234".into()), &Catalog::default(), cancel).map(Some)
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
