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
    let output = Command::new(env!("CARGO_BIN_EXE_tdigi"))
        .args(["m1", "replay", "--config"])
        .arg(config)
        .env("TDIGI_JS8", decoder)
        .env("TDIGI_JS8_TEXT", text)
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    assert!(
        output.stdout.is_empty(),
        "{:?}",
        String::from_utf8_lossy(&output.stdout)
    );
    assert!(stderr.contains("rejected JS8 checksum"), "{stderr}");
}
