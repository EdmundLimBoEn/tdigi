use std::{
    net::UdpSocket,
    process::{Command, Stdio},
    time::Duration,
};

#[test]
fn cli_live_hl2_starts_and_stops_on_corrupt_stream() {
    let radio = UdpSocket::bind("127.0.0.1:0").unwrap();
    radio
        .set_read_timeout(Some(Duration::from_secs(6)))
        .unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_tdigi"))
        .args([
            "m1",
            "live",
            "--source",
            "openhpsdr",
            "--protocol",
            "1",
            "--endpoint",
            &radio.local_addr().unwrap().to_string(),
            "--center",
            "14074000",
            "--rate",
            "96000",
            "--attenuation-db",
            "12",
            "--mode",
            "cw",
            "--offset",
            "0",
        ])
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut buf = [0; 1500];
    let (len, peer) = match radio.recv_from(&mut buf) {
        Ok(packet) => packet,
        Err(err) => {
            let _ = child.kill();
            let output = child.wait_with_output().unwrap();
            panic!(
                "No discovery at {} ({err}). CLI {}: {}",
                radio.local_addr().unwrap(),
                output.status,
                String::from_utf8_lossy(&output.stderr)
            );
        }
    };
    assert_eq!(len, 63);
    assert_eq!(buf[..3], [239, 254, 2]);
    let mut reply = [0; 60];
    reply[..3].copy_from_slice(&[239, 254, 2]);
    reply[10] = 6;
    radio.send_to(&reply, peer).unwrap();
    let mut rate = false;
    let mut attenuation = false;
    loop {
        let len = radio.recv(&mut buf).unwrap();
        if len == 64 {
            assert_eq!(buf[3], 1);
            break;
        }
        assert_eq!(buf[11] & 1, 0);
        rate |= buf[11..13] == [0, 1];
        attenuation |= buf[11] == 20 && buf[15] == 44;
    }
    assert!(rate && attenuation);
    let mut iq = [0; 1032];
    iq[..4].copy_from_slice(&[239, 254, 1, 6]);
    iq[8..11].fill(127);
    iq[520..523].fill(127);
    radio.send_to(&iq, peer).unwrap();
    iq[7] = 1;
    iq[8] = 0;
    radio.send_to(&iq, peer).unwrap();
    loop {
        let len = radio.recv(&mut buf).unwrap();
        if len == 64 {
            assert_eq!(buf[..4], [239, 254, 4, 0]);
            break;
        }
    }
    let output = child.wait_with_output().unwrap();
    assert!(!output.status.success());
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(error.contains("Invalid OpenHPSDR IQ packet."), "{error}");
}

#[test]
fn cli_profile_defaults_to_rx_and_send_needs_consent() {
    let yaml = include_str!("../../../examples/openhpsdr.yaml");
    let settings = tdigi_core::settings::Settings::parse(yaml).unwrap();
    assert!(!settings.transmit.enabled);
    tdigi_core::config::validate(&settings.runtime().unwrap(), true).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_tdigi"))
        .args([
            "openhpsdr-tx",
            "--settings",
            "missing",
            "--jt9",
            "missing",
            "--message",
            "CQ K0EDL",
        ])
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("--arm"));
}
