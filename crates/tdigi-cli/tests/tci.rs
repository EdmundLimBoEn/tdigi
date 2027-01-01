//! Run the installed command parser and core against a local TCI peer.
use std::{
    net::TcpListener,
    process::{Command, Stdio},
    time::Duration,
};
use tungstenite::Message;

#[test]
fn cat_cli_reads_state_and_live_cli_opens_iq() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    for cat in [true, false] {
        let mut cli = Command::new(env!("CARGO_BIN_EXE_tdigi"));
        if cat {
            cli.arg("tci-cat");
        } else {
            cli.args([
                "m1",
                "live",
                "--source",
                "tci",
                "--tci-stream",
                "iq",
                "--offset",
                "0",
                "--mode",
                "cw",
            ]);
        }
        let mut child = cli
            .args([
                "--endpoint",
                &listener.local_addr().unwrap().to_string(),
                "--tci-receiver",
                "1",
            ])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let end = std::time::Instant::now() + Duration::from_secs(10);
        let tcp = loop {
            if let Ok((socket, _)) = listener.accept() {
                break socket;
            }
            if child.try_wait().unwrap().is_some() || std::time::Instant::now() > end {
                let _ = child.kill();
                panic!(
                    "CLI did not connect: {:?}",
                    child.wait_with_output().unwrap()
                );
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        tcp.set_nonblocking(false).unwrap();
        tcp.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let mut ws = tungstenite::accept(tcp).unwrap();
        ws.send(Message::text(
            "PROTOCOL:Thetis,2.0;DEVICE:ANAN;TRX_COUNT:2;DDS:1,7074000;READY;",
        ))
        .unwrap();
        if cat {
            for cmd in ["VFO:1,0;", "MODULATION:1;", "SPLIT_ENABLE:1;", "TRX:1;"] {
                assert_eq!(ws.read().unwrap().into_text().unwrap(), cmd);
            }
            ws.send(Message::text(
                "VFO:1,0,7075000;MODULATION:1,DIGU;SPLIT_ENABLE:1,false;TRX:1,false;",
            ))
            .unwrap();
        } else {
            for cmd in ["IQ_SAMPLERATE:48000;", "IQ_START:1;"] {
                assert_eq!(ws.read().unwrap().into_text().unwrap(), cmd);
            }
            let mut packet = vec![0; 64 + 4096];
            for (offset, value) in [(0, 1u32), (4, 48000), (8, 3), (20, 1024), (28, 2)] {
                packet[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
            }
            ws.send(Message::binary(packet)).unwrap();
            ws.close(None).unwrap();
        }
        drop(ws);
        let result = child.wait_with_output().unwrap();
        if cat {
            assert!(result.status.success(), "{result:?}");
            let text = String::from_utf8(result.stdout).unwrap();
            assert!(
                text.contains("Thetis") && text.contains("7075000 Hz DIGU"),
                "{text}"
            );
        } else {
            assert!(!result.status.success());
            let text = String::from_utf8(result.stderr).unwrap();
            assert!(
                text.contains("TCI: 7074000 Hz") && text.contains("TCI disconnected"),
                "{text}"
            );
        }
    }
}

#[test]
fn unsupported_modulation_cannot_apply_a_frequency_change() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_tdigi"))
        .args([
            "tci-cat",
            "--endpoint",
            &listener.local_addr().unwrap().to_string(),
            "--frequency",
            "7074000",
            "--modulation",
            "USBB",
        ])
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("USBB"));
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
}

#[test]
fn send_checks_the_sending_station_before_opening_the_encoder() {
    let dir = tempfile::tempdir().unwrap();
    let settings = dir.path().join("config.yaml");
    let profile =
        include_str!("../../../examples/tci.yaml").replace("enabled: false", "enabled: true");
    std::fs::write(
        &settings,
        format!("{profile}\nstation: {{call: ' k0edl '}}\n"),
    )
    .unwrap();

    for mode in ["ft8", "ft4"] {
        for (message, expected) in [
            ("K0EDL K1ABC -12", "station.call"),
            ("CQ DX K1ABC FN42", "station.call"),
            ("CQ K0EDL/P", "station.call"),
            ("K1ABC K0EDL -12", "Wait for a live decode"),
            ("cq dx k0edl oj11", "missing-jt9"),
        ] {
            // A matching call can reach encoder lookup, but cannot produce audio.
            let result = Command::new(env!("CARGO_BIN_EXE_tdigi"))
                .args(["tci-send", "--licensed", "--settings"])
                .arg(&settings)
                .args([
                    "--frequency",
                    "14074000",
                    "--mode",
                    mode,
                    "--message",
                    message,
                    "--jt9",
                ])
                .arg(dir.path().join("missing-jt9"))
                .output()
                .unwrap();
            let error = String::from_utf8(result.stderr).unwrap();
            assert!(
                !result.status.success() && error.contains(expected),
                "{mode} {message}: {error}"
            );
        }
    }
}
