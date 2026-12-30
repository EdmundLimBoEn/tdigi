#![cfg(target_os = "linux")]

use std::{
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    process::{Command, Stdio},
    sync::mpsc,
    thread,
    time::Duration,
};

#[test]
fn stream_uses_station_profile_and_filters_worked_and_other_bands() {
    let dir = tempfile::tempdir().unwrap();
    let profile = dir.path().join("org.tdigi.desktop");
    std::fs::create_dir(&profile).unwrap();
    std::fs::write(
        profile.join("config.yaml"),
        "version: 1\nswl: true\nstation:\n  call: 9v1swl\n",
    )
    .unwrap();
    std::fs::write(profile.join("awards.json"), r#"{"sources":{"adif":[{"call":"JA1ABC","date":"20261201","time":"090000","band":"20m","mode":"FT8","dxcc":339,"confirmed":false}]}}"#).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_tdigi"))
        .env("XDG_CONFIG_HOME", dir.path())
        .env("XDG_DATA_HOME", dir.path())
        .args([
            "spots",
            "--json",
            "--cluster",
            &listener.local_addr().unwrap().to_string(),
            "--band",
            "20M",
            "--needed",
        ])
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let stdout = child.stdout.take().unwrap();
    let (tx, rx) = mpsc::channel();
    let worker = thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        socket.write_all(b"Please enter your callsign: ").unwrap();
        let mut login = [0; 8];
        socket.read_exact(&mut login).unwrap();
        assert_eq!(&login, b"9V1SWL\r\n");
        socket.write_all(b"9V1SWL de TEST >\r\nDX de W3LPL: 14074.0 JA2XYZ FT8 0643Z\r\nDX de F1HDE: 10138.0 ZL3BWE FT8 0643Z\r\nDX de LU1EEP: 14074.0 9A60CBM FT8 0643Z\r\n").unwrap();
        let line = BufReader::new(stdout).lines().next().unwrap().unwrap();
        tx.send(line).unwrap();
        let mut extra = Vec::new();
        socket.read_to_end(&mut extra).unwrap();
        assert!(extra.is_empty());
    });
    let line = rx.recv_timeout(Duration::from_secs(15));
    let _ = child.kill();
    child.wait().unwrap();
    let spot: serde_json::Value = serde_json::from_str(&line.unwrap()).unwrap();
    worker.join().unwrap();
    assert_eq!(spot["call"], "9A60CBM");
    assert_eq!(spot["entity"], "Croatia");
    assert_eq!(spot["credit"], "needed");
    assert_eq!(spot["awards"]["bandWorked"], false);
    assert_eq!(spot["frequency_khz"], 14074.0);
}
