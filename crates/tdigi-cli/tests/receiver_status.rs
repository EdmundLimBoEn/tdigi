use std::{
    fs,
    io::{self, Read, Write},
    net::TcpListener,
    process::Command,
    thread,
    time::Duration,
};

#[test]
fn receiver_status_explains_an_invalid_kiwi_address() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("receiver.yaml");
    fs::write(
        &path,
        r#"swl: true
source: {type: web_sdr, url: "ftp://private.invalid", rate: 12000, freq_hz: 7074000, opted_in: true}
slices: [{name: cw, mode: CW, decoder: cw, offset_hz: 0}]"#,
    )
    .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_tdigi"))
        .args(["m1", "live", "--receiver-status", "--config"])
        .arg(path)
        .output()
        .unwrap();
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    assert!(!stderr.contains("private.invalid") && !stderr.contains("state=opened"));
    assert!(
        stderr.contains("receiver address") && stderr.contains("8073"),
        "{stderr}"
    );
}

#[test]
fn receiver_status_replay_preserves_decodes_and_requires_a_successful_open() {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("replay.yaml");
    fs::write(
        &config,
        r#"swl: true
source: {type: file, path: private.iq, format: s16le, rate: 12000, freq_hz: 14073000, start_utc: "2026-12-04T12:00:00Z"}
slices: [{name: cw, mode: CW, offset_hz: 1000, decoder: cw}]"#,
    ).unwrap();
    let replay = || {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_tdigi"));
        cmd.args(["m1", "replay", "--config"]).arg(&config);
        cmd
    };
    let missing = replay().arg("--receiver-status").output().unwrap();
    assert!(!missing.status.success());
    assert!(!String::from_utf8_lossy(&missing.stderr).contains("receiver status:"));

    // Three 60 ms dots at 700 Hz above the dial, followed by silence.
    let mut iq = vec![0; 24_000 * 4];
    for dot in [6000, 7440, 8880] {
        for n in dot..dot + 720 {
            let phase = std::f64::consts::TAU * 1700.0 * n as f64 / 12_000.0;
            let i = (phase.cos() * 14_000.0) as i16;
            let q = (phase.sin() * 14_000.0) as i16;
            iq[4 * n..4 * n + 2].copy_from_slice(&i.to_le_bytes());
            iq[4 * n + 2..4 * n + 4].copy_from_slice(&q.to_le_bytes());
        }
    }
    fs::write(dir.path().join("private.iq"), iq).unwrap();
    let default = replay().output().unwrap();
    let enabled = replay().arg("--receiver-status").output().unwrap();
    let stderr = String::from_utf8(enabled.stderr).unwrap();
    assert!(
        default.status.success() && enabled.status.success(),
        "{stderr}"
    );
    assert_eq!(enabled.stdout, default.stdout);
    let text = String::from_utf8_lossy(&enabled.stdout);
    assert!(
        text.contains(" CW cw 14074000 ") && text.trim_end().ends_with(" S"),
        "{text}"
    );
    let status = "receiver status: receiver=1 source=file state=opened readback=fileMetadata rf_center_hz=14073000 rate_hz=12000 timing=fileUtc gain_db=n/a\n";
    assert_eq!(stderr.matches(status).count(), 1, "{stderr}");
    assert_eq!(stderr.replace(status, "").as_bytes(), default.stderr);
    assert!(!stderr.contains("private.iq"));

    let (reader, writer) = io::pipe().unwrap();
    drop(reader);
    let closed = replay()
        .arg("--receiver-status")
        .stderr(writer)
        .output()
        .unwrap();
    assert!(closed.status.success());
    assert_eq!(closed.stdout, default.stdout);
}

#[test]
fn receiver_status_cannot_be_forged_by_slice_names() {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("multi.yaml");
    fs::write(dir.path().join("empty.iq"), []).unwrap();
    fs::write(
        &config,
        r#"swl: true
source: {type: file, path: empty.iq, format: s16le, rate: 12000, freq_hz: 7074000, start_utc: "2026-12-04T12:00:00Z"}
slices:
  - {name: "a\nreceiver status: forged", mode: CW, offset_hz: 0, decoder: cw}
  - {name: "wss://private.example/?key=secret", mode: CW, offset_hz: 1000, decoder: cw}"#,
    )
    .unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_tdigi"))
        .args(["m1", "replay", "--receiver-status", "--config"])
        .arg(config)
        .output()
        .unwrap();
    let stderr = String::from_utf8(result.stderr).unwrap();
    assert!(result.status.success(), "{stderr}");
    assert!(result.stdout.is_empty());
    assert_eq!(stderr.matches("receiver status:").count(), 1, "{stderr}");
    assert_eq!(
        stderr.matches("slice: [redacted] CW").count(),
        2,
        "{stderr}"
    );
    assert!(!stderr.contains("private") && !stderr.contains("secret"));
}

#[test]
fn receiver_status_live_keeps_rtl_requests_separate_from_gain_readback() {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("live.yaml");
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = listener.local_addr().unwrap();
    fs::write(
        &config,
        format!(
            r#"swl: true
source:
  type: rtl_tcp
  endpoint: "{endpoint}"
  receiver_profile: converter
  converter_offset_hz: 125000000
  rate: 240000
  freq_hz: 14050000
  gain: "197"
slices: [{{name: cw, mode: CW, decoder: cw, offset_hz: 24000}}]"#,
        ),
    )
    .unwrap();
    let server = thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        let timeout = Some(Duration::from_secs(10));
        socket.set_read_timeout(timeout).unwrap();
        socket.set_write_timeout(timeout).unwrap();
        socket.write_all(b"RTL0\0\0\0\0\0\0\0\0").unwrap();
        socket.read_exact(&mut [0; 7 * 5]).unwrap();
        // One second of settling samples and one retained IQ pair before EOF.
        socket.write_all(&vec![128; 2 * (240_000 + 1)]).unwrap();
    });
    let output = Command::new(env!("CARGO_BIN_EXE_tdigi"))
        .args(["m1", "live", "--receiver-status", "--config"])
        .arg(config)
        .output()
        .unwrap();
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert_eq!(output.status.code(), Some(1), "{stderr}");
    assert!(stderr.contains("live IQ source disconnected"), "{stderr}");
    server.join().unwrap();
    assert!(output.stdout.is_empty());
    assert!(stderr.contains("gain=19.7 dB") && stderr.contains("tune=139050000 Hz"));
    assert!(!stderr.contains(&endpoint.to_string()));
    assert_eq!(
        stderr
            .lines()
            .filter(|line| line.starts_with("receiver status:"))
            .collect::<Vec<_>>(),
        [
            "receiver status: receiver=1 source=rtl_tcp state=opened readback=requested rf_center_hz=14050000 rate_hz=240000 timing=hostArrivalUtc gain_db=n/a"
        ],
    );
}
