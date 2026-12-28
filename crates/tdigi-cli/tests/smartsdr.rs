//! Drive the live CLI through stream creation, IQ ingestion and a corrupt packet.
use std::{
    io::{BufRead, BufReader, Write},
    net::{TcpListener, UdpSocket},
    process::Command,
    thread,
    time::Duration,
};

#[test]
fn live_smartsdr_reports_bad_udp_payload_and_removes_stream() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let worker = thread::spawn(move || {
        let (mut tcp, _) = listener.accept().unwrap();
        tcp.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        let udp = UdpSocket::bind("127.0.0.1:0").unwrap();
        let mut port = 0u16;
        writeln!(tcp, "H1234").unwrap();
        for line in BufReader::new(tcp.try_clone().unwrap()).lines() {
            let line = line.unwrap();
            let (seq, cmd) = line[1..].split_once('|').unwrap();
            if let Some(p) = cmd.strip_prefix("client udpport ") {
                port = p.parse().unwrap();
            }
            let mut body = "";
            match cmd {
                "sub pan all" => {
                    writeln!(tcp, "S0|display pan 0x40000000 daxiq=3 center=14.074000").unwrap()
                }
                "stream create type=dax_iq daxiq_channel=3" => body = "20000003",
                "stream set 0x20000003 daxiq_rate=24" => {
                    let mut packet = vec![
                        0x18, 0xd0, 0, 9, 0x20, 0, 0, 3, 0, 0, 0x1c, 0x2d, 0x53, 0x4c, 2, 0xe3,
                    ];
                    packet.resize(36, 0);
                    udp.send_to(&packet, ("127.0.0.1", port)).unwrap();
                    packet[1] = 0xd1;
                    packet[28..32].copy_from_slice(&f32::NAN.to_le_bytes());
                    udp.send_to(&packet, ("127.0.0.1", port)).unwrap();
                }
                "stream remove 0x20000003" => {
                    writeln!(tcp, "R{seq}|0|").unwrap();
                    return;
                }
                _ => {}
            }
            writeln!(tcp, "R{seq}|0|{body}").unwrap();
        }
        panic!("CLI closed without removing the DAX stream");
    });
    let result = Command::new(env!("CARGO_BIN_EXE_tdigi"))
        .args([
            "m1",
            "live",
            "--source",
            "smartsdr",
            "--endpoint",
            &address.to_string(),
            "--center",
            "14074000",
            "--rate",
            "24000",
            "--dax-channel",
            "3",
            "--offset",
            "0",
            "--mode",
            "cw",
        ])
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&result.stderr);
    assert!(
        !result.status.success() && stderr.contains("Invalid SmartSDR packet"),
        "{stderr}"
    );
    worker.join().unwrap();
}
