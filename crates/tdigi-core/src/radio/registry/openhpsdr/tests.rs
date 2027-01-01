use super::*;
use crate::{radio::registry, slice::UsbSlice};
use std::{net::SocketAddr, thread};

fn bind(port: u16) -> std::io::Result<UdpSocket> {
    let socket = UdpSocket::bind(("127.0.0.1", port))?;
    socket.set_read_timeout(Some(Duration::from_secs(4)))?;
    Ok(socket)
}
fn address(socket: &UdpSocket) -> SocketAddrV4 {
    let SocketAddr::V4(peer) = socket.local_addr().unwrap() else {
        unreachable!()
    };
    peer
}
fn recv(socket: &UdpSocket) -> (Vec<u8>, SocketAddr) {
    let mut buf = [0; 1500];
    let (n, peer) = socket.recv_from(&mut buf).unwrap();
    (buf[..n].to_vec(), peer)
}
fn mock(socket: &UdpSocket, status: u8, protocol: u8) -> SocketAddr {
    let (request, peer) = recv(socket);
    let mut reply = [0; 60];
    if protocol == 1 {
        assert_eq!(request.len(), 63);
        assert_eq!(&request[..3], &[239, 254, 2]);
        assert!(request[3..].iter().all(|&b| b == 0));
        reply[..3].copy_from_slice(&[239, 254, status]);
        reply[10] = 6;
    } else {
        assert_eq!(request.len(), 60);
        assert_eq!(&request[..5], &[0, 0, 0, 0, 2]);
        reply[4] = status;
        reply[11] = 10;
        reply[21] = 1;
    }
    socket.send_to(&reply, peer).unwrap();
    peer
}
fn profile(socket: &UdpSocket, protocol: u8) -> Settings {
    Settings {
        endpoint: address(socket),
        protocol,
        drive: 32,
        attenuation_db: 17,
    }
}
fn metis(seq: u32) -> [u8; 1032] {
    let mut p = [0; 1032];
    p[..4].copy_from_slice(&[239, 254, 1, 6]);
    p[4..8].copy_from_slice(&seq.to_be_bytes());
    for (j, frame) in p[8..].as_chunks_mut::<512>().0.iter_mut().enumerate() {
        frame[..3].fill(127);
        for (i, row) in frame[8..].as_chunks_mut::<8>().0.iter_mut().enumerate() {
            let angle = std::f64::consts::TAU
                * ((seq as u64 * 126 + (j * 63 + i) as u64) % 48) as f64
                / 48.;
            for (bytes, value) in row
                .as_chunks_mut::<3>()
                .0
                .iter_mut()
                .zip([angle.cos(), angle.sin()])
            {
                bytes.copy_from_slice(&((value * 4194304.).round() as i32).to_be_bytes()[1..])
            }
            row[6..].fill(0xff);
        }
    }
    p
}
fn start(socket: &UdpSocket) -> SocketAddr {
    let peer = mock(socket, 2, 1);
    for seq in 0..3 {
        let (p, from) = recv(socket);
        assert_eq!(peer, from);
        assert_eq!(p.len(), 1032);
        assert_eq!(p[..8], [239, 254, 1, 2, 0, 0, 0, seq]);
        assert_eq!(p[11] & 1 | p[523] & 1, 0);
        match seq {
            0 => {
                assert_eq!(&p[11..16], &[0, 0, 0, 0, 0]);
                assert_eq!(&p[524..528], &14074000u32.to_be_bytes())
            }
            1 => {
                assert_eq!(p[11], 4);
                assert_eq!(&p[12..16], &14074000u32.to_be_bytes());
                assert_eq!(p[524], 0)
            }
            _ => assert_eq!(&p[11..16], &[20, 0, 0, 0, 49]),
        }
    }
    let (run, _) = recv(socket);
    assert_eq!(run.len(), 64);
    assert_eq!(&run[..4], &[239, 254, 4, 1]);
    peer
}
#[test]
fn hl2_tone_survives_usb_decode_and_retune_resets_epoch() {
    let socket = bind(0).unwrap();
    let source = profile(&socket, 1).source(48000, 14074000);
    let (queued, ready) = std::sync::mpsc::channel();
    let radio = thread::spawn(move || {
        let peer = start(&socket);
        for seq in 0..51 {
            socket.send_to(&metis(seq), peer).unwrap();
        }
        queued.send(()).unwrap();
        loop {
            let (packet, _) = recv(&socket);
            if packet[11] == 4 && packet[12..16] == 7074000u32.to_be_bytes() {
                break;
            }
        }
        // The first packet after 100 ms of settling is silent.
        for seq in 51..90 {
            socket.send_to(&metis(seq), peer).unwrap();
        }
        let mut silent = metis(90);
        for frame in silent[8..].as_chunks_mut::<512>().0 {
            frame[8..].fill(0);
        }
        socket.send_to(&silent, peer).unwrap();
        loop {
            let (packet, _) = recv(&socket);
            if packet.len() == 64 {
                assert_eq!(&packet[..4], &[239, 254, 4, 0]);
                break;
            }
        }
    });
    let cancel = Cancel::new();
    let mut rx = registry::open(source, &cancel).unwrap();
    let mut slice = UsbSlice::new(48000, 0).unwrap();
    let mut audio = vec![];
    for _ in 0..48 {
        let block = rx.read_block(&cancel).unwrap().unwrap();
        if let Some(out) = slice.push(&block).unwrap() {
            audio.extend(out.mono)
        }
    }
    assert!(audio.len() > 600);
    let power = |hz: f32| {
        audio
            .iter()
            .enumerate()
            .map(|(n, &v)| Complex32::from_polar(v, std::f32::consts::TAU * hz * n as f32 / 12000.))
            .sum::<Complex32>()
            .norm()
            / audio.len() as f32
    };
    assert!(power(1000.) > 0.15 && power(1000.) > 20. * power(1500.));
    ready.recv().unwrap();
    let change = rx.set_rx_center(7074000, &cancel).unwrap();
    assert_eq!(change.provenance, CentreProvenance::Requested);
    let first = rx.read_block(&cancel).unwrap().unwrap();
    assert_eq!(first.first_index, 0);
    assert!(first.samples.iter().all(|s| s.norm_sqr() == 0.0));
    assert_eq!(change.discarded_samples, (3 + 39) * 126);
    drop(rx);
    radio.join().unwrap();
}
#[test]
fn sequence_wrap_duplicate_loss_corrupt_frame_and_cancel() {
    let socket = bind(0).unwrap();
    let source = profile(&socket, 1).source(48000, 14074000);
    let radio = thread::spawn(move || {
        let peer = start(&socket);
        for seq in [u32::MAX, 0, 0, 3] {
            socket.send_to(&metis(seq), peer).unwrap();
        }
        let mut bad = metis(4);
        bad[520] = 0;
        socket.send_to(&bad, peer).unwrap();
    });
    let c = Cancel::new();
    let mut rx = open(source, &c).unwrap();
    for i in [0, 126] {
        assert_eq!(rx.read_block(&c).unwrap().unwrap().first_index, i)
    }
    assert!(matches!(
        rx.read_next(&c).unwrap(),
        ReadOutcome::Gap {
            missing_samples: Some(252),
            ..
        }
    ));
    assert_eq!(rx.read_block(&c).unwrap().unwrap().first_index, 0);
    assert!(rx.read_next(&c).is_err());
    c.cancel();
    assert!(matches!(rx.read_next(&c).unwrap(), ReadOutcome::End));
    radio.join().unwrap();
}
#[test]
fn hl2_requires_permit_and_encodes_stereo_tx_after_silent_audio() {
    let socket = bind(0).unwrap();
    let source = profile(&socket, 1).source(48000, 14074000);
    let radio = thread::spawn(move || {
        let peer = start(&socket);
        socket.send_to(&metis(0), peer).unwrap();
        let mut drive = false;
        loop {
            let (p, _) = recv(&socket);
            if p[523] == 19 && p[524] == 32 {
                drive = true
            }
            if p[20..24] == [128, 0, 64, 0] {
                assert_eq!(p[11] & 1, 1);
                assert_eq!(p[523] & 1, 1);
                assert_eq!(p[16..20], [0; 4]);
                assert!(drive);
                break;
            }
        }
        let (off, _) = recv(&socket);
        assert_eq!(off[11] & 1, 0);
        assert_eq!(off[523] & 1, 0);
    });
    let c = Cancel::new();
    let rx = open(source, &c).unwrap();
    let provider = rx.ptt_provider().unwrap();
    assert!(provider.acquire_iq(7074000).is_err());
    let (ptt, mut sink) = provider.acquire_iq(14074000).unwrap();
    let end = Instant::now() + Duration::from_secs(1);
    let permit = ptt.prepare_key().unwrap();
    ptt.release(end).unwrap();
    assert!(ptt.key(permit, end).is_err());
    let cancelled = Cancel::new();
    cancelled.cancel();
    assert!(
        ptt.key_with_cancel(ptt.prepare_key().unwrap(), end, &cancelled)
            .is_err()
    );
    let data = [Complex32::new(0.5, -1.)];
    assert!(sink.write_iq(&data, &c, end).is_err());
    ptt.key(ptt.prepare_key().unwrap(), end).unwrap();
    sink.write_iq(&data, &c, end).unwrap();
    sink.finish(&c, end).unwrap();
    ptt.release(end).unwrap();
    assert!(sink.write_iq(&data, &c, end).is_err());
    radio.join().unwrap();
}
#[test]
fn only_protocol_two_needs_room_for_the_ddc_port() {
    for (protocol, port, valid) in [
        (1, 0, false),
        (1, 65535, true),
        (2, 0, false),
        (2, 65524, true),
        (2, 65525, false),
        (2, 65535, false),
    ] {
        let source = Settings {
            endpoint: SocketAddrV4::new(std::net::Ipv4Addr::LOCALHOST, port),
            protocol,
            attenuation_db: 0,
            drive: 0,
        }
        .source(48000, 14074000);
        assert_eq!(
            registry::validate_driver(&source).is_ok(),
            valid,
            "protocol {protocol}, port {port}"
        );
    }
}

fn protocol_two_socket() -> UdpSocket {
    (0..16)
        .map(|_| bind(0).unwrap())
        .find(|socket| address(socket).port() <= u16::MAX - DDC0_PORT_OFFSET)
        .expect("loopback port with room for DDC0")
}

#[test]
fn saturn_ddc_duc_phase_and_mox() {
    let sockets = loop {
        let base = protocol_two_socket();
        let port = address(&base).port();
        if let Ok(others) = [1, 2, 3, 5, 11]
            .map(|i| bind(port + i))
            .into_iter()
            .collect::<std::io::Result<Vec<_>>>()
        {
            break (base, others);
        }
    };
    let source = profile(&sockets.0, 2).source(192000, 15360000);
    let radio = thread::spawn(move || {
        let (base, ports) = sockets;
        let peer = mock(&base, 2, 2);
        let (general, _) = recv(&base);
        assert_eq!(general[37..39], [8, 1]);
        let (ddc, _) = recv(&ports[0]);
        assert_eq!(ddc.len(), 1444);
        assert_eq!(ddc[7], 1);
        assert_eq!(ddc[17..23], [0, 0, 192, 0, 0, 24]);
        let (duc, _) = recv(&ports[1]);
        assert_eq!(duc[14..17], [0, 192, 24]);
        let (run, _) = recv(&ports[2]);
        assert_eq!(run[4], 1);
        assert_eq!(run[9..13], [32, 0, 0, 0]);
        assert_eq!(run[329..333], [32, 0, 0, 0]);
        assert_eq!(run[1443], 17);
        let mut iq = [0; 1444];
        iq[12..22].copy_from_slice(&[0, 24, 0, 238, 128, 0, 0, 127, 255, 255]);
        ports[4].send_to(&iq, peer).unwrap();
        let (key, _) = recv(&ports[2]);
        assert_eq!((key[4], key[345]), (3, 32));
        let (tx, _) = recv(&ports[3]);
        assert_eq!(tx.len(), 1444);
        assert_eq!(tx[..10], [0, 0, 0, 0, 192, 0, 0, 32, 0, 0]);
        assert!(tx[10..].iter().all(|&x| x == 0));
        let (off, _) = recv(&ports[2]);
        assert_eq!((off[4], off[345]), (1, 0));
        iq[13] = 16;
        ports[4].send_to(&iq, peer).unwrap();
    });
    let c = Cancel::new();
    let mut rx = open(source, &c).unwrap();
    let block = rx.read_block(&c).unwrap().unwrap();
    assert_eq!(block.samples.len(), 238);
    assert_eq!(block.samples[0], Complex32::new(-1., 1. - 1. / 8388608.));
    let (ptt, mut sink) = rx.ptt_provider().unwrap().acquire_iq(15360000).unwrap();
    let end = Instant::now() + Duration::from_secs(1);
    ptt.key(ptt.prepare_key().unwrap(), end).unwrap();
    sink.write_iq(&[Complex32::new(-0.5, 0.25)], &c, end)
        .unwrap();
    sink.finish(&c, end).unwrap();
    ptt.release(end).unwrap();
    assert!(rx.read_next(&c).is_err());
    radio.join().unwrap();
}
#[test]
fn busy_radio_and_bad_configuration_fail_closed() {
    for protocol in [1, 2] {
        let socket = protocol_two_socket();
        let s = profile(&socket, protocol);
        let responder = thread::spawn(move || mock(&socket, 3, protocol));
        assert!(
            open(s.source(48000, 14074000), &Cancel::new())
                .err()
                .unwrap()
                .to_string()
                .contains("already in use")
        );
        responder.join().unwrap();
        for rate in [48000, 96000, 192000, 384000] {
            registry::validate_driver(&s.source(rate, 14074000)).unwrap()
        }
        assert!(registry::validate_driver(&s.source(44100, 14074000)).is_err());
        assert!(
            registry::validate_driver(
                &Settings {
                    attenuation_db: 32,
                    ..s
                }
                .source(48000, 14074000)
            )
            .is_err()
        );
    }
}

#[test]
fn malformed_discovery_is_rejected_and_silent_radio_is_cancellable() {
    let socket = bind(0).unwrap();
    let source = profile(&socket, 1).source(48000, 14074000);
    let worker = thread::spawn(move || {
        let (_, peer) = recv(&socket);
        socket.send_to(&[239, 254, 2], peer).unwrap();
    });
    let err = open(source, &Cancel::new()).err().unwrap();
    assert!(err.to_string().contains("discovery"));
    worker.join().unwrap();

    let silent = protocol_two_socket();
    let cancel = Cancel::new();
    let interrupt = cancel.clone();
    let source = profile(&silent, 2).source(96000, 14074000);
    let worker = thread::spawn(move || {
        recv(&silent);
        interrupt.cancel()
    });
    assert!(open(source, &cancel).err().unwrap().is::<Cancelled>());
    worker.join().unwrap();
}

#[test]
fn receive_timeout_does_not_depend_on_unrelated_udp_traffic() {
    let radio = bind(0).unwrap();
    let other = bind(0).unwrap();
    let client = bind(0).unwrap();
    client
        .set_read_timeout(Some(Duration::from_millis(10)))
        .unwrap();
    other.send_to(&[0; 60], address(&client)).unwrap();
    let err = receive(
        &client,
        address(&radio),
        &mut [0; 60],
        &Cancel::new(),
        Instant::now() + Duration::from_millis(25),
    )
    .unwrap_err();
    assert!(err.to_string().contains("timed out"));
}

#[test]
fn hl2_udp_iq_decodes_morse_through_the_usb_slice() {
    // Independent 20 WPM keying, including inter-character and word spacing.
    let mut marks = vec![false; 8];
    for symbol in ["-.-.", "--.-", " ", "-", ".", "...", "-"] {
        if symbol == " " {
            marks.extend([false; 4]);
            continue;
        }
        for element in symbol.chars() {
            marks.extend(std::iter::repeat_n(
                true,
                if element == '-' { 3 } else { 1 },
            ));
            marks.push(false);
        }
        marks.extend([false; 2]);
    }
    marks.extend([false; 20]);
    let packets = marks.len() * 2880 / 126;
    let socket = bind(0).unwrap();
    let source = profile(&socket, 1).source(48000, 14074000);
    let radio = thread::spawn(move || {
        let peer = start(&socket);
        for seq in 0..packets {
            let mut p = metis(seq as u32);
            for (frame, chunk) in p[8..].as_chunks_mut::<512>().0.iter_mut().enumerate() {
                for (j, row) in chunk[8..].as_chunks_mut::<8>().0.iter_mut().enumerate() {
                    if !marks[(seq * 126 + frame * 63 + j) / 2880] {
                        row[..6].fill(0)
                    }
                }
            }
            socket.send_to(&p, peer).unwrap();
            // Flow-control the fixture using the 48 kHz EP2 return stream.
            let (reply, _) = recv(&socket);
            assert_eq!(reply[11] & 1, 0);
        }
    });
    let cancel = Cancel::new();
    let mut rx = open(source, &cancel).unwrap();
    let mut slice = UsbSlice::new(48000, 0).unwrap();
    let mut cw = crate::cw::CwDecoder::new(rx.info().start_utc);
    let mut text = String::new();
    for _ in 0..packets {
        let iq = rx.read_block(&cancel).unwrap().unwrap();
        if let Some(audio) = slice.push(&iq).unwrap() {
            for event in cw.push(audio).unwrap() {
                text.push_str(&event.text)
            }
        }
    }
    radio.join().unwrap();
    assert_eq!(text.trim(), "CQ TEST");
}
