mod support;

use std::{
    fs,
    io::{Read, Write},
    net::TcpListener,
    path::Path,
    process::Command,
    thread,
    time::Duration,
};

use support::{CENTER, OFFSET, RATE, START};
use tdigi_core::{
    Cancel, Session,
    config::{load_config, open_source, validate},
    decoder::Provenance,
    source::{Gain, ReceiverProfile, RtlConfig, RtlSource},
};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

#[derive(Debug)]
struct Record {
    slot: String,
    snr_db: i32,
    dt_s: f64,
    df_hz: u32,
    mode: String,
    message: String,
}

fn field<'a>(line: &mut &'a str) -> &'a str {
    *line = line.trim_start();
    let end = line
        .find(char::is_whitespace)
        .expect("missing decode field");
    let (value, rest) = line.split_at(end);
    *line = rest;
    value
}

fn parse_terminal(stdout: &[u8]) -> Vec<Record> {
    std::str::from_utf8(stdout)
        .expect("UTF-8 terminal output")
        .lines()
        .map(|mut line| Record {
            slot: field(&mut line).to_string(),
            snr_db: field(&mut line).parse().expect("signed integral SNR"),
            dt_s: field(&mut line).parse().expect("numeric DT"),
            df_hz: field(&mut line).parse().expect("integral DF"),
            mode: field(&mut line).to_string(),
            message: line.trim().to_string(),
        })
        .collect()
}

fn assert_golden(records: &[Record], sideband: &str) {
    let mut expected_count = 0;
    for row in include_str!("data/expected.tsv").lines().skip(1) {
        let columns: Vec<_> = row.split('\t').collect();
        assert_eq!(columns.len(), 5, "invalid oracle row");
        let [band, slot, mode, df, message] = <[_; 5]>::try_from(columns).unwrap();
        if band == sideband {
            expected_count += 1;
            let record = records
                .iter()
                .find(|r| r.message == message)
                .unwrap_or_else(|| panic!("missing {message:?} in {records:?}"));
            assert_eq!(record.slot, slot);
            assert_eq!(record.mode, mode);
            assert!(record.df_hz.abs_diff(df.parse::<u32>().unwrap()) <= 4);
            assert!(record.dt_s.is_finite() && record.dt_s.abs() <= 0.3);
            // SNR is parsed as a signed integer, not compared against a platform-specific value.
            println!(
                "{} {:+} {:+.1} {} {} {}",
                record.slot, record.snr_db, record.dt_s, record.df_hz, record.mode, record.message
            );
        } else {
            assert!(
                !records.iter().any(|r| r.message == message),
                "decoded wrong-sideband or wrong-dial message {message:?}"
            );
        }
    }
    assert_eq!(
        records.len(),
        expected_count,
        "unexpected records: {records:?}"
    );
}

fn replay(iq: &Path, jt9: &Path, offset: i64) -> Vec<Record> {
    let output = Command::new(env!("CARGO_BIN_EXE_tdigi"))
        .args(["m1", "replay", "--iq"])
        .arg(iq)
        .args([
            "--format",
            "cf32le",
            "--rate",
            &RATE.to_string(),
            "--center",
            &CENTER.to_string(),
            &format!("--offset={offset}"),
            "--start-utc",
            START,
            "--jt9",
        ])
        .arg(jt9)
        .output()
        .expect("run public CLI");
    assert!(
        output.status.success(),
        "replay failed ({offset} Hz): {}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    parse_terminal(&output.stdout)
}

fn replay_tcp(iq: &Path, jt9: &Path) -> Vec<Record> {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = listener.local_addr().unwrap().to_string();
    let data = support::quantize(iq);
    let server = thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        socket.set_nodelay(true).unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(30)))
            .unwrap();
        socket
            .set_write_timeout(Some(Duration::from_secs(30)))
            .unwrap();
        let header = [b'R', b'T', b'L', b'0', 0, 0, 0, 5, 0, 0, 0, 29];
        for fragment in header.chunks(3) {
            socket.write_all(fragment).unwrap();
            thread::sleep(Duration::from_millis(2));
        }

        for (command, value) in [
            (0x09_u8, 0_u32),
            (0x02, RATE),
            (0x01, CENTER as u32),
            (0x03, 0),
            (0x05, 0),
            (0x0e, 0),
        ] {
            let mut bytes = [0_u8; 5];
            socket.read_exact(&mut bytes).unwrap();
            assert_eq!(bytes[0], command);
            assert_eq!(u32::from_be_bytes(bytes[1..].try_into().unwrap()), value);
        }
        // First second is discarded after receiver setup. Odd-length writes exercise pair framing.
        let settling = vec![128_u8; (2 * RATE) as usize];
        for fragment in settling.chunks(4093).chain(data.chunks(4093)) {
            socket.write_all(fragment).unwrap();
        }
        socket.shutdown(std::net::Shutdown::Write).unwrap();
    });
    let cancel = Cancel::default();
    let start = OffsetDateTime::parse(START, &Rfc3339).unwrap();
    let source = RtlSource::connect(
        RtlConfig {
            endpoint,
            rate_hz: RATE,
            rf_center_hz: CENTER,
            profile: ReceiverProfile::Tuner,
            converter_offset_hz: 0,
            gain: Gain::Auto,
            invert: false,
            bias_tee: false,
            ppm: 0,
            origin_override: Some(start),
        },
        &cancel,
    )
    .unwrap();
    let session = Session::new(Box::new(source), "ft8".into(), OFFSET, jt9).unwrap();
    let mut records = Vec::new();
    let error = session
        .run_with_diagnostics(
            &cancel,
            |record| {
                assert_eq!(record.dial_hz, CENTER + OFFSET);
                assert_eq!(record.slice, "ft8");
                assert_eq!(record.provenance, Provenance::Live);
                records.push(Record {
                    slot: record.slot_utc.format(&Rfc3339).unwrap(),
                    snr_db: record.snr_db,
                    dt_s: record.dt_s,
                    df_hz: record.df_hz,
                    mode: record.mode.to_string(),
                    message: record.message,
                });
            },
            |diagnostic| panic!("unexpected live diagnostic: {diagnostic:?}"),
        )
        .unwrap_err();
    assert!(error.to_string().contains("disconnected"));
    server.join().unwrap();
    records
}

#[test]
fn replay_expected_messages() {
    let temp = tempfile::Builder::new()
        .prefix("tdigi fixture ")
        .tempdir()
        .unwrap();
    let fixture_dir = temp.path().join("demo-iq");
    fs::create_dir(&fixture_dir).unwrap();
    let iq = support::fixture(&fixture_dir);
    let jt9 = support::executable("TDIGI_JT9", "jt9");
    support::export_fixture(&iq);

    println!("USB replay:");
    assert_golden(&replay(&iq, &jt9, OFFSET), "usb");

    println!("YAML replay from a different working directory:");
    let config_dir = temp.path().join("examples");
    fs::create_dir(&config_dir).unwrap();
    let config = config_dir.join("m1-file.yaml");
    fs::write(&config, include_str!("../../../examples/m1-file.yaml")).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_tdigi"))
        .current_dir(temp.path())
        .args(["m1", "replay", "--config"])
        .arg(&config)
        .arg("--jt9")
        .arg(&jt9)
        .output()
        .expect("run YAML replay through public CLI");
    assert!(
        output.status.success(),
        "YAML replay failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_golden(&parse_terminal(&output.stdout), "usb");

    println!("Wrong dial replay:");
    assert_golden(&replay(&iq, &jt9, 40_000), "none");

    let mirrored = temp.path().join("mirrored.cf32");
    support::conjugate(&iq, &mirrored);
    println!("Mirrored sideband replay:");
    assert_golden(&replay(&mirrored, &jt9, -OFFSET), "lsb");

    println!("Loopback rtl_tcp:");
    assert_golden(&replay_tcp(&iq, &jt9), "usb");
}

fn assert_combined(records: &[Record]) {
    let mut expected_count = 0;
    for row in include_str!("data/combined-expected.tsv").lines().skip(1) {
        let columns: Vec<_> = row.split('\t').collect();
        let [_slice, _dial_hz, slot, mode, df, message] = <[_; 6]>::try_from(columns).unwrap();
        expected_count += 1;
        let record = records
            .iter()
            .find(|r| r.message == message)
            .unwrap_or_else(|| panic!("missing {message:?} in {records:?}"));
        assert_eq!(record.slot, slot);
        assert_eq!(record.mode, mode);
        assert!(record.df_hz.abs_diff(df.parse::<u32>().unwrap()) <= 4);
        assert!(record.dt_s.is_finite() && record.dt_s.abs() <= 0.6);
        println!(
            "{} {:+} {:+.1} {} {} {}",
            record.slot, record.snr_db, record.dt_s, record.df_hz, record.mode, record.message
        );
    }
    assert_eq!(
        records.len(),
        expected_count,
        "unexpected records: {records:?}"
    );
}

fn assert_combined_slice_status(config: &Path, jt9: &Path, default: &[u8]) {
    let default = String::from_utf8_lossy(default);
    assert!(!default.contains("slice status:"));
    let output = Command::new(env!("CARGO_BIN_EXE_tdigi"))
        .args(["m1", "replay", "--slice-status", "--config"])
        .arg(config)
        .arg("--jt9")
        .arg(jt9)
        .output()
        .unwrap();
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(output.status.success(), "{stderr}");
    assert_combined(&parse_terminal(&output.stdout));
    let (states, other): (Vec<_>, Vec<_>) = stderr
        .lines()
        .partition(|line| line.starts_with("slice status:"));
    let (totals, other) = other.split_last().unwrap();
    assert_eq!(
        *totals,
        "capture: samples=3600000 lost_samples=0 overflows=0 unknown_gaps=0"
    );
    assert_eq!(other, default.lines().collect::<Vec<_>>());
    assert_eq!(states.len(), 4);
    for (name, dial) in [("ft8", 14_074_000), ("ft4", 14_080_000)] {
        let mode = name.to_ascii_uppercase();
        let prefix = format!(r#"slice status: "{name}" {mode} dial={dial} Hz epoch=0 "#);
        let phases: Vec<_> = states
            .iter()
            .filter_map(|s| s.strip_prefix(&prefix))
            .collect();
        assert_eq!(phases, ["(Capturing)", "(Capture ended)"]);
    }
}

#[cfg(unix)]
#[test]
fn slice_status_keeps_the_final_decoder_error_on_one_line() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let helper = dir.path().join("jt9");
    fs::write(
        &helper,
        "#!/bin/sh\nprintf '%s\\n' \"$FAIL_REASON\" >&2\nexit 23\n",
    )
    .unwrap();
    fs::set_permissions(&helper, fs::Permissions::from_mode(0o700)).unwrap();
    fs::File::create(dir.path().join("input.cf32"))
        .unwrap()
        .set_len(15 * 12_000 * 8)
        .unwrap();
    let config = dir.path().join("test.yaml");
    fs::write(
        &config,
        r#"swl: true
source:
  type: file
  path: input.cf32
  format: cf32le
  rate: 12000
  freq_hz: 14074000
  start_utc: "2026-12-04T12:00:00Z"
slices:
  - {name: "A\n\x1b[31m", mode: FT8, offset_hz: 0, decoder: jt9}
"#,
    )
    .unwrap();
    for reason in ["device\noffline", "token=private"] {
        let output = Command::new(env!("CARGO_BIN_EXE_tdigi"))
            .args(["m1", "replay", "--slice-status", "--config"])
            .arg(&config)
            .arg("--jt9")
            .arg(&helper)
            .env("FAIL_REASON", reason)
            .output()
            .unwrap();
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert_eq!(output.status.code(), Some(1), "{stderr}");
        assert!(output.stdout.is_empty());
        assert!(stderr.contains("1 decoder failures"), "{stderr}");
        assert!(
            !stderr.contains('\x1b') && !stderr.contains("private"),
            "{stderr}"
        );
        let failure = stderr.split_once("\ntdigi: ").unwrap().1;
        assert_eq!(failure.lines().count(), 1, "{stderr}");
        if reason.contains("offline") {
            assert!(failure.contains(r"A\n\u{1b}[31m"), "{failure}");
            assert!(failure.contains(r"device\noffline"), "{failure}");
        } else {
            assert_eq!(failure.trim_end(), "[redacted]");
        }
    }
}

#[test]
fn slice_status_escapes_names_and_only_reports_observed_states() {
    let temp = tempfile::tempdir().unwrap();
    let config = temp.path().join("test.yaml");
    fs::write(temp.path().join("empty.cf32"), []).unwrap();
    fs::write(
        &config,
        format!(
            r#"swl: true
source:
  type: file
  path: empty.cf32
  format: cf32le
  rate: 12000
  freq_hz: 7010000
  start_utc: "2026-12-04T12:00:00Z"
slices:
  - {{name: disabled, mode: FT8, offset_hz: 0, decoder: jt9}}
  - {{name: "A\"\\\n\x1b[31m{}", mode: CW, offset_hz: -500, decoder: cw}}
"#,
            "測".repeat(1024)
        ),
    )
    .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_tdigi"))
        .args([
            "m1",
            "replay",
            "--slice-status",
            "--disable-mode",
            "ft8",
            "--config",
        ])
        .arg(config)
        .output()
        .unwrap();
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(output.status.success(), "{stderr}");
    assert!(output.stdout.is_empty());
    assert!(!stderr.contains("disabled") && !stderr.contains('\x1b'));
    let lines: Vec<_> = stderr.lines().collect();
    assert_eq!(lines.len(), 4, "{stderr}");
    assert!(lines[1].starts_with(r#"slice status: "A\"\\\n\u{1b}[31m測"#));
    assert!(lines[1].ends_with(r#"…" CW dial=7009500 Hz epoch=0 (Capture ended)"#));
    assert!(lines[1].len() < 512);
    assert_eq!(
        lines[2],
        "SWL: decoded 0 slots, dropped 0, clipped 0 samples"
    );
    assert_eq!(
        lines[3],
        "capture: samples=0 lost_samples=0 overflows=0 unknown_gaps=0"
    );
}

#[test]
fn slice_status_live_reports_capture_end_on_disconnect() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = listener.local_addr().unwrap().to_string();
    let server = thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        let timeout = Some(Duration::from_secs(10));
        socket.set_read_timeout(timeout).unwrap();
        socket.set_write_timeout(timeout).unwrap();
        socket.write_all(b"RTL0\0\0\0\0\0\0\0\0").unwrap();
        socket.read_exact(&mut [0; 6 * 5]).unwrap();
        // One second of settling IQ, then a single retained sample before EOF.
        socket
            .write_all(&vec![128; 2 * (RATE as usize + 1)])
            .unwrap();
    });
    let output = Command::new(env!("CARGO_BIN_EXE_tdigi"))
        .args(["m1", "live", "--slice-status", "--source", "rtl_tcp"])
        .args(["--endpoint", &endpoint, "--profile", "tuner"])
        .args(["--rate", &RATE.to_string(), "--center", &CENTER.to_string()])
        .args(["--offset", &OFFSET.to_string(), "--jt9"])
        .arg(support::executable("TDIGI_JT9", "jt9"))
        .output()
        .unwrap();
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(!output.status.success() && output.stdout.is_empty());
    assert!(stderr.contains("live IQ source disconnected"), "{stderr}");
    assert!(
        stderr.contains("capture: samples=1 lost_samples=0 overflows=0 unknown_gaps=0"),
        "{stderr}"
    );
    server.join().unwrap();
    // Live delivery can replace a pending Capturing event with Capture ended.
    assert_eq!(
        stderr
            .matches(r#"slice status: "ft8" FT8 dial=14074000 Hz epoch=0 (Capture ended)"#)
            .count(),
        1,
        "{stderr}"
    );
}

#[test]
fn listening_preserves_combined_replay_and_isolates_a_stalled_monitor() {
    use std::sync::{
        Arc,
        atomic::{AtomicU64, Ordering::Relaxed},
    };
    use tdigi_core::{
        listen::{AudioSink, ListenMode, NullSink, VfoPlan},
        session::{Monitor, MonitorControl, ReceiveRecord, SessionEvent, VfoState},
        source::{FileFormat, FileSource, SourceInfo},
        spectrum::ScopeView,
    };
    let temp = tempfile::tempdir().unwrap();
    let iq = support::combined_fixture(temp.path());
    let jt9 = support::executable("TDIGI_JT9", "jt9");
    let info = SourceInfo {
        rate_hz: RATE,
        rf_center_hz: CENTER,
        start_utc: OffsetDateTime::parse(START, &Rfc3339).unwrap(),
    };
    let configs = [
        tdigi_core::config::Slice {
            name: "ft8".into(),
            offset_hz: OFFSET,
            mode: tdigi_core::decoder::Mode::Ft8,
            decoder: "jt9".into(),
        },
        tdigi_core::config::Slice {
            name: "ft4".into(),
            offset_hz: support::FT4_OFFSET,
            mode: tdigi_core::decoder::Mode::Ft4,
            decoder: "jt9".into(),
        },
    ];
    struct CountSink {
        inner: NullSink,
        frames: Arc<AtomicU64>,
        stalled: bool,
    }
    impl AudioSink for CountSink {
        fn rate_hz(&self) -> u32 {
            self.inner.rate_hz()
        }
        fn invalidate(&mut self, epoch: u64) {
            self.inner.invalidate(epoch);
        }
        fn finish(&mut self) -> tdigi_core::Result<()> {
            self.inner.finish()
        }
        fn write_mono(
            &mut self,
            epoch: u64,
            frames: &[f32],
        ) -> tdigi_core::Result<tdigi_core::listen::WriteReport> {
            if self.stalled {
                thread::sleep(Duration::from_millis(180));
            }
            let report = self.inner.write_mono(epoch, frames)?;
            self.frames.fetch_add(report.written as u64, Relaxed);
            Ok(report)
        }
    }
    for stalled in [false, true] {
        let source = Box::new(FileSource::open(&iq, FileFormat::Cf32le, info).unwrap());
        let mut state = VfoState::initial(&*source, 11, CENTER + OFFSET);
        state.enabled = true;
        state.plan = VfoPlan::new(CENTER + OFFSET, ListenMode::Usb);
        let frames = Arc::new(AtomicU64::new(0));
        let frames_out = Arc::clone(&frames);
        let mut records = Vec::new();
        let mut losses = 0;
        let begin = std::time::Instant::now();
        let stats = Session::new_multi(source, &configs, &jt9)
            .unwrap()
            .run_monitored(
                &Cancel::new(),
                |event| match event {
                    SessionEvent::DecodeInEpoch {
                        context,
                        record: ReceiveRecord::Digital(record),
                    } => {
                        assert_eq!(context.session_id, 11);
                        assert_eq!(context.rf_epoch, 0);
                        assert_eq!(context.slice_id, record.slice);
                        let oracle = include_str!("data/combined-expected.tsv")
                            .lines()
                            .skip(1)
                            .find(|line| line.rsplit('\t').next() == Some(record.message.as_str()))
                            .unwrap();
                        let mut parts = oracle.split('\t');
                        assert_eq!(record.slice, parts.next().unwrap());
                        assert_eq!(
                            record.dial_hz,
                            parts.next().unwrap().parse::<i64>().unwrap()
                        );
                        records.push(Record {
                            slot: record.slot_utc.format(&Rfc3339).unwrap(),
                            snr_db: record.snr_db,
                            dt_s: record.dt_s,
                            df_hz: record.df_hz,
                            mode: record.mode.to_string(),
                            message: record.message,
                        });
                    }
                    SessionEvent::VfoState(vfo) => {
                        losses = losses.max(vfo.monitor_drops);
                    }
                    _ => {}
                },
                Monitor {
                    control: MonitorControl::default(),
                    state,
                    view: ScopeView::full(CENTER, RATE),
                    offline_drain: !stalled,
                    sink: Box::new(move || {
                        Ok(Box::new(CountSink {
                            inner: NullSink::new(48_000),
                            frames: Arc::clone(&frames_out),
                            stalled,
                        }))
                    }),
                    observer: Box::new(move |_, _, _, _, _| {
                        if stalled {
                            thread::sleep(Duration::from_millis(180));
                        }
                    }),
                },
            )
            .unwrap();
        assert_combined(&records);
        assert_eq!(stats.slots_decoded, 3);
        assert_eq!(stats.slots_dropped, 0);
        assert_eq!(stats.captured_samples, support::FRAMES);
        assert_eq!(stats.unknown_gaps, 0);
        if !stalled {
            assert_eq!(frames.load(Relaxed), 15 * 48_000);
        } else {
            assert!(losses > 0, "no monitor loss forced");
        }
        println!(
            "combined replay listen (stalled={stalled}): {:?}, {} audio frames, {losses} recorded monitor drops",
            begin.elapsed(),
            frames.load(Relaxed)
        );
    }
}

#[test]
fn combined_replay_exact_messages() {
    let temp = tempfile::tempdir().unwrap();
    let fixture_dir = temp.path().join("demo-iq");
    fs::create_dir(&fixture_dir).unwrap();
    let iq = support::combined_fixture(&fixture_dir);
    support::export_combined_fixture(&iq);
    let jt9 = support::executable("TDIGI_JT9", "jt9");
    let config_dir = temp.path().join("examples");
    fs::create_dir(&config_dir).unwrap();
    let config_path = config_dir.join("m3-ft8-ft4-file.yaml");
    fs::write(
        &config_path,
        include_str!("../../../examples/m3-ft8-ft4-file.yaml"),
    )
    .unwrap();
    let cancel = Cancel::new();
    let config = load_config(&config_path).unwrap();
    validate(&config, false).unwrap();
    let source = open_source(config.source, &cancel).unwrap();
    let mut records = Vec::new();
    let stats = Session::new_multi(source, &config.slices, &jt9)
        .unwrap()
        .run(&cancel, |record| {
            let oracle = include_str!("data/combined-expected.tsv")
                .lines()
                .skip(1)
                .find(|row| row.rsplit('\t').next() == Some(record.message.as_str()))
                .unwrap_or_else(|| panic!("unexpected decode: {record:?}"));
            let mut columns = oracle.split('\t');
            assert_eq!(record.slice, columns.next().unwrap());
            assert_eq!(
                record.dial_hz,
                columns.next().unwrap().parse::<i64>().unwrap()
            );
            assert_eq!(record.provenance, Provenance::Replay);
            records.push(Record {
                slot: record.slot_utc.format(&Rfc3339).unwrap(),
                snr_db: record.snr_db,
                dt_s: record.dt_s,
                df_hz: record.df_hz,
                mode: record.mode.to_string(),
                message: record.message,
            });
        })
        .unwrap();
    assert_combined(&records);
    assert_eq!(stats.captured_samples, support::FRAMES);
    assert_eq!(stats.slots_decoded, 3);
    assert_eq!(stats.slots_dropped, 0);

    let output = Command::new(env!("CARGO_BIN_EXE_tdigi"))
        .args(["m1", "replay", "--config"])
        .arg(&config_path)
        .arg("--jt9")
        .arg(&jt9)
        .output()
        .expect("run mixed-mode YAML replay");
    assert!(
        output.status.success(),
        "combined YAML replay failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_combined_slice_status(&config_path, &jt9, &output.stderr);
    assert_combined(&parse_terminal(&output.stdout));
}

#[test]
fn live_cli_receiver_log_and_wire_settings() {
    for (flags, expected, log) in [
        (
            vec!["--profile", "tuner"],
            vec![
                (9_u8, 0_u32),
                (2, RATE),
                (1, CENTER as u32),
                (3, 0),
                (5, 0),
                (14, 0),
            ],
            "gain=auto receiver_profile=tuner rate=240000 Hz rf_center=14050000 Hz tune=14050000 Hz offset=+24000 Hz ppm=0 bias_tee=false converter_offset=0 Hz invert=false",
        ),
        (
            vec![
                "--profile",
                "converter",
                "--converter-offset-mhz",
                "125",
                "--invert",
                "--bias-tee",
                "--ppm",
                "-13",
                "--gain",
                "197",
            ],
            vec![
                (9, 0),
                (2, RATE),
                (1, 139_050_000),
                (3, 1),
                (4, 197),
                (5, 0xfffffff3),
                (14, 1),
            ],
            "gain=19.7 dB receiver_profile=converter rate=240000 Hz rf_center=14050000 Hz tune=139050000 Hz offset=+24000 Hz ppm=-13 bias_tee=true converter_offset=125000000 Hz invert=true",
        ),
    ] {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let endpoint = listener.local_addr().unwrap().to_string();
        let server = thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            socket.write_all(b"RTL0\0\0\0\0\0\0\0\0").unwrap();
            for (id, value) in expected {
                let mut bytes = [0; 5];
                socket.read_exact(&mut bytes).unwrap();
                let [a, b, c, d] = value.to_be_bytes();
                assert_eq!(bytes, [id, a, b, c, d]);
            }
            socket.shutdown(std::net::Shutdown::Write).unwrap();
            assert_eq!(socket.read(&mut [0; 1]).unwrap(), 0);
        });
        let output = Command::new(env!("CARGO_BIN_EXE_tdigi"))
            .args([
                "m1",
                "live",
                "--source",
                "rtl_tcp",
                "--endpoint",
                &endpoint,
                "--rate",
                &RATE.to_string(),
                "--center",
                &CENTER.to_string(),
                "--offset",
                &OFFSET.to_string(),
            ])
            .args(flags)
            .output()
            .unwrap();
        assert!(!output.status.success(), "fixture disconnect must fail");
        assert!(output.stdout.is_empty());
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert_eq!(
            stderr
                .lines()
                .filter(|line| line.starts_with("rtl_tcp:"))
                .collect::<Vec<_>>(),
            vec![format!("rtl_tcp: {log}")]
        );
        assert!(stderr.contains("synchronized to UTC within ~1 s (enable NTP)"));
        assert!(stderr.contains("closed during startup IQ"));
        server.join().unwrap();
    }
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "manual process-tree CPU measurement; shared runners are not a realtime gate"]
fn listen_cpu_budget() {
    use tdigi_core::{
        listen::{ListenMode, NullSink, VfoPlan},
        session::{Monitor, MonitorControl, ReceiveRecord, SessionEvent, VfoState},
        source::{FileFormat, FileSource, SourceInfo},
        spectrum::ScopeView,
    };
    fn cpu_ticks() -> u64 {
        let stat = fs::read_to_string("/proc/self/stat").unwrap();
        stat.rsplit_once(')')
            .unwrap()
            .1
            .split_whitespace()
            .skip(11)
            .take(4)
            .map(|ticks| ticks.parse::<u64>().unwrap())
            .sum()
    }
    let hz: f64 = String::from_utf8(
        Command::new("getconf")
            .arg("CLK_TCK")
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap()
    .trim()
    .parse()
    .unwrap();
    let temp = tempfile::tempdir().unwrap();
    let file = support::combined_fixture(temp.path());
    let jt9 = support::executable("TDIGI_JT9", "jt9");
    let rate_hz = std::env::var("TDIGI_BUDGET_RATE")
        .ok()
        .map(|s| s.parse::<u32>().unwrap())
        .unwrap_or(RATE);
    let path = if rate_hz == RATE {
        file
    } else {
        use std::io::BufWriter;
        let raw = fs::read(file).unwrap();
        let data: Vec<_> = raw
            .as_chunks::<8>()
            .0
            .iter()
            .map(|b| {
                num_complex::Complex32::new(
                    f32::from_le_bytes(b[..4].try_into().unwrap()),
                    f32::from_le_bytes(b[4..].try_into().unwrap()),
                )
            })
            .collect();
        let path = temp.path().join("upsampled.cf32");
        let mut output = BufWriter::new(fs::File::create(&path).unwrap());
        for n in 0..15 * u64::from(rate_hz) {
            let position = n * u64::from(RATE);
            let i = (position / u64::from(rate_hz)) as usize;
            let frac = (position % u64::from(rate_hz)) as f32 / rate_hz as f32;
            let z = data[i] * (1.0 - frac) + data[(i + 1).min(data.len() - 1)] * frac;
            output.write_all(&z.re.to_le_bytes()).unwrap();
            output.write_all(&z.im.to_le_bytes()).unwrap();
        }
        path
    };
    for count in [2, 4] {
        let mut configs = Vec::new();
        for i in 0..count / 2 {
            for (name, offset_hz, mode) in [
                ("ft8", OFFSET, tdigi_core::decoder::Mode::Ft8),
                ("ft4", support::FT4_OFFSET, tdigi_core::decoder::Mode::Ft4),
            ] {
                configs.push(tdigi_core::config::Slice {
                    name: format!("{name}-{i}"),
                    offset_hz,
                    mode,
                    decoder: "jt9".into(),
                });
            }
        }
        for enabled in [false, true] {
            let source = Box::new(
                FileSource::open(
                    &path,
                    FileFormat::Cf32le,
                    SourceInfo {
                        rate_hz,
                        rf_center_hz: CENTER,
                        start_utc: OffsetDateTime::parse(START, &Rfc3339).unwrap(),
                    },
                )
                .unwrap(),
            );
            let mut state = VfoState::initial(&*source, 1, CENTER);
            state.enabled = enabled;
            state.plan = VfoPlan::new(CENTER, ListenMode::Wfm);
            let start_cpu = cpu_ticks();
            let start_wall = std::time::Instant::now();
            let mut records = 0;
            let stats = Session::new_multi(source, &configs, &jt9)
                .unwrap()
                .run_monitored(
                    &Cancel::new(),
                    |event| {
                        if let SessionEvent::DecodeInEpoch {
                            record: ReceiveRecord::Digital(record),
                            ..
                        } = event
                        {
                            assert!(
                                include_str!("data/combined-expected.tsv")
                                    .lines()
                                    .any(|line| line.rsplit('\t').next()
                                        == Some(record.message.as_str()))
                            );
                            records += 1;
                        }
                    },
                    Monitor {
                        control: MonitorControl::default(),
                        state,
                        view: ScopeView::full(CENTER, rate_hz),
                        offline_drain: true,
                        sink: Box::new(|| Ok(Box::new(NullSink::new(48_000)))),
                        observer: Box::new(|_, _, _, _, _| {}),
                    },
                )
                .unwrap();
            let cpu_s = (cpu_ticks() - start_cpu) as f64 / hz;
            assert_eq!(stats.slots_decoded, 3 * (count / 2) as u64);
            assert_eq!(stats.slots_dropped, 0);
            assert_eq!(records, 4 * count / 2);
            println!(
                "CPU budget rate={rate_hz} slices={count} WFM={enabled}: cpu={cpu_s:.2}s ({:.1}% one core), wall={:.2}s, rows={records}",
                100.0 * cpu_s / 15.0,
                start_wall.elapsed().as_secs_f64()
            );
        }
    }
}

#[test]
#[ignore = "explicit wide IQ fixture for desktop spectrum smoke"]
fn generate_wide_spectrum_fixture() {
    let root = tempfile::tempdir().unwrap();
    let output = std::path::PathBuf::from(std::env::var_os("TDIGI_WIDE_FIXTURE_DIR").unwrap());
    fs::create_dir_all(&output).unwrap();
    support::wide_spectrum_fixture(root.path(), &output.join("wide.cf32"));
}

#[cfg(unix)]
#[test]
fn js8_checksum_rejection_is_diagnostic_only() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let script = |name: &str, body: &str| {
        let path = dir.path().join(name);
        fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
        path
    };
    let decoder = script(
        "js8",
        r#"
if test "$1" = "-h"; then
    echo 'Reads data from *.wav files. --js8 --sub-mode --syncStats'
    exit
fi
for wav do :; done
case "$wav" in
    *_120000.wav) echo '120000  12  0.0 1500 A  tYuMzodwMXfN         1   ' ;;
    *_120015.wav) echo '120015  12  0.0 1500 A  uYuMzodwMXfN         2   ' ;;
    *) exit 1 ;;
esac
echo '<DecodeFinished>   1'
"#,
    );
    let text = script(
        "tdigi-js8-text",
        r#"
case "$1" in
    --version) echo 'tdigi-js8-text 2.2.0 protocol 2' ;;
    --verify) exit 0 ;;
    1) echo '{"kind":3,"message":"K1ABC: K2ABC MSG ","compound":"","from":"K1ABC","to":"K2ABC","command":" MSG","extra":"","checksum":16,"cq":false}' ;;
    2) echo '{"kind":4,"message":"BAD PAYLOAD CRC","compound":"","from":"","to":"","command":"","extra":"","checksum":0,"cq":false}' ;;
    *) exit 1 ;;
esac
"#,
    );
    fs::File::create(dir.path().join("input.cf32"))
        .unwrap()
        .set_len(30 * 24_000 * 8)
        .unwrap();
    let config = dir.path().join("test.yaml");
    fs::write(
        &config,
        r#"swl: true
source:
  type: file
  path: input.cf32
  format: cf32le
  rate: 24000
  freq_hz: 14071000
  start_utc: "2026-12-04T12:00:00Z"
slices:
  - {name: js8, mode: JS8Call, offset_hz: 7000, decoder: js8call}
"#,
    )
    .unwrap();
    for flags in [&[][..], &["--slice-status"]] {
        let output = Command::new(env!("CARGO_BIN_EXE_tdigi"))
            .args(["m1", "replay", "--config"])
            .arg(&config)
            .args(flags)
            .env("TDIGI_JS8", &decoder)
            .env("TDIGI_JS8_TEXT", &text)
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{stderr}");
        assert!(output.stdout.is_empty());
        if !flags.is_empty() {
            assert!(
                stderr.contains(r#""js8" JS8Call (Normal) dial=14078000 Hz"#),
                "{stderr}"
            );
        }
        assert_eq!(
            stderr
                .matches("warning: slice js8: rejected JS8 checksum")
                .count(),
            1,
            "{stderr}"
        );
    }
}
