//! Exercise the dynamically loaded Soapy ABI and the production RX path without USB hardware.
#![cfg(all(any(target_os = "linux", target_os = "macos"), feature = "soapy"))]

#[path = "soapy/harness.rs"]
mod harness;
#[allow(dead_code)]
// Shared M1 test signal and simulator; the CLI replay tests use the other helpers.
mod support;

use std::{
    env, fs,
    io::Read,
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant},
};

use support::{CENTER, OFFSET, RATE, START};
use tdigi_core::{
    Cancel, Cancelled, Result, Session,
    config::{Slice, open_source, parse_config, validate},
    decoder::{Mode, Provenance},
    listen::NullSink,
    radio::{CentreProvenance, TuningCapability},
    session::{Monitor, MonitorControl, SessionEvent, SlicePhase, VfoState},
    source::{GapKind, IqBlock, IqSource, ReadOutcome, SourceInfo, soapy},
};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

fn open(serial: &str, gain: &str, cancel: &Cancel) -> Result<Box<dyn IqSource>> {
    let yaml = format!(
        "swl: true\nsource: {{type: soapy, driver: tdigi_fixture, serial: {serial}, channel: 0, rate: {RATE}, freq_hz: {CENTER}, gain: {gain}}}\nslices: [{{name: ft8, mode: FT8, offset_hz: {OFFSET}, decoder: jt9}}]"
    );
    let config = parse_config(&yaml)?;
    validate(&config, true)?;
    open_source(config.source, cancel)
}

// Replay the fixture's UTC through the real live source. Wall time at CI startup is arbitrary.
// Every IQ sample, source error, first index and gap still comes from the native module.
struct FixtureClock {
    inner: Box<dyn IqSource>,
    start: OffsetDateTime,
    after_gap: bool,
}

impl IqSource for FixtureClock {
    fn info(&self) -> SourceInfo {
        SourceInfo {
            start_utc: self.start + time::Duration::seconds(if self.after_gap { 15 } else { 0 }),
            ..self.inner.info()
        }
    }
    fn is_live(&self) -> bool {
        self.inner.is_live()
    }
    fn read_block(&mut self, cancel: &Cancel) -> Result<Option<IqBlock>> {
        self.inner.read_block(cancel)
    }
    fn read_next(&mut self, cancel: &Cancel) -> Result<ReadOutcome> {
        let outcome = self.inner.read_next(cancel)?;
        if matches!(outcome, ReadOutcome::Gap { .. }) {
            self.after_gap = true;
        }
        Ok(outcome)
    }
}

fn recorded(dir: &Path, serial: &str) -> String {
    fs::read_to_string(dir.join(format!("{serial}.log"))).unwrap_or_default()
}

fn wait_for_event(dir: &Path, serial: &str, event: &str) {
    let deadline = Instant::now() + Duration::from_secs(3);
    while !recorded(dir, serial).lines().any(|line| line == event) {
        assert!(Instant::now() < deadline, "{serial}: missing {event}");
        thread::sleep(Duration::from_millis(5));
    }
}

fn exercise_format(dir: &Path, serial: &str, gain: &str) {
    let signed = matches!(serial, "cs16" | "fallback");
    let cancel = Cancel::new();
    let mut source = open(serial, gain, &cancel).unwrap();
    let ReadOutcome::Block(block) = source.read_next(&cancel).unwrap() else {
        panic!("missing first retained block");
    };
    if gain != "auto" {
        assert_eq!(source.gain_db(), Some(19.7));
    }
    assert_eq!(block.first_index, 0);
    assert_eq!(
        block.samples.len(),
        3001,
        "native short read was padded or truncated"
    );
    let mut fixture = fs::File::open(dir.join("sample.cf32")).unwrap();
    for actual in block.samples {
        for actual in [actual.re, actual.im] {
            let mut bytes = [0; 4];
            fixture.read_exact(&mut bytes).unwrap();
            let expected = f32::from_le_bytes(bytes);
            let expected = if signed {
                expected.clamp(-1.0, 1.0)
            } else {
                expected
            };
            assert!(
                (actual - expected).abs() <= 0.5 / 2048.0,
                "{actual} vs {expected}"
            );
        }
    }
    drop(source);

    let start = OffsetDateTime::parse(START, &Rfc3339).unwrap();
    let source = FixtureClock {
        inner: open(serial, gain, &cancel).unwrap(),
        start,
        after_gap: false,
    };
    assert_eq!(source.info().rate_hz, RATE);
    assert_eq!(source.info().rf_center_hz, CENTER);
    let mut records = Vec::new();
    let session = Session::new(
        Box::new(source),
        "ft8".into(),
        OFFSET,
        &support::executable("TDIGI_JT9", "jt9"),
    )
    .unwrap();
    let stats = session
        .run(&cancel, |record| {
            records.push(record);
            if records.len() == 2 {
                cancel.cancel();
            }
        })
        .unwrap();
    assert_eq!(stats.slots_decoded, 1);
    assert_eq!(stats.slots_dropped, 0);
    let gap = serial == "gap";
    assert_eq!(stats.overflows, u64::from(gap));
    assert_eq!(stats.unknown_gaps, u64::from(gap));
    assert_eq!(stats.dropped_samples, if gap { 37 } else { 0 });
    assert!(stats.captured_samples >= u64::from(RATE) * if gap { 29 } else { 15 });
    records.sort_by_key(|r| r.df_hz);
    let usb = include_str!("data/expected.tsv")
        .lines()
        .filter(|r| r.starts_with("usb\t"));
    assert_eq!(
        records.len(),
        usb.clone().count(),
        "wrong number of FT8 rows"
    );
    for (record, expected) in records.iter().zip(usb) {
        let row: Vec<_> = expected.split('\t').collect();
        assert_eq!(record.message, row[4]);
        assert_eq!(record.mode.to_string(), row[2]);
        assert!(record.dt_s.is_finite() && record.dt_s.abs() <= 0.3);
        assert!(record.df_hz.abs_diff(row[3].parse().unwrap()) <= 4);
        assert_eq!(
            record.slot_utc,
            start + time::Duration::seconds(if gap { 15 } else { 0 })
        );
        assert_eq!(record.dial_hz, CENTER + OFFSET);
        assert_eq!(record.provenance, Provenance::Live);
    }
    let log = recorded(dir, serial);
    assert!(
        log.lines()
            .any(|line| line == if signed { "CS16" } else { "CF32" })
    );
    if serial == "fallback" {
        assert!(log.lines().any(|line| line == "reject-CF32"));
    }
    let gain_event = if gain == "auto" {
        "auto"
    } else {
        "gain 19.700000"
    };
    assert!(log.lines().any(|line| line == gain_event), "{log}");
}

fn exercise_v4l(dir: &Path) {
    for (center, gain) in [(14_050_000, "auto"), (7_050_000, "{manual_db: 19.7}")] {
        let yaml = format!(
            "swl: true\nsource: {{type: soapy, driver: rtlsdr, serial: v4l, channel: 0, rate: {RATE}, freq_hz: {center}, gain: {gain}}}\nslices: [{{name: ft8, mode: FT8, offset_hz: {OFFSET}, decoder: jt9}}]"
        );
        let cancel = Cancel::new();
        let mut source = open_source(parse_config(&yaml).unwrap().source, &cancel).unwrap();
        assert_eq!(source.info().rf_center_hz, center);
        if gain == "auto" {
            assert_eq!(source.gain_db(), None);
            for _ in 0..2 {
                assert!(matches!(
                    source.read_next(&cancel).unwrap(),
                    ReadOutcome::Gap {
                        kind: GapKind::Overflow,
                        missing_samples: None,
                    }
                ));
            }
        } else {
            assert_eq!(source.gain_db(), Some(19.7));
        }
        let before = OffsetDateTime::now_utc();
        let ReadOutcome::Block(block) = source.read_next(&cancel).unwrap() else {
            panic!("missing first settled RTL block");
        };
        assert_eq!(block.first_index, 0);
        assert_eq!(
            block.samples[0].re, RATE as f32,
            "discard exactly one second of valid IQ"
        );
        if gain == "auto" {
            let duration = time::Duration::nanoseconds(
                block.samples.len() as i64 * 1_000_000_000 / i64::from(RATE),
            );
            assert!(
                (before..=OffsetDateTime::now_utc())
                    .contains(&(source.info().start_utc + duration))
            );
        }
    }
    let log = recorded(dir, "v4l");
    let profile = soapy::resolve("rtlsdr", "v4l", &Cancel::new())
        .unwrap()
        .profile();
    assert_eq!(profile.model, soapy::ReceiverModel::BlogV4Lite);
    for expected in [
        format!("direct_samp={}", u8::from(profile.direct_sampling)),
        format!("biastee={}", profile.bias_tee),
    ] {
        assert_eq!(
            log.lines().filter(|line| *line == expected).count(),
            2,
            "{log}"
        );
    }
    for expected in ["RF 14050000", "RF 7050000"] {
        assert!(log.lines().any(|line| line == expected), "{log}");
    }
}

fn exercise_retuned_session(source: soapy::SoapySource, expected: CentreProvenance) {
    let center = source.info().rf_center_hz;
    let state = VfoState::initial(&source, 1, center + OFFSET);
    let control = MonitorControl::default();
    control.listen(1, true, state.plan);
    let monitor = Monitor {
        control,
        view: state.scope_view,
        state,
        sink: Box::new(|| Ok(Box::new(NullSink::new(48_000)))),
        offline_drain: false,
        observer: Box::new(|_, _, _, _, _| {}),
    };
    let slices = [0, OFFSET].map(|offset_hz| Slice {
        name: format!("cw-{offset_hz}"),
        mode: Mode::Cw,
        offset_hz,
        decoder: "cw".into(),
    });
    let session = Session::new_multi(Box::new(source), &slices, Path::new("")).unwrap();
    let cancel = Cancel::new();
    let mut states = Vec::new();
    let (listening, started) = std::sync::mpsc::sync_channel(1);
    let vfo = thread::scope(|scope| {
        let worker = scope.spawn(|| {
            session.run_monitored(
                &cancel,
                |event| match event {
                    SessionEvent::SliceState(state) if state.phase != SlicePhase::CaptureEnded => {
                        states.push(state);
                    }
                    SessionEvent::VfoState(state) if state.phase == "listening" => {
                        let _ = listening.try_send(state);
                    }
                    _ => {}
                },
                monitor,
            )
        });
        let vfo = started.recv_timeout(Duration::from_secs(10));
        cancel.cancel();
        assert!(worker.join().unwrap().unwrap().captured_samples > 0);
        vfo.expect("listening must remain available after retune")
    });
    let verified = expected == CentreProvenance::Verified;
    assert_eq!(vfo.centre_verified, verified);
    assert_eq!(vfo.center_hz, center);
    assert_eq!(vfo.rf_epoch, 0);
    assert_eq!(states.len(), slices.len());
    for (state, slice) in states.iter().zip(&slices) {
        assert_eq!(state.dial_hz, center + slice.offset_hz);
        assert_eq!(state.offset_hz, verified.then_some(slice.offset_hz));
        assert_eq!(
            state.phase,
            if verified {
                SlicePhase::Capturing
            } else {
                SlicePhase::CentreUnverified
            }
        );
    }
}

fn exercise_retune(dir: &Path) {
    let cancel = Cancel::new();
    let try_open_rx = |driver: &str, serial: &str| {
        let selector = soapy::resolve(driver, serial, &cancel).unwrap();
        soapy::SoapySource::open(
            &selector,
            0,
            RATE,
            CENTER,
            tdigi_core::config::SoapyGain::Auto,
            &cancel,
        )
    };
    let open_rx = |driver: &str, serial: &str| try_open_rx(driver, serial).unwrap();
    let target = 14_150_000;
    for (driver, serial, expected) in [
        ("rtlsdr", "retune-ok", CentreProvenance::Verified),
        (
            "tdigi_fixture",
            "retune-generic",
            CentreProvenance::Requested,
        ),
    ] {
        let mut source = open_rx(driver, serial);
        assert!(!source.has_unverified_retune());
        assert_eq!(
            matches!(source.tuning_capability(), TuningCapability::Verified(_)),
            expected == CentreProvenance::Verified
        );
        let first = source.read_block(&cancel).unwrap().unwrap();
        assert_eq!(first.samples[0].re, CENTER as f32);
        source.set_interactive(true);
        let result = source.set_rx_center(target, &cancel).unwrap();
        assert_eq!(result.info.rf_center_hz, target);
        assert_eq!(result.provenance, expected);
        assert_eq!(source.centre_provenance(), expected);
        assert_eq!(result.discarded_samples, u64::from(RATE));
        let first = source.read_block(&cancel).unwrap().unwrap();
        assert_eq!(first.first_index, 0);
        assert!(first.samples.len() <= 1920);
        assert!(first.samples.iter().all(|s| s.re == target as f32));
        assert_eq!(first.samples[0].im, RATE as f32, "exact settling discard");
        assert_eq!(source.info().start_utc, result.info.start_utc);
        let second = source.read_block(&cancel).unwrap().unwrap();
        assert_eq!(second.first_index, first.samples.len() as u64);
        drop(source);
        let log = recorded(dir, serial);
        let lines: Vec<_> = log.lines().collect();
        let expected_sequence = [
            "activate",
            "deactivate",
            "close",
            "RF 14150000",
            "CF32",
            "activate",
        ];
        assert!(
            lines
                .windows(expected_sequence.len())
                .any(|window| window == expected_sequence),
            "{log}"
        );

        let mut source = open_rx(driver, serial);
        source.set_rx_center(target, &cancel).unwrap();
        exercise_retuned_session(source, expected);
    }

    let change = dir.join("change-on-activate");
    for (setting, label) in [("rate", "sample rate"), ("frequency", "center frequency")] {
        fs::write(&change, setting).unwrap();
        let error = try_open_rx("rtlsdr", "retune-ok")
            .err()
            .expect("accepted a mismatched initial activation");
        assert!(error.to_string().contains(label), "{error}");
        fs::remove_file(&change).unwrap();

        let mut source = open_rx("rtlsdr", "retune-ok");
        fs::write(&change, setting).unwrap();
        let error = source.set_rx_center(target, &cancel).unwrap_err();
        assert!(error.to_string().contains(label), "{error}");
        assert_eq!(source.info().rf_center_hz, CENTER);
        assert_eq!(source.centre_provenance(), CentreProvenance::Requested);
        assert!(source.read_block(&cancel).is_err());
        assert!(!recorded(dir, "retune-ok").contains("read mismatched IQ"));
        fs::remove_file(&change).unwrap();
    }

    let mut source = open_rx("rtlsdr", "retune-bad");
    assert!(source.set_rx_center(1, &cancel).is_err(), "preflight");
    assert!(
        source.read_block(&cancel).unwrap().is_some(),
        "preflight must preserve prior segment"
    );
    let error = source.set_rx_center(target, &cancel).unwrap_err();
    assert!(error.to_string().contains("read back"), "{error}");
    assert!(
        source.read_block(&cancel).is_err(),
        "failed readback must not resume old IQ"
    );
    assert_eq!(source.centre_provenance(), CentreProvenance::Requested);
    drop(source);
    let log = recorded(dir, "retune-bad");
    assert_eq!(log.lines().filter(|line| *line == "activate").count(), 1);

    let mut source = open_rx("rtlsdr", "retune-stall");
    thread::scope(|scope| {
        let worker = scope.spawn(|| source.set_rx_center(target, &cancel));
        wait_for_event(dir, "retune-stall", "waiting");
        cancel.cancel();
        assert!(worker.join().unwrap().unwrap_err().is::<Cancelled>());
    });
    assert!(source.read_block(&Cancel::new()).is_err());
}

fn exercise_settling_timeout(dir: &Path, serial: &str) {
    let cancel = Cancel::new();
    let selector = soapy::resolve("rtlsdr", serial, &cancel).unwrap();
    let start = Instant::now();
    let opened = soapy::SoapySource::open(
        &selector,
        0,
        RATE,
        CENTER,
        tdigi_core::config::SoapyGain::Auto,
        &cancel,
    );
    let error = if matches!(serial, "retune-trickle-1" | "retune-late-gap") {
        opened
            .err()
            .expect("startup outlived the settling deadline")
    } else {
        let mut source = opened.unwrap();
        let first = source.read_block(&cancel).unwrap().unwrap();
        assert_eq!(first.samples[0].im, RATE as f32);
        let error = source.set_rx_center(14_150_000, &cancel).unwrap_err();
        assert_eq!(source.centre_provenance(), CentreProvenance::Requested);
        assert!(source.read_block(&cancel).is_err());
        assert!(recorded(dir, serial).ends_with("deactivate\nclose\n"));
        error
    };
    assert_eq!(
        error.to_string(),
        "Soapy RX idle for 5 seconds without valid IQ",
        "{serial}"
    );
    assert!(start.elapsed() >= Duration::from_secs(5), "{serial}");
}

fn exercise_failures(dir: &Path) {
    let cancel = Cancel::new();
    assert!(
        soapy::resolve("tdigi_fixture", "", &cancel)
            .unwrap_err()
            .to_string()
            .contains("ambiguous")
    );
    assert!(soapy::resolve("tdigi_fixture", "nonexistent", &cancel).is_err());
    let duplicates: Vec<_> = soapy::enumerate(&cancel)
        .unwrap()
        .into_iter()
        .filter(|d| d.driver == "rtlsdr" && d.serial == "shared")
        .collect();
    assert_eq!(duplicates.len(), 2);
    for descriptor in duplicates {
        let probe = soapy::probe(&descriptor, 0, &cancel).unwrap_err();
        let open = soapy::SoapySource::open(
            &descriptor,
            0,
            RATE,
            CENTER,
            tdigi_core::config::SoapyGain::Auto,
            &cancel,
        )
        .err()
        .unwrap();
        for error in [probe, open] {
            let message = error.to_string();
            assert!(
                message.contains("distinct serials") && message.contains("rtl_eeprom -s"),
                "{message}"
            );
        }
    }
    assert!(
        recorded(dir, "shared").is_empty(),
        "opened an ambiguous RTL device"
    );
    let radio = soapy::resolve("tdigi_fixture", "cf32", &cancel).unwrap();
    assert!(soapy::probe(&radio, 1, &cancel).is_err());
    for serial in ["bad-rate", "bad-frequency", "bad-scale"] {
        assert!(
            open(serial, "auto", &Cancel::new()).is_err(),
            "accepted wrong readback on {serial}"
        );
        assert!(!recorded(dir, serial).lines().any(|line| line == "activate"));
    }
    assert!(open("cf32", "{manual_db: 58}", &Cancel::new()).is_err());

    let cancel = Cancel::new();
    let mut unplug = open("unplug", "auto", &cancel).unwrap();
    assert!(matches!(
        unplug.read_next(&cancel).unwrap(),
        ReadOutcome::Block(_)
    ));
    assert!(
        unplug.read_next(&cancel).is_err(),
        "a disconnected device must fail"
    );
    let mut corrupt = open("corruption", "auto", &cancel).unwrap();
    assert!(matches!(
        corrupt.read_next(&cancel).unwrap(),
        ReadOutcome::Block(_)
    ));
    assert!(matches!(
        corrupt.read_next(&cancel).unwrap(),
        ReadOutcome::Gap {
            kind: GapKind::Corruption,
            missing_samples: None,
        }
    ));
    let earliest = OffsetDateTime::now_utc();
    let ReadOutcome::Block(recovered) = corrupt.read_next(&cancel).unwrap() else {
        panic!("missing first block after corruption");
    };
    assert_eq!(recovered.first_index, 0);
    let duration = time::Duration::nanoseconds(
        recovered.samples.len() as i64 * 1_000_000_000 / i64::from(RATE),
    );
    let receipt = corrupt.info().start_utc + duration;
    assert!(
        (earliest..=OffsetDateTime::now_utc()).contains(&receipt),
        "new sample clock after corruption"
    );
    let mut flood = open("overflow-stall", "auto", &cancel).unwrap();
    assert!(matches!(
        flood.read_next(&cancel).unwrap(),
        ReadOutcome::Block(_)
    ));
    let start = Instant::now();
    let mut gaps = 0;
    loop {
        assert!(
            start.elapsed() < Duration::from_secs(8),
            "overflows extended idle deadline"
        );
        match flood.read_next(&cancel) {
            Ok(ReadOutcome::Gap {
                kind: GapKind::Overflow,
                ..
            }) => gaps += 1,
            Err(error) => {
                assert!(error.to_string().contains("idle"), "{error}");
                break;
            }
            _ => panic!("expected gap or idle deadline"),
        }
    }
    assert!(gaps > 1);
}

fn exercise_cancel(dir: &Path) {
    let cancel = Cancel::new();
    thread::scope(|scope| {
        let worker = scope.spawn(|| open("setup-stall", "auto", &cancel));
        wait_for_event(dir, "setup-stall", "setting-rate");
        cancel.cancel();
        fs::write(dir.join("resume-setup"), b"").unwrap();
        let Err(error) = worker.join().unwrap() else {
            panic!("setup survived cancellation");
        };
        assert!(error.is::<Cancelled>(), "{error}");
    });
    assert!(
        !recorded(dir, "setup-stall")
            .lines()
            .any(|line| line == "activate")
    );

    let cancel = Cancel::new();
    let mut source = open("stream-stall", "auto", &cancel).unwrap();
    assert!(matches!(
        source.read_next(&cancel).unwrap(),
        ReadOutcome::Block(_)
    ));
    thread::scope(|scope| {
        let worker = scope.spawn(|| source.read_next(&cancel));
        wait_for_event(dir, "stream-stall", "waiting");
        let start = Instant::now();
        cancel.cancel();
        match worker.join().unwrap() {
            Ok(ReadOutcome::End) => {}
            Err(error) if error.is::<Cancelled>() => {}
            _ => panic!("timed read survived cancellation"),
        }
        assert!(start.elapsed() < Duration::from_secs(1));
    });
}

#[test]
fn native_receiver_contract() {
    // Give the native loader its own plugin path before its first use in this process.
    if let Some(dir) = env::var_os("TDIGI_TEST_SOAPY_DIR").map(PathBuf::from) {
        for (serial, gain) in [
            ("cf32", "auto"),
            ("cs16", "{manual_db: 19.7}"),
            ("fallback", "auto"),
            ("gap", "auto"),
        ] {
            exercise_format(&dir, serial, gain);
        }
        exercise_v4l(&dir);
        exercise_retune(&dir);
        // Independent receivers can share the wall-clock wait for the idle deadline.
        thread::scope(|scope| {
            for serial in [
                "retune-trickle-1",
                "retune-trickle-2",
                "retune-late-gap",
                "retune-late",
            ] {
                let dir = &dir;
                scope.spawn(move || exercise_settling_timeout(dir, serial));
            }
            exercise_failures(&dir);
        });
        exercise_cancel(&dir);
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_some_and(|ext| ext == "log") {
                let log = fs::read_to_string(&path).unwrap();
                let count = |event: &str| log.lines().filter(|line| *line == event).count();
                assert_eq!(count("make"), count("unmake"), "leaked device {path:?}");
                assert_eq!(
                    count("activate"),
                    count("deactivate"),
                    "leaked activation {path:?}"
                );
                assert_eq!(
                    count("CF32") + count("CS16"),
                    count("close"),
                    "leaked stream {path:?}"
                );
            }
        }
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    support::fixture(dir.path());
    harness::run_isolated(dir.path(), "native_receiver_contract");
}

// A plugin the loader rejects (macOS library validation, a missing dependency)
// must show up in the report instead of vanishing from the device list.
#[test]
fn diagnostics_report_plugins_the_loader_rejects() {
    let Some(dir) = env::var_os("TDIGI_TEST_SOAPY_DIR").map(PathBuf::from) else {
        let dir = tempfile::Builder::new().suffix("so").tempdir().unwrap();
        harness::run_isolated(dir.path(), "diagnostics_report_plugins_the_loader_rejects");
        return;
    };
    fs::write(dir.join("brokenSupport.so"), b"not a shared library").unwrap();
    let report = soapy::diagnostics();
    assert!(report.runtime);
    let status = |suffix: &str| {
        report
            .modules
            .iter()
            .find(|m| m.path.ends_with(suffix))
            .unwrap_or_else(|| panic!("{suffix} missing from {:?}", report.modules))
    };
    assert!(status("brokenSupport.so").error.is_some());
    assert_eq!(status("fixtureSupport.so").error, None);
    assert!(
        report
            .devices
            .iter()
            .any(|d| d.contains("driver=tdigi_fixture")),
        "the good plugin still enumerates its devices: {:?}",
        report.devices
    );
    assert!(!report.healthy());
    assert!(report.render().contains("brokenSupport.so: FAILED"));
    let reason = soapy::explain_empty_scan().expect("a rejected plugin explains an empty scan");
    assert!(reason.contains("brokenSupport.so"), "{reason}");
    assert!(!reason.contains("fixtureSupport.so"), "{reason}");
}

#[test]
fn attached_rtl_device_can_be_probed() {
    let cancel = Cancel::new();
    let radios = soapy::enumerate_driver("rtlsdr", &cancel).unwrap();
    let Some(rtl) = radios.first() else {
        eprintln!("SKIP physical RTL-SDR probe: no rtlsdr device in the native Soapy enumeration");
        return;
    };
    soapy::probe(rtl, 0, &cancel).expect("probe the attached RTL receiver's first RX channel");
}
