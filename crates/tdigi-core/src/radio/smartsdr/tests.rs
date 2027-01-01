use super::*;
use num_complex::Complex32;
use std::{
    io::{BufRead, BufReader, Write},
    net::TcpListener,
    thread,
};

fn words(words: &[u32]) -> Vec<u8> {
    words.iter().flat_map(|n| n.to_be_bytes()).collect()
}

#[test]
fn discovery_uses_source_address_and_validates_class() {
    let mut data = words(&[0x38d00000, 0x800, 0x1c2d, 0x534cffff, 0, 0, 0]);
    data.extend(b"model=FLEX-8600 ip=10.0.0.1 port=4992\0");
    data.resize(data.len().next_multiple_of(4), 0);
    data[3] = (data.len() / 4) as u8;
    let addr = "127.0.0.1:1234".parse().unwrap();
    assert_eq!(
        advertisement(&data, addr),
        Some(("FLEX-8600".into(), "127.0.0.1:4992".parse().unwrap()))
    );
    data[15] = 0;
    assert!(advertisement(&data, addr).is_none());
}
#[test]
fn iq_little_endian_with_optional_timestamps_and_trailer() {
    for (header, extra) in [
        (0x180f0006, vec![]),
        (0x185f0009, vec![11, 22, 33]),
        (0x18cf0007, vec![12]),
    ] {
        let mut data = words(&[header, 0x20000002, 0x1c2d, 0x534c02e5]);
        data.extend(words(&extra));
        data.extend([0, 0, 0x80, 0x46, 0, 0, 0, 0xc6]);
        let p = vita::Packet::parse(&data).unwrap();
        assert_eq!((p.count, p.id), (15, 0x20000002));
        assert_eq!(
            p.samples(false, 96000).unwrap(),
            [Complex32::new(0.5, -0.25)]
        );
        assert!(p.samples(false, 48000).is_err());
        data[0] |= 4;
        data[3] += 1;
        data.extend([0xff; 4]);
        assert_eq!(vita::Packet::parse(&data).unwrap().payload.len(), 8);
    }
}
#[test]
fn rejects_bad_lengths_classes_and_nonfinite_samples() {
    let bytes = words(&[0x18d00009, 1, 0x1c2d, 0x534c03e3, 0, 0, 0, 0x7fc00000, 0]);
    for n in 0..bytes.len() {
        assert!(vita::Packet::parse(&bytes[..n]).is_err());
    }
    for index in [0, 10, 12] {
        let mut corrupt = bytes.clone();
        corrupt[index] ^= 0x10;
        assert!(vita::Packet::parse(&corrupt).is_err());
    }
    assert!(
        vita::Packet::parse(&bytes)
            .unwrap()
            .samples(true, 48000)
            .is_err()
    );
    let odd = words(&[0x18000005, 1, 0x1c2d, 0x534c03e3, 0]);
    assert!(
        vita::Packet::parse(&odd)
            .unwrap()
            .samples(true, 48000)
            .is_err()
    );
}
#[test]
fn tx_network_order_stereo_and_sequence_wrap() {
    let data = vita::encode(0x0400000a, 17, &[-0.5, 0.25]).unwrap();
    assert_eq!(
        data,
        words(&[
            0x18d1000b, 0x0400000a, 0x1c2d, 0x534c03e3, 0, 0, 0, 0xbf000000, 0xbf000000,
            0x3e800000, 0x3e800000
        ])
    );
    for v in [f32::NAN, 1.01, -1.1] {
        assert!(vita::encode(1, 0, &[v]).is_err());
    }
}

fn settings(address: SocketAddr, audio: bool) -> Settings {
    Settings {
        address,
        slice: 2,
        channel: 1,
        audio,
        mode: audio.then(|| "DIGU".into()),
        client_id: None,
    }
}

fn mock(tx: bool, wrong_dial: bool) -> (SocketAddr, thread::JoinHandle<Vec<String>>) {
    mock_with(tx, wrong_dial, |_| true)
}

fn mock_with(
    tx: bool,
    wrong_dial: bool,
    respond: impl FnMut(&str) -> bool + Send + 'static,
) -> (SocketAddr, thread::JoinHandle<Vec<String>>) {
    mock_radio(tx, wrong_dial, Some("READY"), None, "xit_on=0", respond)
}

fn mock_interlock(
    tx: bool,
    wrong_dial: bool,
    initial: Option<&'static str>,
    key_after: Option<&'static str>,
) -> (SocketAddr, thread::JoinHandle<Vec<String>>) {
    mock_radio(tx, wrong_dial, initial, key_after, "xit_on=0", |_| true)
}

fn mock_radio(
    tx: bool,
    wrong_dial: bool,
    initial: Option<&'static str>,
    key_after: Option<&'static str>,
    xit: &'static str,
    mut respond: impl FnMut(&str) -> bool + Send + 'static,
) -> (SocketAddr, thread::JoinHandle<Vec<String>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let worker = thread::spawn(move || {
        let (mut tcp, _) = listener.accept().unwrap();
        tcp.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        tcp.set_nodelay(true).unwrap();
        let udp = UdpSocket::bind("127.0.0.1:0").unwrap();
        let mut port = 0u16;
        let mut iq_started = false;
        let mut log = Vec::new();
        writeln!(tcp, "V1.4.0.0\r\nH0000ABCD\nR999|50000001|stale").unwrap();
        for line in BufReader::new(tcp.try_clone().unwrap()).lines() {
            let line = match line {
                // Cancellation can close a socket with part of the reply still unread.
                Err(e)
                    if matches!(
                        e.kind(),
                        std::io::ErrorKind::ConnectionReset | std::io::ErrorKind::ConnectionAborted
                    ) =>
                {
                    break;
                }
                line => line.unwrap(),
            };
            let (seq, cmd) = line.strip_prefix('C').unwrap().split_once('|').unwrap();
            log.push(cmd.to_owned());
            let mut reply = "";
            if let Some(p) = cmd.strip_prefix("client udpport ") {
                port = p.parse().unwrap();
            }
            match cmd {
                "client program TDIGI" => {
                    writeln!(tcp, "R{seq}|10000002|unknown").unwrap();
                    continue;
                }
                "sub slice all" => {
                    let freq = if tx { "14.074000" } else { "7.074000" };
                    write!(tcp, "S0|slice 2 RF_fre").unwrap();
                    writeln!(tcp,"quency={freq} mode=USB tx=1 dax=1 {xit}\r\nS0|slice 0 RF_frequency=3.573000 mode=LSB").unwrap();
                }
                "sub radio all" => {
                    if let Some(state) = initial {
                        writeln!(tcp, "S0|interlock state={state}").unwrap();
                    }
                }
                "slice set 2 dax=2" => writeln!(tcp, "S0|slice 2 dax=2").unwrap(),
                "slice set 2 mode=DIGU" => writeln!(tcp, "SABCD|slice 2 mode=DIGU").unwrap(),
                "slice tune 2 14.074000 autopan=0" => {
                    writeln!(tcp, "S0|slice 2 RF_frequency=14.074000").unwrap()
                }
                "sub pan all" => {
                    writeln!(tcp, "S0|display pan 0x40000001 center=14.074000 daxiq=1").unwrap()
                }
                "stream create type=dax_iq daxiq_channel=1" => {
                    writeln!(
                        tcp,
                        "S0|stream 0x20000009 type=dax_iq client_handle=0x1111 daxiq_channel=1"
                    )
                    .unwrap();
                    writeln!(tcp,"R{seq}|0|\nS0|stream 0x20000001 type=dax_iq client_handle=0xABCD daxiq_channel=1").unwrap();
                    continue;
                }
                "stream set 0x20000001 daxiq_rate=48" => {
                    iq_started = true;
                    for (id, seq, level) in [
                        (2, 5, 0.0_f32),
                        (0x20000001, 15, 0.5),
                        (0x20000001, 0, 0.5),
                        (0x20000001, 2, 0.25),
                        (0x20000001, 3, 0.125),
                        (0x20000001, 3, 0.125),
                        (0x20000001, 4, 0.75),
                        (0x20000001, 6, 0.25),
                    ] {
                        udp.send_to(
                            &words(&[
                                0x18d00009 | (seq << 16),
                                id,
                                0x1c2d,
                                0x534c02e4,
                                0,
                                0,
                                0,
                                (level * 32768.0).to_bits().swap_bytes(),
                                0x000000c6,
                            ]),
                            ("127.0.0.1", port),
                        )
                        .unwrap();
                    }
                }
                "ping" if iq_started => {
                    // Queue the change behind the last setup reply in the same read.
                    let pan = if wrong_dial { 1 } else { 2 };
                    let pair =
                        format!("R{seq}|0|\nS0|display pan 0x4000000{pan} center=7.074000\n");
                    tcp.write_all(pair.as_bytes()).unwrap();
                    continue;
                }
                "stream create type=dax_rx dax_channel=1"
                | "stream create type=dax_rx dax_channel=2" => {
                    reply = "04000002";
                    udp.send_to(
                        &words(&[
                            0x18d00009, 0x04000002, 0x1c2d, 0x534c03e3, 0, 0, 0, 0x3f000000,
                            0xbe800000,
                        ]),
                        ("127.0.0.1", port),
                    )
                    .unwrap();
                }
                "sub tx all" => {
                    let f = if wrong_dial { "7.074000" } else { "14.074000" };
                    writeln!(tcp, "S0|transmit freq={f} dax=1").unwrap();
                }
                "stream create type=dax_tx" => reply = "0x0400000A",
                "stream set 0x0400000A tx=1" => writeln!(tcp, "S0|stream 0x0400000A tx=1").unwrap(),
                "xmit 1" => writeln!(
                    tcp,
                    "S0|interlock state=PTT_REQUESTED\nS0|interlock state=TRANSMITTING"
                )
                .unwrap(),
                "xmit 0" => writeln!(tcp, "S0|interlock state=READY").unwrap(),
                "reject" => {
                    writeln!(tcp, "R{seq}|50000025|secret").unwrap();
                    continue;
                }
                "bad" => {
                    writeln!(tcp, "R{seq}|oops|").unwrap();
                    continue;
                }
                "stall" => {
                    thread::sleep(Duration::from_millis(120));
                    break;
                }
                "close" => break,
                _ => {}
            }
            if !respond(cmd) {
                continue;
            }
            let status = if key_after == Some(cmd) {
                "\nS0|interlock state=PTT_REQUESTED"
            } else {
                ""
            };
            if writeln!(tcp, "R{seq}|0|{reply}{status}").is_err() {
                break;
            }
        }
        log
    });
    (addr, worker)
}
#[test]
fn iq_filters_foreign_streams_and_resets_after_loss() {
    let (addr, worker) = mock(false, false);
    let cancel = Cancel::new();
    let mut rx = open(settings(addr, false).source(48000, 14074000), &cancel).unwrap();
    assert!(rx.ptt_provider().is_none());
    for index in 0..2 {
        let b = rx.read_block(&cancel).unwrap().unwrap();
        assert_eq!(b.first_index, index);
        assert_eq!(b.samples, [Complex32::new(0.5, -0.25)]);
    }
    assert!(matches!(
        rx.read_next(&cancel).unwrap(),
        ReadOutcome::Gap {
            missing_samples: None,
            ..
        }
    ));
    for (index, level) in [(0, 0.25), (1, 0.125)] {
        let block = rx.read_block(&cancel).unwrap().unwrap();
        assert_eq!(block.first_index, index);
        assert_eq!(block.samples, [Complex32::new(level, -0.25)]);
    }
    // A repeated sequence number must not replay the same samples.
    assert!(matches!(
        rx.read_next(&cancel).unwrap(),
        ReadOutcome::Gap { .. }
    ));
    let block = rx.read_block(&cancel).unwrap().unwrap();
    assert_eq!(block.first_index, 0);
    assert_eq!(block.samples, [Complex32::new(0.75, -0.25)]);
    assert!(matches!(
        rx.read_next(&cancel).unwrap(),
        ReadOutcome::Gap { .. }
    ));
    cancel.cancel();
    assert!(rx.read_block(&cancel).unwrap().is_none());
    drop(rx);
    assert_eq!(
        worker.join().unwrap().last().unwrap(),
        "stream remove 0x20000001"
    );
}
#[test]
fn check_pending_pan_changes_before_returning_iq() {
    let (addr, worker) = mock(false, true);
    let cancel = Cancel::new();
    let mut rx = open(settings(addr, false).source(48000, 14074000), &cancel).unwrap();
    let block = rx.read_block(&cancel);
    drop(rx);
    let log = worker.join().unwrap();
    assert!(log.iter().any(|c| c == "stream remove 0x20000001"));
    assert!(matches!(block, Err(err) if err.to_string() == DIAL));
}

#[test]
fn audio_tunes_selected_slice_and_downmixes() {
    let (addr, worker) = mock(false, false);
    let cancel = Cancel::new();
    let mut request = settings(addr, true);
    request.channel = 2;
    let mut rx = open(request.source(48000, 14074000), &cancel).unwrap();
    assert!(rx.is_audio() && rx.ptt_provider().is_some());
    assert_eq!(
        rx.read_block(&cancel).unwrap().unwrap().samples,
        [Complex32::new(0.125, 0.0)]
    );
    drop(rx);
    let log = worker.join().unwrap();
    for cmd in [
        "slice tune 2 14.074000 autopan=0",
        "slice set 2 mode=DIGU",
        "slice set 2 dax=2",
        "stream remove 0x04000002",
    ] {
        assert!(log.iter().any(|c| c == cmd));
    }
    assert!(!log.iter().any(|c| c.starts_with("xmit")));
}
#[test]
fn stop_during_setup_skips_later_tuning_and_removes_allocated_streams() {
    for (audio, command) in [
        (true, "slice set 2 mode=DIGU"),
        (false, "stream set 0x20000001 daxiq_rate=48"),
    ] {
        let stop = Cancel::new();
        let peer = stop.clone();
        let (addr, worker) = mock_with(false, false, move |cmd| {
            if cmd == command {
                peer.cancel();
            }
            true
        });
        let error = open(settings(addr, audio).source(48000, 14074000), &stop).err();
        let log = worker.join().unwrap();
        let index = log.iter().position(|cmd| cmd == command).unwrap();
        let later = &log[index + 1..];
        if audio {
            assert!(later.is_empty(), "{log:?}");
        } else {
            assert_eq!(later, ["stream remove 0x20000001"]);
        }
        assert!(error.is_some_and(|err| err.is::<Cancelled>()));
    }
}

#[test]
fn stop_interrupts_a_stalled_setup_reply() {
    let stop = Cancel::new();
    let peer = stop.clone();
    let (addr, worker) = mock_with(false, false, move |cmd| {
        if cmd.starts_with("client udpport ") {
            peer.cancel();
            return false;
        }
        true
    });
    let result = open(settings(addr, false).source(48000, 14074000), &stop);
    assert!(matches!(result, Err(ref err) if err.is::<Cancelled>()));
    worker.join().unwrap();
}

#[test]
fn audio_checks_the_interlock_before_each_slice_change() {
    let mode = "slice set 2 mode=DIGU";
    let dial = "slice tune 2 14.074000 autopan=0";
    for (initial, key_after, expected) in [
        (None, None, vec![]),
        (Some("TRANSMITTING"), None, vec![]),
        (Some("READY"), Some(mode), vec![mode]),
        (Some("NOT_READY"), Some(dial), vec![mode, dial]),
    ] {
        let (addr, worker) = mock_interlock(false, false, initial, key_after);
        let mut request = settings(addr, true);
        request.channel = 2;
        let error = open(request.source(48000, 14074000), &Cancel::new())
            .err()
            .unwrap();
        assert!(error.to_string().contains("interlock"), "{error}");
        let log = worker.join().unwrap();
        let changes: Vec<_> = log
            .iter()
            .map(String::as_str)
            .filter(|cmd| cmd.starts_with("slice "))
            .collect();
        assert_eq!(changes, expected);
        assert!(
            !log.iter()
                .any(|cmd| cmd.starts_with("stream create") || cmd.starts_with("xmit"))
        );
    }
}

#[test]
fn audio_leaves_an_already_matching_slice_alone() {
    let (addr, worker) = mock_interlock(false, false, None, None);
    let mut request = settings(addr, true);
    request.mode = Some("USB".into());
    drop(open(request.source(48000, 7074000), &Cancel::new()).unwrap());
    let log = worker.join().unwrap();
    assert!(!log.iter().any(|cmd| cmd.starts_with("slice ")));
}

#[test]
fn rejects_mismatched_pan_and_cleans_up() {
    let (addr, worker) = mock(false, false);
    assert!(open(settings(addr, false).source(48000, 7074000), &Cancel::new()).is_err());
    assert_eq!(
        worker.join().unwrap().last().unwrap(),
        "stream remove 0x20000001"
    );
}
#[test]
fn cat_handles_rejection_malformed_response_timeout_and_disconnect() {
    for cmd in ["reject", "bad", "stall", "close"] {
        let (addr, worker) = mock(false, false);
        let mut c = Control::connect(addr, 2, None).unwrap();
        let id = ReceiverId("2".into());
        assert_eq!(c.receiver_state(&id).unwrap().frequency_hz, 7074000);
        assert!(
            c.set_receiver_frequency(&ReceiverId("1".into()), 14074000)
                .is_err()
        );
        let err = c
            .until(cmd, Instant::now() + Duration::from_millis(60))
            .unwrap_err()
            .to_string();
        assert!(!err.contains("secret"));
        if cmd == "reject" {
            assert!(err.contains("50000025"));
        }
        if cmd == "stall" {
            assert!(err.contains("timed out"));
        }
        drop(c);
        worker.join().unwrap();
    }
}
// Keep real loopback I/O without charging CI scheduling pauses to the 25 ms audio budget.
fn audio_clock(step: Duration) -> impl Fn() -> Instant {
    let now = std::cell::Cell::new(Instant::now());
    move || now.replace(now.get() + step)
}

#[test]
fn keyed_audio_reaches_udp_and_release_invalidates_permit() {
    let udp = UdpSocket::bind("127.0.0.1:4991").unwrap();
    udp.set_read_timeout(Some(Duration::from_secs(1))).unwrap();
    let (addr, worker) = mock(true, false);
    let samples = [0.25; 64];
    let mut radio = tx::Provider(settings(addr, true), 14074000)
        .acquire_audio_with_clock(14074000, &samples, audio_clock(Duration::from_millis(3)))
        .unwrap();
    let end = Instant::now() + Duration::from_secs(1);
    let permit = radio.ptt.prepare_key().unwrap();
    assert!(
        radio
            .audio
            .write_audio(&samples, &Cancel::new(), end)
            .is_err()
    );
    let controller =
        crate::transmit::controller::Controller::new(radio.ptt.clone(), Duration::from_secs(3))
            .unwrap();
    let mut profile = crate::settings::Settings::default();
    profile.transmit.enabled = true;
    profile.station.call = "K0EDL".into();
    controller.enable(&profile).unwrap();
    controller
        .transmit(
            radio.audio.as_mut(),
            &samples,
            Instant::now() + Duration::from_millis(200),
        )
        .unwrap();
    assert!(radio.ptt.prepare_key().is_err());
    drop(controller);
    let mut data = [0; 1500];
    for i in 0..2 {
        assert_eq!(udp.recv(&mut data).unwrap(), 1052);
        assert_eq!(&data[..8], &[0x18, 0xd0 + i, 1, 7, 4, 0, 0, 10]);
        assert_eq!(&data[28..32], &data[32..36]);
        assert!(f32::from_be_bytes(data[540..544].try_into().unwrap()) > 0.2);
    }
    radio.ptt.release(end).unwrap();
    assert!(radio.ptt.key(permit, end).is_err());
    radio.audio.abort(end).unwrap();
    drop(radio);
    let log = worker.join().unwrap();
    assert_eq!(
        log.iter()
            .filter(|s| s.starts_with("xmit"))
            .collect::<Vec<_>>(),
        ["xmit 1", "xmit 0"]
    );
}
#[test]
fn late_audio_is_rejected_even_with_time_left_before_the_deadline() {
    let (addr, worker) = mock(true, false);
    let samples = [0.25; 32];
    let mut radio = tx::Provider(settings(addr, true), 14074000)
        .acquire_audio_with_clock(14074000, &samples, audio_clock(Duration::from_millis(26)))
        .unwrap();
    let end = Instant::now() + Duration::from_secs(1);
    radio
        .ptt
        .key(radio.ptt.prepare_key().unwrap(), end)
        .unwrap();
    let error = radio
        .audio
        .write_audio(&samples, &Cancel::new(), end)
        .unwrap_err();
    assert!(error.to_string().contains("late"));
    radio.audio.abort(end).unwrap();
    drop(radio);
    worker.join().unwrap();
}
#[test]
fn capture_loss_during_preflight_cannot_key() {
    let cancel = Cancel::new();
    let loss = cancel.clone();
    let (addr, worker) = mock_with(true, false, move |cmd| {
        if cmd == "ping" {
            loss.cancel();
        }
        true
    });
    let radio = tx::Provider(settings(addr, true), 14074000)
        .acquire_audio(14074000, &[0.25; 32])
        .unwrap();
    assert!(!cancel.is_cancelled());
    assert!(
        radio
            .ptt
            .key_with_cancel(
                radio.ptt.prepare_key().unwrap(),
                Instant::now() + Duration::from_secs(2),
                &cancel
            )
            .is_err()
    );
    assert!(cancel.is_cancelled());
    drop(radio);
    assert!(!worker.join().unwrap().iter().any(|s| s.starts_with("xmit")));
}

#[test]
fn missing_active_or_invalid_xit_cannot_key() {
    for xit in ["", "xit_on=1", "xit_on=?"] {
        let (addr, worker) = mock_radio(true, false, Some("READY"), None, xit, |_| true);
        let radio = tx::Provider(settings(addr, true), 14074000)
            .acquire_audio(14074000, &[0.25; 32])
            .unwrap();
        assert!(
            radio
                .ptt
                .key(
                    radio.ptt.prepare_key().unwrap(),
                    Instant::now() + Duration::from_secs(2)
                )
                .is_err()
        );
        drop(radio);
        assert!(!worker.join().unwrap().iter().any(|s| s.starts_with("xmit")));
    }
}

#[test]
fn wrong_tx_frequency_cannot_key() {
    let (addr, worker) = mock(true, true);
    let radio = tx::Provider(settings(addr, true), 14074000)
        .acquire_audio(14074000, &[0.0; 32])
        .unwrap();
    assert!(
        radio
            .ptt
            .key(
                radio.ptt.prepare_key().unwrap(),
                Instant::now() + Duration::from_secs(1)
            )
            .is_err()
    );
    drop(radio);
    assert!(!worker.join().unwrap().iter().any(|s| s.starts_with("xmit")));
}
#[test]
fn invalid_settings_fail_before_connect() {
    let mut s = settings("127.0.0.1:4992".parse().unwrap(), true);
    assert!(validate(&s.clone().source(24000, 14074000)).is_err());
    s.client_id = Some("abc\nxmit 1".into());
    assert!(validate(&s.source(48000, 14074000)).is_err());
}
