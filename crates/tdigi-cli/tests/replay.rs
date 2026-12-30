mod support;
#[cfg(all(test, unix))]
#[path = "../../test-support/script.rs"]
mod test_script;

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
    config::{Config, Slice, Source, load_config, load_config_for_session, open_source, validate},
    decoder::{Mode, Provenance},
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
fn replay_offset_changes_only_the_first_enabled_slice_for_one_run() {
    let dir = tempfile::tempdir().unwrap();
    let profiles = dir.path().join("profiles");
    fs::create_dir(&profiles).unwrap();
    fs::write(profiles.join("capture.cf32"), []).unwrap();
    let config = profiles.join("receiver.yaml");
    let source = r#"swl: true
source:
  type: file
  path: capture.cf32
  format: cf32le
  rate: 24000
  freq_hz: 14050000
  start_utc: '2026-12-04T12:00:00Z'"#;
    let slices = r#"
    - {name: first, mode: FT8, offset_hz: 1000, decoder: jt9}
    - {name: second, mode: CW, offset_hz: 2000, decoder: cw}
    - {name: third, mode: RTTY, offset_hz: 3000, decoder: rtty}"#;
    let legacy = format!("{source}\nslices:{slices}");
    let versioned = format!(
        "version: 1\n{source}\ndecode: {{hidden_modes: [FT8]}}\nreceive_plan:\n  kind: explicit\n  slices:{slices}"
    );
    for (yaml, flags) in [
        (legacy, &["--disable-mode", "ft8"][..]),
        (versioned, &[][..]),
    ] {
        fs::write(&config, &yaml).unwrap();
        for (args, expected) in [
            (&["--offset", "-2500"][..], "-2500"),
            (&["--offset=-12000"][..], "-12000"),
            (&["--offset", "8500"][..], "+8500"),
            (&[][..], "+2000"),
        ] {
            let output = Command::new(env!("CARGO_BIN_EXE_tdigi"))
                .current_dir(dir.path())
                .args(["m1", "replay", "--config"])
                .arg(&config)
                .args(flags)
                .args(args)
                .output()
                .unwrap();
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(output.status.success(), "{stderr}");
            assert!(output.stdout.is_empty());
            assert!(
                stderr.contains("rate=24000 Hz rf_center=14050000 Hz"),
                "{stderr}"
            );
            assert!(!stderr.contains("slice: first"), "{stderr}");
            assert!(
                stderr.contains(&format!("slice: second CW offset={expected} Hz")),
                "{stderr}"
            );
            assert!(
                stderr.contains("slice: third RTTY offset=+3000 Hz"),
                "{stderr}"
            );
            assert_eq!(fs::read_to_string(&config).unwrap(), yaml);
        }
    }
}

#[test]
fn replay_offset_rejects_invalid_inputs_before_opening_iq_or_decoder() {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("receiver.yaml");
    let reject = |command: &str, flags: &[&str], expected: &str| {
        let output = Command::new(env!("CARGO_BIN_EXE_tdigi"))
            .args(["m1", command, "--config"])
            .arg(&config)
            .args(["--jt9", "missing-decoder"])
            .args(flags)
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success(), "{flags:?}");
        assert!(output.stdout.is_empty());
        assert!(stderr.contains(expected), "{flags:?}: {stderr}");
        assert!(!stderr.contains("receiver_profile="), "{stderr}");
    };
    let yaml = include_str!("../../../examples/m1-file.yaml");
    fs::write(&config, yaml).unwrap();
    for offset in ["-120001", "116501"] {
        reject("replay", &["--offset", offset], "Nyquist");
    }
    reject("replay", &["--offset", "0.5"], "invalid value");
    reject(
        "replay",
        &["--offset", "0", "--disable-mode", "ft8"],
        "No enabled decoder slices",
    );
    for (flag, value) in [
        ("--iq", "other.cf32"),
        ("--format", "s16le"),
        ("--rate", "240000"),
        ("--center", "14050000"),
        ("--start-utc", START),
    ] {
        reject(
            "replay",
            &["--offset", "0", flag, value],
            "--config cannot be combined",
        );
    }
    reject("live", &["--offset", "0"], "--config cannot be combined");
    fs::write(&config, yaml.replace("14050000", "1000")).unwrap();
    reject(
        "replay",
        &["--offset", "-1000"],
        "invalid RF center or dial frequency",
    );
    fs::write(
        &config,
        yaml.replace("offset_hz: 24000", "offset_hz: 116501"),
    )
    .unwrap();
    reject("replay", &["--offset", "0"], "Nyquist");
    fs::write(&config, format!("version: 2\n{yaml}")).unwrap();
    reject("replay", &["--offset", "0"], "unsupported settings version");
    fs::write(&config, include_str!("../../../examples/m1-rtl-tcp.yaml")).unwrap();
    reject("replay", &["--offset", "0"], "source type does not match");
    fs::write(
        &config,
        r#"swl: true
source:
  type: driver
  driver: loopback
  rate: 48000
  freq_hz: 14074000
  settings: {samples: 3, i: 0.25, q: -0.5, start_utc: "2026-12-04T12:00:00Z"}
slices: [{name: ft8, mode: FT8, offset_hz: 0, decoder: jt9}]
"#,
    )
    .unwrap();
    reject("replay", &["--offset", "0"], "requires an IQ file source");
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

#[test]
fn text_lines_replay_flushes_the_last_cw_word() {
    let dir = tempfile::tempdir().unwrap();
    // C and Q at 20 WPM with a seven-dit word space. Each # is one keyed dit.
    let pattern = b"###.#.###.#.......###.###.#.###";
    let mut iq = vec![0; 6_000 * 4];
    for n in 0..42_000 {
        let on = pattern.get(n / 720) == Some(&b'#');
        let phase = std::f64::consts::TAU * 700.0 * n as f64 / 12_000.0;
        for value in [phase.cos(), phase.sin()] {
            let sample = if on { (value * 15_000.0) as i16 } else { 0 };
            iq.extend_from_slice(&sample.to_le_bytes());
        }
    }
    fs::write(dir.path().join("cw.iq"), iq).unwrap();
    fs::write(
        dir.path().join("cw.yaml"),
        r#"swl: true
source: {type: file, path: cw.iq, format: s16le, rate: 12000, freq_hz: 14074000, start_utc: "2026-12-04T12:00:00Z"}
slices: [{name: key, mode: CW, decoder: cw, offset_hz: 0}]
"#,
    )
    .unwrap();
    let mut replay = Command::new(env!("CARGO_BIN_EXE_tdigi"));
    replay
        .current_dir(dir.path())
        .args(["m1", "replay", "--config", "cw.yaml"]);
    let raw = replay.output().unwrap();
    assert!(raw.status.success(), "{raw:?}");
    let raw = String::from_utf8(raw.stdout).unwrap();
    assert_eq!(raw.lines().count(), 3, "{raw}");
    let grouped = replay.arg("--text-lines").output().unwrap();
    assert!(grouped.status.success(), "{grouped:?}");
    let text = String::from_utf8(grouped.stdout).unwrap();
    assert_eq!(text.lines().count(), 1, "{text}");
    assert!(text.contains(" CW key 14074000 700 Hz "), "{text}");
    assert!(text.trim_end().ends_with(" C Q"), "{text}");

    let (reader, writer) = std::io::pipe().unwrap();
    drop(reader);
    let closed = replay.stdout(writer).output().unwrap();
    assert!(closed.status.success(), "{closed:?}");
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

fn assert_cq_replay(config: &Path, jt9: &Path) {
    let listener = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_tdigi"))
        .args(["m1", "replay", "--cq-only", "--config"])
        .arg(config)
        .arg("--wsjtx-udp")
        .arg(listener.local_addr().unwrap().to_string())
        .args(["--wsjtx-id", "Receiver"])
        .arg("--jt9")
        .arg(jt9)
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    assert!(
        stderr.contains("SWL: decoded 3 slots, dropped 0"),
        "{stderr}"
    );
    assert_replay_datagrams(listener);
    let mut calls: Vec<_> = parse_terminal(&output.stdout)
        .into_iter()
        .map(|r| (r.mode, r.message))
        .collect();
    calls.sort();
    assert_eq!(
        calls,
        [
            ("FT4".to_string(), "CQ K2ABC FN31".to_string()),
            ("FT8".to_string(), "CQ K1ABC FN42".to_string()),
        ]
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

    let off_dial = config_dir.join("off-dial.yaml");
    let profile = fs::read_to_string(&config_path).unwrap();
    let mistuned = profile.replace("offset_hz: 24000", "offset_hz: 40000");
    assert_ne!(profile, mistuned);
    fs::write(&off_dial, &mistuned).unwrap();
    let corrected = Command::new(env!("CARGO_BIN_EXE_tdigi"))
        .args(["m1", "replay", "--offset", "24000", "--config"])
        .arg(&off_dial)
        .arg("--jt9")
        .arg(&jt9)
        .output()
        .unwrap();
    assert!(
        corrected.status.success(),
        "{}",
        String::from_utf8_lossy(&corrected.stderr)
    );
    assert_combined(&parse_terminal(&corrected.stdout));
    assert_eq!(fs::read_to_string(&off_dial).unwrap(), mistuned);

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

    let listener = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_tdigi"))
        .args(["m1", "replay", "--config"])
        .arg(&config_path)
        .arg("--wsjtx-udp")
        .arg(listener.local_addr().unwrap().to_string())
        .args(["--wsjtx-id", "Receiver"])
        .arg("--jt9")
        .arg(&jt9)
        .output()
        .expect("run mixed-mode YAML replay");
    assert!(
        output.status.success(),
        "combined YAML replay failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_cq_replay(&config_path, &jt9);
    assert_combined_slice_status(&config_path, &jt9, &output.stderr);
    assert_combined(&parse_terminal(&output.stdout));
    let filtered = Command::new(env!("CARGO_BIN_EXE_tdigi"))
        .args(["m1", "replay", "--config"])
        .arg(&config_path)
        .args(["--first-heard", "grid", "--jt9"])
        .arg(&jt9)
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&filtered.stderr);
    assert!(filtered.status.success(), "{stderr}");
    assert!(
        stderr.contains("SWL: decoded 3 slots, dropped 0"),
        "{stderr}"
    );
    let mut grids = parse_terminal(&filtered.stdout);
    grids.sort_by(|a, b| a.mode.cmp(&b.mode));
    let rows: Vec<_> = grids
        .iter()
        .map(|r| (r.mode.as_str(), r.message.as_str()))
        .collect();
    assert_eq!(rows, [("FT4", "CQ K2ABC FN31"), ("FT8", "CQ K1ABC FN42")]);
    assert_replay_datagrams(listener);
}

fn assert_replay_datagrams(listener: std::net::UdpSocket) {
    use std::collections::{HashMap, HashSet};
    use tdigi_core::wsjt_udp::{encode, parse_decode};

    listener
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    let mut dials = HashMap::new();
    let mut closed = HashSet::new();
    let mut messages: HashMap<_, _> = include_str!("data/combined-expected.tsv")
        .lines()
        .skip(1)
        .map(|line| {
            let fields: Vec<_> = line.split('\t').collect();
            (fields[5], (fields[1].parse::<u64>().unwrap(), fields[3]))
        })
        .collect();
    let mut buf = [0; 2048];
    while closed.len() < 2 {
        let len = listener.recv(&mut buf).unwrap();
        let packet = &buf[..len];
        let kind = u32::from_be_bytes(packet[8..12].try_into().unwrap());
        let n = u32::from_be_bytes(packet[12..16].try_into().unwrap()) as usize;
        let id = std::str::from_utf8(&packet[16..16 + n])
            .unwrap()
            .to_string();
        assert!(matches!(id.as_str(), "Receiver" | "Receiver-2"));
        assert!(!closed.contains(&id));
        match kind {
            encode::HEARTBEAT => {}
            encode::STATUS => {
                dials.insert(
                    id,
                    u64::from_be_bytes(packet[16 + n..24 + n].try_into().unwrap()),
                );
            }
            encode::DECODE => {
                let decode = parse_decode(packet).unwrap().unwrap();
                let (dial, mode) = messages.remove(decode.message.as_str()).unwrap();
                assert_eq!(dials.get(&id), Some(&dial));
                assert_eq!(decode.mode.to_string(), mode);
                assert_eq!(decode.off_air, Some(true));
            }
            encode::CLOSE => {
                closed.insert(id);
            }
            _ => panic!("unexpected WSJT-X packet {kind}"),
        }
    }
    assert!(
        messages.is_empty(),
        "missing decodes at CLI exit: {messages:?}"
    );
}

#[test]
fn kiwi_diagnostics_keep_the_private_url_on_the_wire() {
    use std::io::{BufRead, BufReader};

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = listener.local_addr().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let profile = dir.path().join("kiwi.yaml");
    fs::write(
        &profile,
        format!(
            r#"
station: {{call: N0CALL, tz: UTC}}
swl: true
source:
  type: web_sdr
  opted_in: true
  url: "ws://{endpoint}/private-path/SND?key=private-query#private-fragment"
  rate: 12000
  freq_hz: 14074000
slices: [{{name: cw, mode: CW, offset_hz: 300, decoder: cw}}]
"#
        ),
    )
    .unwrap();

    let server = thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let request: Vec<_> = BufReader::new(&socket)
            .lines()
            .map(Result::unwrap)
            .take_while(|line| !line.is_empty())
            .collect();
        assert_eq!(request[0], "GET /private-path/SND HTTP/1.1");
        socket
            .write_all(
                b"HTTP/1.1 302 Found\r\nLocation: /private-redirect\r\nContent-Length: 0\r\n\r\n",
            )
            .unwrap();
    });
    let output = Command::new(env!("CARGO_BIN_EXE_tdigi"))
        .args(["m1", "live", "--config"])
        .arg(profile)
        .output()
        .unwrap();
    let err = String::from_utf8(output.stderr).unwrap();
    assert!(!output.status.success());
    assert!(err.contains("Receiver redirected"), "{err}");
    server.join().unwrap();
    assert!(output.stdout.is_empty());
    assert!(
        !err.contains("private-") && !err.contains("127.0.0.1"),
        "{err}"
    );
    assert!(
        err.contains("receiver=kiwi1 rate=12000 Hz rf_center=14074000 Hz offset=+300 Hz"),
        "{err}"
    );
}

#[test]
fn slice_info_distinguishes_two_ft4_decodes_of_the_same_message() {
    let dir = tempfile::tempdir().unwrap();
    let mut wav =
        hound::WavReader::new(std::io::Cursor::new(include_bytes!("data/ft4-first.wav"))).unwrap();
    assert_eq!(wav.spec().sample_rate, 12_000);
    // Keeping even samples multiplies by (1 + (-1)^n) / 2, placing copies at
    // 0 and -6000 Hz. Tune the lower slice 250 Hz high so the DFs also differ.
    let mut iq = vec![0_u8; 90_000 * 4];
    for (frame, sample) in iq
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .zip(wav.samples::<i16>())
        .step_by(2)
    {
        frame[..2].copy_from_slice(&sample.unwrap().to_le_bytes());
    }
    fs::write(dir.path().join("two.s16"), iq).unwrap();
    let config = dir.path().join("two.yaml");
    fs::write(
        &config,
        r#"swl: true
source:
  type: file
  path: two.s16
  format: s16le
  rate: 12000
  freq_hz: 14080000
  start_utc: "2026-12-04T12:00:00Z"
slices:
  - {name: "RX A", mode: FT4, offset_hz: -5750, decoder: jt9}
  - {name: "RX_A", mode: FT4, offset_hz: 0, decoder: jt9}
"#,
    )
    .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_tdigi"))
        .args(["m1", "replay", "--slice-info", "--dx-info", "--config"])
        .arg(config)
        .arg("--jt9")
        .arg(support::executable("TDIGI_JT9", "jt9"))
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let mut records = parse_terminal(&output.stdout);
    assert_eq!(records.len(), 2, "{records:?}");
    records.sort_by_key(|r| r.df_hz);
    let expected = [
        ("RX%20A", 14_074_250, 1250, 14_075_500),
        ("RX_A", 14_080_000, 1500, 14_081_500),
    ];
    for (record, (name, dial, df, signal)) in records.iter().zip(expected) {
        assert_eq!(record.slot, START);
        assert_eq!(record.mode, "FT4");
        assert!(record.df_hz.abs_diff(df) <= 4, "{record:?}");
        let (message, rf) = record.message.rsplit_once(" rf_hz=").unwrap();
        let rf = rf.parse::<u32>().unwrap();
        assert!(rf.abs_diff(signal) <= 4, "{record:?}");
        assert_eq!(rf.checked_sub(dial), Some(record.df_hz));
        assert_eq!(
            message,
            format!(
                "CQ K2ABC FN31 call=K2ABC dxcc=United_States prefix=K distance_km= bearing_deg= approx=false slice={name} dial_hz={dial}"
            )
        );
    }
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

const JS8_KIWI: &str = r#"version: 1
swl: true
source:
  type: web_sdr
  url: "ws://first.example:8073"
  rate: 12000
  freq_hz: 10130000
  opted_in: true
  extra_slices:
    - url: "ws://second.example:8073"
      center_hz: 10130000
      slices: [{name: js8, mode: JS8Call, decoder: js8call, offset_hz: 0}]
receive_plan: {kind: kiwi, meters: 30, focus: JS8Call}
"#;

fn load_without_js8(yaml: &str) -> tdigi_core::Result<Config> {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("kiwi.yaml");
    fs::write(&path, yaml).unwrap();
    let config = load_config_for_session(&path, &Cancel::new(), |mode| mode.js8_speed().is_none());
    assert_eq!(fs::read_to_string(path).unwrap(), yaml);
    config
}

#[test]
fn disabled_js8_keeps_both_kiwi_receivers_on_the_saved_focus() {
    let saved_hidden = format!("{JS8_KIWI}decode: {{hidden_modes: [JS8Call]}}\n");
    let check = |center: i64, slices: &[Slice]| {
        let [slice] = slices else {
            panic!("expected only FT8")
        };
        assert_eq!(slice.mode, Mode::Ft8);
        assert_eq!(center, 10_134_500);
        assert_eq!(center + slice.offset_hz, 10_136_000);
    };
    for yaml in [JS8_KIWI, &saved_hidden] {
        let config = load_without_js8(yaml).unwrap();
        validate(&config, true).unwrap();
        check(config.source.rate_and_center().1, &config.slices);
        let Source::WebSdr { extra_slices, .. } = config.source else {
            panic!("expected KiwiSDR")
        };
        assert_eq!(extra_slices.len(), 1);
        check(extra_slices[0].center_hz, &extra_slices[0].slices);
    }
}

#[test]
fn disabled_js8_drops_empty_extras_only_after_validation() {
    let only_js8 = format!("{JS8_KIWI}decode: {{hidden_modes: [FT8]}}\n");
    assert_eq!(
        load_without_js8(&only_js8).unwrap_err().to_string(),
        "No enabled decoder slices remain"
    );
    let cw = only_js8.replace("focus: JS8Call", "focus: CW");
    let config = load_without_js8(&cw).unwrap();
    assert!(
        matches!(config.source, Source::WebSdr { extra_slices, .. } if extra_slices.is_empty())
    );
    let shared = cw.replace("second.example", "first.example");
    let error = load_without_js8(&shared).unwrap_err().to_string();
    assert!(error.contains("Allow multiple slots"), "{error}");
}

#[test]
fn disabled_js8_still_validates_legacy_slices() {
    let legacy = include_str!("../../../examples/m1-file.yaml");
    for second in [
        "name: extra, offset_hz: 0, decoder: jt9",
        "name: ft8, offset_hz: 0, decoder: js8call",
        "name: extra, offset_hz: 240000, decoder: js8call",
    ] {
        let yaml = legacy.replace("}]", &format!("}}, {{mode: JS8Call, {second}}}]"));
        assert!(tdigi_core::config::parse_config(&yaml).is_ok());
        assert!(load_without_js8(&yaml).is_err(), "{second}");
    }
}

#[cfg(unix)]
#[test]
fn disabled_js8_skips_helper_probes_but_keeps_kiwi_consent_checks() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("kiwi.yaml");
    fs::write(&path, JS8_KIWI.replace("opted_in: true", "opted_in: false")).unwrap();
    let helper = dir.path().join("helper");
    let marker = dir.path().join("probed");
    // Use a separate writer so a concurrent fork cannot inherit the
    // open executable and make the probe fail with ETXTBSY.
    assert!(
        Command::new("/bin/sh")
            .args(["-c", r#"printf '%s' "$2" > "$1""#, "write-probe"])
            .arg(&helper)
            .arg("#!/bin/sh\n: > \"$PROBED\"\nexit 1\n")
            .status()
            .unwrap()
            .success()
    );
    fs::set_permissions(&helper, fs::Permissions::from_mode(0o700)).unwrap();
    let run = |command: &str, disabled: &str, extra: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_tdigi"))
            .args(["m1", command, "--config"])
            .arg(&path)
            .args(["--disable-mode", disabled])
            .args(extra)
            .env("TDIGI_JS8", &helper)
            .env("TDIGI_JS8_TEXT", &helper)
            .env("PROBED", &marker)
            .output()
            .unwrap();
        assert!(!output.status.success());
        String::from_utf8(output.stderr).unwrap()
    };
    for command in ["live", "replay"] {
        for extra in [&[][..], &["--enable-mode", "cw"]] {
            let disabled = run(command, "js8call", extra);
            assert!(disabled.contains("Confirm permission"), "{disabled}");
            assert!(!marker.exists());
        }
    }
    fs::write(
        &path,
        format!("{JS8_KIWI}decode: {{hidden_modes: [JS8Call]}}\n")
            .replace("opted_in: true", "opted_in: false"),
    )
    .unwrap();
    let hidden = run("live", "ft4", &[]);
    assert!(hidden.contains("Confirm permission"), "{hidden}");
    assert!(!marker.exists());
    fs::write(&path, JS8_KIWI.replace("opted_in: true", "opted_in: false")).unwrap();
    let visible = run("live", "ft4", &[]);
    assert!(visible.contains("JS8Call needs"), "{visible}");
    assert!(marker.exists());
}

#[cfg(unix)]
fn decoder_script(dir: &Path, name: &str, body: &str) -> std::path::PathBuf {
    let path = dir.join(name);
    test_script::write(&path, format!("#!/bin/sh\n{body}\n"));
    path
}

#[cfg(unix)]
#[test]
fn decode_info_distinguishes_jt9_confidence_and_preserves_dx() {
    let dir = tempfile::tempdir().unwrap();
    let iq = dir.path().join("input.cf32");
    fs::File::create(&iq)
        .unwrap()
        .set_len(15 * 12_000 * 8)
        .unwrap();
    let jt9 = decoder_script(
        dir.path(),
        "jt9",
        r#"printf '120000 -12 -0.2 1500 ~  %-36s?\n' 'CQ K1ABC FN42'
echo '120000 -12 -0.2 1500 ~  CQ K1ABC FN42'
echo '<DecodeFinished> 0 2 0'"#,
    );
    let replay = |flags: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_tdigi"))
            .args(["m1", "replay", "--iq"])
            .arg(&iq)
            .args([
                "--format=cf32le",
                "--rate=12000",
                "--center=14074000",
                "--offset=0",
                "--start-utc=2026-12-04T12:00:00Z",
                "--jt9",
            ])
            .arg(&jt9)
            .args(flags)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    };
    let base = "2026-12-04T12:00:00Z -12 -0.2 1500 FT8 CQ K1ABC FN42";
    assert_eq!(replay(&[]), format!("{base}\n{base}\n"));
    let low = format!("{base} low_confidence=true provenance=replay");
    let ordinary = format!("{base} low_confidence=false provenance=replay");
    assert_eq!(replay(&["--decode-info"]), format!("{low}\n{ordinary}\n"));
    let dx = " call=K1ABC dxcc=United_States prefix=K distance_km= bearing_deg= approx=false";
    assert_eq!(replay(&["--dx-info"]), format!("{base}{dx}\n{base}{dx}\n"));
    assert_eq!(
        replay(&["--dx-info", "--decode-info"]),
        format!("{low}{dx}\n{ordinary}{dx}\n")
    );
    let slice = " slice=ft8 dial_hz=14074000 rf_hz=14075500";
    assert_eq!(
        replay(&["--dx-info", "--slice-info", "--decode-info"]),
        format!("{low}{dx}{slice}\n{ordinary}{dx}{slice}\n")
    );
}

#[cfg(unix)]
fn js8_replay(seconds: u64, flags: &[&str]) -> std::process::Output {
    js8_replay_slices(
        seconds,
        flags,
        "12:00:15",
        r#"  - {name: "js8\nweak", mode: JS8Call, offset_hz: 7000, decoder: js8call}"#,
    )
}

#[cfg(unix)]
fn js8_replay_slices(
    seconds: u64,
    flags: &[&str],
    start: &str,
    slices: &str,
) -> std::process::Output {
    let dir = tempfile::tempdir().unwrap();
    let decoder = decoder_script(
        dir.path(),
        "js8",
        r#"
if test "$1" = "-h"; then
    echo 'Reads data from *.wav files. --js8 --sub-mode --syncStats'
    exit
fi
for wav do :; done
case "$3:$wav" in
    A:*_120000.wav) echo '120000  12  0.0 1500 A  tYuMzodwMXfN         1   ' ;;
    A:*_120015.wav)
        echo '120015  12  0.0 1500 A  DIRECTED0001         1   '
        echo '120015  12  0.0 1800 A  UNKNOWN00001         3   '
        echo '<DecodeFinished>   2'
        exit ;;
    A:*_120030.wav) echo '120030  12  0.0 1500 A  DIRECTED0002         2   ' ;;
    A:*_120045.wav)
        echo '120045  12  0.0 1100 A  PartialFrame         0   '
        echo '120045  12  0.0 1200 A  NoSenderHere         3   '
        echo '120045  12  0.0 1250 A  BadSender123         3   '
        echo '120045  12  0.0 1300 A  SenderOnAir1         3   '
        echo '120045  12  0.0 1400 A  SenderOnAir2         3   '
        echo '<DecodeFinished>   5'
        exit ;;
    A:*_120100.wav) echo '120100  12  0.0 1500 A  DIRECTED0001         1   ' ;;
    A:*_120115.wav) echo '120115  12  0.0 1500 A  DIRECTED0002         2   ' ;;
    B:*_120100.wav) echo '120100  12  0.0 1500 B  tYuMzodwMXfN         5   ' ;;
    B:*_120110.wav) echo '120110  12  0.0 1500 B  uYuMzodwMXfN         6   ' ;;
    B:*_120120.wav) echo '<DecodeFinished>   0'; exit ;;
    E:*_120100.wav) echo '120100  12  0.0 1500 E  tYuMzodwMXfN         5   ' ;;
    *) exit 1 ;;
esac
echo '<DecodeFinished>   1'
"#,
    );
    let text = decoder_script(
        dir.path(),
        "tdigi-js8-text",
        r#"
case "$*" in
    --version) echo 'tdigi-js8-text 2.2.0 protocol 2' ;;
    "--verify "*|"3 0 UNKNOWN00001") exit 0 ;;
    "1 0 tYuMzodwMXfN") printf '%s' '{"kind":4,"message":"HELLO WORLD THIS IS A ","compound":"","from":"","to":"","command":"","extra":"","checksum":0,"cq":false}' ;;
    "1 0 DIRECTED0001") echo '{"kind":3,"message":"K1ABC: K2ABC MSG ","compound":"","from":"K1ABC","to":"K2ABC","command":" MSG","extra":"","checksum":16,"cq":false}' ;;
    "2 0 DIRECTED0002") echo '{"kind":4,"message":"BAD PAYLOAD CRC","compound":"","from":"","to":"","command":"","extra":"","checksum":0,"cq":false}' ;;
    "0 0 "*|"3 0 "*)
        case "$3" in
            PartialFrame) from=OR4TN; message='PARTIAL' ;;
            NoSenderHere) from=''; message='CQ K1ABC FN42' ;;
            BadSender123) from=K; message='HELLO' ;;
            SenderOnAir1) from=or4tn/p; message='CQ W1AW FN31' ;;
            SenderOnAir2) from=OR4TN; message='CQ G2XYZ IO91' ;;
            *) exit 1 ;;
        esac
        printf '{"kind":0,"message":"%s","compound":"","from":"%s","to":"","command":"","extra":"","checksum":0,"cq":false}\n' "$message" "$from" ;;
    "5 1 tYuMzodwMXfN"|"5 4 tYuMzodwMXfN") echo '{"kind":4,"message":"HELLO","compound":"","from":"","to":"","command":"","extra":"","checksum":0,"cq":false}' ;;
    "6 1 uYuMzodwMXfN") echo '{"kind":4,"message":" WORLD","compound":"","from":"","to":"","command":"","extra":"","checksum":0,"cq":false}' ;;
    *) exit 1 ;;
esac
"#,
    );
    fs::File::create(dir.path().join("input.cf32"))
        .unwrap()
        .set_len(seconds * 24_000 * 8)
        .unwrap();
    let config = dir.path().join("test.yaml");
    fs::write(
        &config,
        format!(
            r#"swl: true
source:
  type: file
  path: input.cf32
  format: cf32le
  rate: 24000
  freq_hz: 14071000
  start_utc: "2026-12-04T{start}Z"
slices:
{slices}
"#
        ),
    )
    .unwrap();
    Command::new(env!("CARGO_BIN_EXE_tdigi"))
        .args(["m1", "replay", "--config"])
        .arg(config)
        .args(flags)
        .env("TDIGI_JS8", decoder)
        .env("TDIGI_JS8_TEXT", text)
        .output()
        .unwrap()
}

#[cfg(unix)]
#[test]
fn first_heard_js8_uses_complete_frame_senders_and_ignores_text_grids() {
    let output = js8_replay(45, &["--first-heard", "either", "--dx-info"]);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    assert!(stderr.contains("rejected JS8 checksum"), "{stderr}");
    let rows = parse_terminal(&output.stdout);
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0].df_hz, 1300);
    assert_eq!(
        rows[0].message,
        "CQ W1AW FN31 call=OR4TN/P dxcc=Antarctica prefix=CE9 distance_km= bearing_deg= approx=true"
    );
}

#[cfg(unix)]
#[test]
fn js8_incomplete_header_is_marked_on_stderr() {
    let output = js8_replay(15, &[]);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert_eq!(stdout.lines().count(), 1);
    assert!(
        stdout.trim_end().ends_with("JS8Call K1ABC: K2ABC MSG"),
        "{stdout}"
    );
    let mut warnings = stderr
        .lines()
        .filter(|line| line.starts_with("Incomplete JS8"));
    let warning = warnings.next().expect("missing partial message warning");
    assert!(
        warning.contains(r"js8\nweak")
            && warning.contains("12:00:15")
            && warning.contains("1500 Hz"),
        "{warning}"
    );
    assert_eq!(warnings.next(), None);
}

#[cfg(unix)]
#[test]
fn js8_checksum_rejection_is_diagnostic_only() {
    for flags in [&[][..], &["--slice-status"]] {
        let output = js8_replay(30, flags);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{stderr}");
        assert!(
            output.stdout.is_empty(),
            "{:?}",
            String::from_utf8_lossy(&output.stdout)
        );
        if !flags.is_empty() {
            assert!(
                stderr.contains(r#""js8\nweak" JS8Call (Normal) dial=14078000 Hz"#),
                "{stderr}"
            );
            assert_eq!(
                stderr
                    .matches(r"warning: slice js8\nweak: rejected JS8 checksum")
                    .count(),
                1,
                "{stderr}"
            );
        }
        assert_eq!(
            stderr.matches("rejected JS8 checksum").count(),
            1,
            "{stderr}"
        );
        assert!(!stderr.contains("Incomplete JS8"), "{stderr}");
    }
}

#[cfg(unix)]
#[test]
fn decode_info_reports_js8_speed_and_assembly_on_a_shared_dial() {
    let output = js8_replay_slices(
        30,
        &["--decode-info", "--dx-info"],
        "12:01:00",
        "  - {name: first, mode: JS8Fast, offset_hz: 7000, decoder: js8call}
  - {name: second, mode: JS8Slow, offset_hz: 7000, decoder: js8call}
  - {name: rejected, mode: JS8Call, offset_hz: 7000, decoder: js8call}",
    );
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(
        stderr.matches("rejected JS8 checksum").count(),
        1,
        "{stderr}"
    );
    for private in ["BAD PAYLOAD", "tYuMzodwMXfN", "uYuMzodwMXfN"] {
        assert!(!stderr.contains(private), "{stderr}");
    }
    let stdout = String::from_utf8(output.stdout).unwrap();
    let mut lines: Vec<_> = stdout.lines().collect();
    lines.sort_unstable();
    let dx = " call= dxcc= prefix= distance_km= bearing_deg= approx=false";
    assert_eq!(
        lines,
        [
            format!(
                "2026-12-04T12:01:00Z +12 +0.0 1500 JS8Call HELLO WORLD low_confidence=false provenance=replay js8_speed=B js8_profile=Fast js8_status=complete js8_frames=2{dx}"
            ),
            format!(
                "2026-12-04T12:01:00Z +12 +0.0 1500 JS8Call HELLO low_confidence=true provenance=replay js8_speed=E js8_profile=Slow js8_status=partial js8_frames=1{dx}"
            ),
        ]
    );
}

#[test]
fn eu_vhf_recovers_both_calls_from_an_earlier_slot_after_restart() {
    let dir = tempfile::tempdir().unwrap();
    let sim = support::executable("TDIGI_FT8SIM", "ft8sim");
    let jt9 = support::executable("TDIGI_JT9", "jt9");
    let replay = |message: &str| {
        let simulated = Command::new(&sim)
            .current_dir(dir.path())
            .args([message, "1500", "0", "0", "0", "1", "99"])
            .output()
            .unwrap();
        assert!(simulated.status.success(), "{simulated:?}");
        let result = Command::new(env!("CARGO_BIN_EXE_tdigi"))
            .current_dir(dir.path())
            .env("XDG_CACHE_HOME", dir.path())
            .env("LOCALAPPDATA", dir.path())
            .args([
                "m1",
                "replay-wav",
                "--wav",
                "000000_000001.wav",
                "--dial-hz",
                "14074000",
                "--start-utc",
                START,
                "--mode",
                "ft8",
                "--dx-info",
                "--jt9",
            ])
            .arg(&jt9)
            .output()
            .unwrap();
        assert!(result.status.success(), "{result:?}");
        String::from_utf8(result.stdout).unwrap()
    };
    let contest = "<PA9XYZ> <G4ABC> 580256 KP40HU";
    let unknown = replay(contest);
    assert!(unknown.contains("<...> <...> 580256 KP40HU"), "{unknown}");
    assert!(replay("PA9XYZ G4ABC IO91").contains("PA9XYZ G4ABC IO91"));
    let resolved = replay(contest);
    assert!(
        resolved.contains("<PA9XYZ> <G4ABC> 580256 KP40HU call=G4ABC dxcc=England"),
        "{resolved}"
    );
}
