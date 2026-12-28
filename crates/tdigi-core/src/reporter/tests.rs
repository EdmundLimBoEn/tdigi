use super::*;
use crate::session::RfContext;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

const BASE: u32 = 1_700_000_000;
const GOLDEN: &[u8] = include_bytes!("../../tests/fixtures/pskreporter/templates.bin");
const DATA_ONLY: &[u8] = include_bytes!("../../tests/fixtures/pskreporter/data-only.bin");

fn receiver() -> Receiver {
    Receiver {
        call: "N1DQ".into(),
        grid: "FN42hn".into(),
        antenna: "dipole".into(),
    }
}

fn spot(call: &str) -> Spot {
    Spot {
        call: call.into(),
        grid: "FN31".into(),
        frequency_hz: 14_075_350,
        snr_db: -13,
        mode: Mode::Ft8,
        utc: BASE,
    }
}

fn decode(msg: &str, time: u32) -> Decode {
    Decode {
        lower_sideband: false,
        slot_utc: time::OffsetDateTime::from_unix_timestamp(i64::from(time)).unwrap(),
        snr_db: -13,
        dt_s: -0.25,
        df_hz: 1350,
        mode: Mode::Ft8,
        message: msg.into(),
        slice: "ft8".into(),
        dial_hz: 14_074_000,
        low_confidence: false,
        off_air: None,
        provenance: Provenance::Live,
        js8: None,
    }
}

fn slice(epoch: u64, mode: Mode, dial: i64) -> SessionEvent {
    SessionEvent::SliceState(SliceState {
        slice: mode.to_string().to_lowercase(),
        mode,
        phase: SlicePhase::Capturing,
        receiver_id: "r1".into(),
        session_id: 42,
        rf_epoch: epoch,
        dial_hz: dial,
        offset_hz: Some(24_000),
    })
}

fn event(epoch: u64, record: Decode) -> SessionEvent {
    SessionEvent::DecodeInEpoch {
        context: RfContext {
            receiver_id: "r1".into(),
            session_id: 42,
            rf_epoch: epoch,
            slice_id: record.slice.clone(),
        },
        record: ReceiveRecord::Digital(record),
    }
}

fn socket() -> UdpSocket {
    let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
    socket
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    socket
}

fn fake_reporter(resolve: Box<Resolve>, limit: usize) -> (Reporter, Arc<AtomicU64>) {
    fake_reporter_with_sender(resolve, limit, Box::new(UdpSocket::send))
}

fn fake_reporter_with_sender(
    resolve: Box<Resolve>,
    limit: usize,
    sender: Box<SendDatagram>,
) -> (Reporter, Arc<AtomicU64>) {
    let clock = Arc::new(AtomicU64::new(0));
    let seconds = clock.clone();
    let clock_fn = Box::new(move || {
        let t = seconds.load(Ordering::Relaxed);
        (Duration::from_secs(t), Some(BASE + t as u32))
    });
    let reporter = Reporter::with_sender(clock_fn, resolve, sender, MIN_INTERVAL, limit, false);
    reporter.set_session_live(true);
    (reporter, clock)
}

fn advance(reporter: &Reporter, clock: &AtomicU64, sec: u64) {
    let _state = reporter.shared().state.lock().unwrap();
    clock.store(sec, Ordering::Relaxed);
    reporter.shared().changed.notify_one();
}

fn wait(reporter: &Reporter, check: impl Fn(&ReporterStatus) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline {
        if check(&reporter.status()) {
            return;
        }
        thread::sleep(Duration::from_millis(5));
    }
    panic!("status condition failed: {:?}", reporter.status());
}

fn receive(socket: &UdpSocket) -> (Vec<u8>, SocketAddr) {
    let mut bytes = [0u8; 1000];
    let (count, source) = socket.recv_from(&mut bytes).unwrap();
    (bytes[..count].to_vec(), source)
}

fn has_templates(bytes: &[u8]) -> bool {
    bytes[16..18] == [0, 2]
}
fn sequence(bytes: &[u8]) -> u32 {
    u32::from_be_bytes(bytes[8..12].try_into().unwrap())
}
fn domain(bytes: &[u8]) -> u32 {
    u32::from_be_bytes(bytes[12..16].try_into().unwrap())
}

#[test]
fn captured_ws_bytes_match_exactly() {
    let s = spot("W1AW");
    let (packet, n) = wire::encode(&receiver(), [&s], BASE + 300, 0, 0x10203040, true).unwrap();
    assert_eq!(n, 1);
    assert_eq!(packet, GOLDEN);
    let (packet, n) = wire::encode(&receiver(), [&s], BASE + 300, 1, 0x10203040, false).unwrap();
    assert_eq!(n, 1);
    assert_eq!(packet, DATA_ONLY);
}

#[test]
fn wire_field_extremes_and_packet_size() {
    let metadata = Receiver {
        antenna: "é".repeat(64),
        ..receiver()
    };
    let records: Vec<_> = (0..100)
        .map(|i| Spot {
            call: format!("K{i}ABC"),
            grid: String::new(),
            frequency_hz: (1 << 40) - 1,
            snr_db: if i % 2 == 0 { -128 } else { 127 },
            ..spot("W1AW")
        })
        .collect();
    let (packet, n) = wire::encode(&metadata, &records, BASE + 300, u32::MAX, 0, true).unwrap();
    assert!((900..=952).contains(&packet.len()));
    assert!(n > 1 && n < records.len());
    assert_eq!(packet.len() % 4, 0);
    assert_eq!(
        u16::from_be_bytes(packet[2..4].try_into().unwrap()) as usize,
        packet.len()
    );
    assert!(packet.windows(5).any(|w| w == [255; 5]));
    assert!(
        wire::encode(
            &metadata,
            [&Spot {
                frequency_hz: 1 << 40,
                ..spot("W1AW")
            }],
            BASE,
            0,
            0,
            true
        )
        .is_err()
    );
    assert!(
        wire::encode(
            &Receiver {
                antenna: "é".repeat(65),
                ..receiver()
            },
            [&spot("W1AW")],
            BASE,
            0,
            0,
            true
        )
        .is_err()
    );
}

#[test]
fn short_free_text_never_becomes_a_live_spot() {
    let listener = socket();
    let address = listener.local_addr().unwrap();
    let (reporter, clock) = fake_reporter(Box::new(move || Ok(vec![address])), QUEUE_LIMIT);
    reporter.configure(Some(receiver())).unwrap();
    reporter.set_session_live(true);
    for (mode, message) in [
        (Mode::Ft8, "W1AW QSY2M 73"),
        (Mode::Ft4, "W1AW QRP5W 73"),
        (Mode::Ft4, "CQ DX FN42AA"),
        (Mode::Ft8, "QSY2M W1AW 73"),
        (Mode::Ft8, "CQ Q1A"),
        (Mode::Ft4, "CQ DX 3DA0A"),
        (Mode::Ft8, "CQ GB22GD"),
        (Mode::Ft4, "CQ DX A61AA"),
    ] {
        let mut record = decode(message, BASE);
        record.mode = mode;
        record.slice = mode.to_string().to_lowercase();
        record.dial_hz = if mode == Mode::Ft8 {
            14_074_000
        } else {
            14_080_000
        };
        reporter.on_event(&slice(0, mode, record.dial_hz));
        reporter.on_event(&event(0, record));
    }
    advance(&reporter, &clock, 300);
    let (packet, _) = receive(&listener);
    for call in ["GB22GD", "A61AA"] {
        assert!(
            packet.windows(call.len()).any(|s| s == call.as_bytes()),
            "{call}"
        );
    }
    for fragment in ["QSY2M", "QRP5W", "FN42AA", "W1AW", "Q1A", "3DA0A"] {
        assert!(
            !packet
                .windows(fragment.len())
                .any(|s| s == fragment.as_bytes()),
            "{fragment}"
        );
    }
    wait(&reporter, |s| s.sent == 2 && s.queued == 0);
}

#[test]
fn worker_loopback_capture() {
    let listener = socket();
    let address = listener.local_addr().unwrap();
    let (reporter, clock) = fake_reporter(Box::new(move || Ok(vec![address])), QUEUE_LIMIT);
    assert_eq!(reporter.status(), ReporterStatus::default());
    reporter.configure(Some(receiver())).unwrap();
    reporter.on_event(&slice(0, Mode::Ft8, 14_074_000));
    let mut first_domain = None;
    let mut first_source = None;
    for (i, call) in ["W1AW", "W2ABC", "W3ABC", "W4ABC"].into_iter().enumerate() {
        let current = i as u64 * 300;
        let message = format!("CQ {call} FN31");
        reporter.on_event(&event(0, decode(&message, BASE + current as u32)));
        assert_eq!(reporter.status().queued, 1);
        advance(&reporter, &clock, current + 299);
        assert_eq!(reporter.status().sent, i as u64);
        advance(&reporter, &clock, current + 300);
        let (packet, source) = receive(&listener);
        wait(&reporter, |s| s.sent == i as u64 + 1);
        assert_eq!(sequence(&packet), i as u32);
        assert_eq!(has_templates(&packet), i < 3);
        // Keep the exact wire datagrams for the independent parser in CI.
        if let Some(out) = std::env::var_os("TDIGI_PSK_CAPTURE_DIR") {
            std::fs::create_dir_all(&out).unwrap();
            std::fs::write(
                std::path::Path::new(&out).join(format!("worker-{i}.bin")),
                &packet,
            )
            .unwrap();
        }
        if i == 0 {
            assert_eq!(packet[..12], GOLDEN[..12]);
            assert_eq!(packet[16..], GOLDEN[16..]);
        }
        assert_eq!(reporter.status().datagrams, i as u64 + 1);
        if i == 0 {
            first_domain = Some(domain(&packet));
            first_source = Some(source);
        } else {
            assert_eq!(domain(&packet), first_domain.unwrap());
            assert_eq!(source, first_source.unwrap());
        }
    }
    assert_eq!(reporter.status().queued, 0);
    reporter.configure(None).unwrap();
    assert!(!reporter.status().enabled);
}

#[test]
fn configuring_a_receiver_does_not_start_a_live_session() {
    let listener = socket();
    let address = listener.local_addr().unwrap();
    let reporter = Reporter::new(
        Box::new(|| (Duration::ZERO, Some(BASE))),
        Box::new(move || Ok(vec![address])),
        MIN_INTERVAL,
        2,
        false,
    );
    reporter.configure(Some(receiver())).unwrap();
    let capture = slice(0, Mode::Ft8, 14_074_000);
    let record = event(0, decode("CQ W1AW FN31", BASE));
    reporter.on_event(&capture);
    reporter.on_event(&record);
    assert_eq!(reporter.status().queued, 0);
    reporter.set_session_live(true);
    assert!(!reporter.status().eligible);
    reporter.on_event(&record);
    assert_eq!(reporter.status().queued, 0);
    reporter.on_event(&capture);
    reporter.on_event(&record);
    assert_eq!(reporter.status().queued, 1);
}

#[test]
fn session_boundaries_reject_late_events_but_preserve_pending_spots() {
    let listener = socket();
    let address = listener.local_addr().unwrap();
    let (reporter, clock) = fake_reporter(Box::new(move || Ok(vec![address])), QUEUE_LIMIT);

    // Opt in after the live slice has already started.
    reporter.on_event(&slice(1, Mode::Ft8, 14_074_000));
    reporter.configure(Some(receiver())).unwrap();
    reporter.on_event(&event(1, decode("CQ W1AW FN31", BASE)));
    reporter.set_session_live(false);
    reporter.on_event(&event(1, decode("CQ W2ABC FN31", BASE)));
    reporter.set_session_live(true);
    reporter.on_event(&event(1, decode("CQ W3ABC FN31", BASE)));

    reporter.clear_session();
    reporter.on_event_parsed(&slice(2, Mode::Ft8, 14_074_000), None);
    let late = decode("CQ W4ABC FN31", BASE);
    let parsed = parse_message(&late.message);
    reporter.on_event_parsed(&event(2, late), parsed.as_ref());
    reporter.set_session_live(true);
    reporter.on_event(&event(2, decode("CQ K1ABC FN42", BASE)));

    // Reusing the same identifiers with a fresh epoch must work.
    let SessionEvent::SliceState(mut state) = slice(0, Mode::Ft8, 14_074_000) else {
        unreachable!()
    };
    reporter.on_event(&SessionEvent::SliceState(state.clone()));
    assert!(reporter.status().eligible);
    // A decoder can finish its last captured slot while the controller drains workers.
    state.phase = SlicePhase::CaptureEnded;
    reporter.on_event(&SessionEvent::SliceState(state));
    assert!(!reporter.status().eligible);
    reporter.on_event(&event(0, decode("CQ W5ABC FN31", BASE)));
    reporter.clear_session();
    reporter.on_event(&event(0, decode("CQ W6ABC FN31", BASE)));
    advance(&reporter, &clock, 300);
    let (packet, _) = receive(&listener);
    let (expected, _) = wire::encode(
        &receiver(),
        [&spot("W1AW"), &spot("W5ABC")],
        BASE + 300,
        0,
        domain(&packet),
        true,
    )
    .unwrap();
    assert_eq!(packet, expected);
    assert_eq!(reporter.status().sent, 2);
    assert_eq!(reporter.status().queued, 0);
}

#[test]
fn partial_tail_holds_after_overflow_and_first_three_packets_have_templates() {
    let listener = socket();
    let address = listener.local_addr().unwrap();
    let (reporter, clock) = fake_reporter(Box::new(move || Ok(vec![address])), QUEUE_LIMIT);
    reporter.configure(Some(receiver())).unwrap();
    reporter.on_event(&slice(0, Mode::Ft8, 14_074_000));
    // Each incremental admission can flush only when the next record would
    // overflow. 150 records require multiple full datagrams.
    for i in 0..150 {
        reporter.on_event(&event(0, decode(&format!("CQ K{i}ABC FN31"), BASE)));
    }
    wait(&reporter, |s| s.datagrams == 4);
    let mut first_domain = None;
    let mut first_port = None;
    let initial = reporter.status().datagrams;
    for i in 0..initial {
        let (packet, source) = receive(&listener);
        assert!(packet.len() <= wire::BUDGET);
        assert!(packet.len() > 900);
        assert_eq!(has_templates(&packet), i < 3);
        match (first_domain, first_port) {
            (Some(d), Some(p)) => {
                assert_eq!(domain(&packet), d);
                assert_eq!(source.port(), p);
            }
            _ => {
                first_domain = Some(domain(&packet));
                first_port = Some(source.port());
            }
        }
        assert_eq!(sequence(&packet), [0, 29, 58, 87][i as usize]);
    }
    let before = reporter.status();
    assert_eq!(before.queued, 31);
    assert_eq!(before.sent, 119);
    advance(&reporter, &clock, 299);
    assert_eq!(reporter.status().datagrams, before.datagrams);
    advance(&reporter, &clock, 300);
    wait(&reporter, |s| s.sent == 150);
    let (tail, source) = receive(&listener);
    assert_eq!(source.port(), first_port.unwrap());
    assert_eq!(domain(&tail), first_domain.unwrap());
    assert_eq!(sequence(&tail), before.sent as u32);
    assert!(!has_templates(&tail));
    assert_eq!(reporter.status().queued, 0);
    advance(&reporter, &clock, 3900);
    reporter.on_event(&event(0, decode("CQ W1AW FN31", BASE + 3900)));
    let (next, _) = receive(&listener);
    assert!(has_templates(&next));
    assert_eq!(sequence(&next), 150);
}

#[test]
fn rate_limit_and_dedupe_from_successful_send() {
    let mut state = State::default();
    let one = spot("W1AW");
    state.admit(one.clone(), Duration::ZERO, QUEUE_LIMIT);
    state.admit(one.clone(), Duration::ZERO, QUEUE_LIMIT);
    assert_eq!(state.status.deduplicated, 1);
    state.accepted(1, Duration::from_secs(300), BASE + 300, MIN_INTERVAL);
    let changed_mode = Spot {
        mode: Mode::Ft4,
        ..one.clone()
    };
    state.admit(changed_mode.clone(), Duration::from_secs(599), QUEUE_LIMIT);
    assert_eq!(state.status.queued, 0);
    state.admit(changed_mode.clone(), Duration::from_secs(600), QUEUE_LIMIT);
    assert_eq!(state.status.queued, 1);
    state.accepted(1, Duration::from_secs(601), BASE + 601, MIN_INTERVAL);
    let jitter = Spot {
        frequency_hz: 14_075_490,
        snr_db: -11,
        ..changed_mode.clone()
    };
    state.admit(jitter.clone(), Duration::from_secs(4200), QUEUE_LIMIT);
    assert_eq!(state.status.queued, 0);
    state.admit(jitter, Duration::from_secs(4201), QUEUE_LIMIT);
    assert_eq!(state.status.queued, 1);
    state.accepted(1, Duration::from_secs(4201), BASE + 4201, MIN_INTERVAL);
    state.admit(
        Spot {
            frequency_hz: 7_075_350,
            ..changed_mode
        },
        Duration::from_secs(4501),
        QUEUE_LIMIT,
    );
    assert_eq!(state.status.queued, 1);
}

#[test]
fn gate_replay_low_confidence_wrong_context_self_and_queue_bound() {
    let resolutions = Arc::new(AtomicU32::new(0));
    let count = resolutions.clone();
    let (reporter, _clock) = fake_reporter(
        Box::new(move || {
            count.fetch_add(1, Ordering::Relaxed);
            Err(io::Error::other("unexpected DNS"))
        }),
        2,
    );
    reporter.on_event(&slice(0, Mode::Ft8, 14_074_000));
    reporter.on_event(&event(0, decode("CQ W1AW FN31", BASE)));
    assert_eq!(reporter.status().queued, 0);
    assert!(
        reporter
            .configure(Some(Receiver {
                grid: "".into(),
                ..receiver()
            }))
            .is_err()
    );
    assert!(
        reporter
            .configure(Some(Receiver {
                call: "".into(),
                ..receiver()
            }))
            .is_err()
    );
    reporter.configure(Some(receiver())).unwrap();
    reporter.on_event(&event(
        0,
        Decode {
            provenance: Provenance::Replay,
            ..decode("CQ W1AW FN31", BASE)
        },
    ));
    reporter.on_event(&event(
        0,
        Decode {
            low_confidence: true,
            ..decode("CQ W1AW FN31", BASE)
        },
    ));
    reporter.on_event(&event(
        0,
        Decode {
            off_air: Some(true),
            ..decode("CQ W1AW FN31", BASE)
        },
    ));
    reporter.on_event(&event(0, decode("CQ N1DQ FN42", BASE)));
    reporter.on_event(&event(0, decode("CQ N1DQ/P FN42", BASE)));
    reporter.on_event(&event(0, decode("W1AW N1DQ -13", BASE)));
    reporter.on_event(&event(0, decode("CQ W1AW RR73", BASE)));
    reporter.on_event(&event(
        0,
        Decode {
            snr_db: 128,
            ..decode("CQ W1AW FN31", BASE)
        },
    ));
    reporter.on_event(&event(
        0,
        Decode {
            dial_hz: 14_074_001,
            ..decode("CQ W1AW FN31", BASE)
        },
    ));
    reporter.on_event(&event(0, decode("CQ W1AW FN31", BASE + 16)));
    reporter.on_event(&slice(1, Mode::Ft8, 14_074_000));
    reporter.on_event(&event(0, decode("CQ W1AW FN31", BASE)));
    assert_eq!(reporter.status().queued, 0);
    reporter.on_event(&event(1, decode("N1DQ W1AW RR73", BASE)));
    reporter.on_event(&slice(1, Mode::Ft4, 14_080_000));
    reporter.on_event(&event(
        1,
        Decode {
            mode: Mode::Ft4,
            dial_hz: 14_080_000,
            slice: "ft4".into(),
            ..decode("CQ W1AW FN31", BASE)
        },
    ));
    reporter.on_event(&event(1, decode("CQ W2ABC FN31", BASE)));
    reporter.on_event(&event(1, decode("CQ W3ABC FN31", BASE)));
    let status = reporter.status();
    assert_eq!(status.queued, 2);
    assert_eq!(status.deduplicated, 1);
    assert_eq!(status.dropped, 1);
    assert_eq!(resolutions.load(Ordering::Relaxed), 0);
    reporter.configure(None).unwrap();
    assert_eq!(reporter.status().queued, 0);
    assert_eq!(reporter.status().dropped, 3);
    assert_eq!(resolutions.load(Ordering::Relaxed), 0);
}

#[test]
fn dns_error_retry_and_expiry() {
    let listener = socket();
    let address = listener.local_addr().unwrap();
    let resolutions = Arc::new(AtomicU32::new(0));
    let count = resolutions.clone();
    let (reporter, clock) = fake_reporter(
        Box::new(move || {
            if count.fetch_add(1, Ordering::Relaxed) == 0 {
                Err(io::Error::other("injected NXDOMAIN"))
            } else {
                Ok(vec![address])
            }
        }),
        2,
    );
    reporter.configure(Some(receiver())).unwrap();
    reporter.on_event(&slice(0, Mode::Ft8, 14_074_000));
    reporter.on_event(&event(0, decode("CQ W1AW FN31", BASE)));
    advance(&reporter, &clock, 300);
    wait(&reporter, |s| {
        s.last_error.as_deref() == Some("injected NXDOMAIN")
    });
    let failed = reporter.status();
    assert_eq!(failed.queued, 1);
    assert_eq!(failed.sent, 0);
    assert_eq!(failed.datagrams, 0);
    advance(&reporter, &clock, 301);
    assert_eq!(resolutions.load(Ordering::Relaxed), 1);
    advance(&reporter, &clock, 330);
    let (packet, _) = receive(&listener);
    assert_eq!(sequence(&packet), 0);
    assert!(has_templates(&packet));
    wait(&reporter, |s| s.sent == 1);
    reporter.on_event(&event(0, decode("CQ W2ABC FN31", BASE + 330)));
    advance(&reporter, &clock, 1230);
    wait(&reporter, |s| s.expired == 1);
    assert_eq!(reporter.status().queued, 0);
    assert_eq!(reporter.status().sent, 1);
}

#[test]
fn re_enabling_does_not_send_spots_pending_at_revocation() {
    let listener = socket();
    let address = listener.local_addr().unwrap();
    let (reporter, clock) = fake_reporter(Box::new(move || Ok(vec![address])), QUEUE_LIMIT);
    reporter.configure(Some(receiver())).unwrap();
    reporter.set_session_live(true);
    reporter.on_event(&slice(0, Mode::Ft8, 14_074_000));
    reporter.on_event(&event(0, decode("CQ W1AW FN31", BASE)));
    assert_eq!(reporter.status().queued, 1);
    advance(&reporter, &clock, 299);
    reporter.configure(None).unwrap();
    assert_eq!(reporter.status().dropped, 1);
    assert_eq!(reporter.status().queued, 0);

    reporter.configure(Some(receiver())).unwrap();
    reporter.on_event(&event(0, decode("CQ K2ABC FN31", BASE + 299)));
    advance(&reporter, &clock, 599);
    let (packet, _) = receive(&listener);
    assert!(packet.windows(5).any(|bytes| bytes == b"K2ABC"));
    assert!(!packet.windows(4).any(|bytes| bytes == b"W1AW"));
    wait(&reporter, |status| status.sent == 1);
    assert_eq!(reporter.status().queued, 0);
}

#[test]
fn revoke_while_dns_is_blocked() {
    let listener = socket();
    let address = listener.local_addr().unwrap();
    let (called, started) = std::sync::mpsc::channel();
    let (release, gate) = std::sync::mpsc::channel();
    let gate = Mutex::new(gate);
    let (reporter, clock) = fake_reporter(
        Box::new(move || {
            called.send(()).unwrap();
            gate.lock().unwrap().recv().unwrap();
            Ok(vec![address])
        }),
        2,
    );
    reporter.configure(Some(receiver())).unwrap();
    reporter.on_event(&slice(0, Mode::Ft8, 14_074_000));
    reporter.on_event(&event(0, decode("CQ W1AW FN31", BASE)));
    advance(&reporter, &clock, 300);
    started.recv_timeout(Duration::from_secs(3)).unwrap();
    reporter.configure(None).unwrap();
    assert_eq!(reporter.status().queued, 0);
    release.send(()).unwrap();
    listener
        .set_read_timeout(Some(Duration::from_millis(100)))
        .unwrap();
    assert!(listener.recv(&mut [0u8; 952]).is_err());
    assert_eq!(reporter.status().sent, 0);
}

#[test]
fn send_error_reconnect_does_not_replay_accepted_datagrams() {
    let listener = socket();
    let address = listener.local_addr().unwrap();
    let attempts = Arc::new(AtomicU32::new(0));
    let count = attempts.clone();
    let (reporter, clock) = fake_reporter_with_sender(
        Box::new(move || Ok(vec![address])),
        2,
        Box::new(move |socket, bytes| {
            if count.fetch_add(1, Ordering::Relaxed) == 1 {
                return Err(io::Error::other("injected UDP send failure"));
            }
            socket.send(bytes)
        }),
    );
    reporter.configure(Some(receiver())).unwrap();
    reporter.on_event(&slice(0, Mode::Ft8, 14_074_000));
    reporter.on_event(&event(0, decode("CQ W1AW FN31", BASE)));
    advance(&reporter, &clock, 300);
    let (first, _) = receive(&listener);
    wait(&reporter, |s| s.sent == 1);
    reporter.on_event(&event(0, decode("CQ W2ABC FN31", BASE + 300)));
    advance(&reporter, &clock, 600);
    wait(&reporter, |s| {
        s.last_error.as_deref() == Some("injected UDP send failure")
    });
    assert_eq!(reporter.status().sent, 1);
    assert_eq!(reporter.status().datagrams, 1);
    assert_eq!(reporter.status().queued, 1);
    advance(&reporter, &clock, 630);
    let (second, _) = receive(&listener);
    wait(&reporter, |s| s.sent == 2);
    assert_eq!(sequence(&second), 0);
    assert_ne!(domain(&first), domain(&second));
    assert!(has_templates(&second));
    assert!(!second.windows(4).any(|w| w == b"W1AW"));
    assert!(second.windows(5).any(|w| w == b"W2ABC"));
    assert_eq!(reporter.status().datagrams, 2);
    assert_eq!(reporter.status().queued, 0);
}

#[test]
fn sequence_wrap_and_first_three_descriptor_packets() {
    let listener = socket();
    let mut connection = Connection::open(vec![listener.local_addr().unwrap()]).unwrap();
    connection.sequence = u32::MAX;
    for n in 0..3 {
        assert!(connection.templates_due(Duration::from_secs(n)));
        connection.accepted(2, Duration::from_secs(n), true);
    }
    assert_eq!(connection.sequence, 5);
    assert!(!connection.templates_due(Duration::from_secs(3601)));
    assert!(connection.templates_due(Duration::from_secs(3602)));
}

#[test]
fn antenna_change_preserves_dedupe_and_counters() {
    let listener = socket();
    let address = listener.local_addr().unwrap();
    let (reporter, clock) = fake_reporter(Box::new(move || Ok(vec![address])), 4);
    reporter.configure(Some(receiver())).unwrap();
    reporter.on_event(&slice(0, Mode::Ft8, 14_074_000));
    reporter.on_event(&event(0, decode("CQ W1AW FN31", BASE)));
    advance(&reporter, &clock, 300);
    let (first, first_addr) = receive(&listener);
    wait(&reporter, |s| s.sent == 1);
    reporter
        .configure(Some(Receiver {
            antenna: "vertical".into(),
            ..receiver()
        }))
        .unwrap();
    reporter.on_event(&event(0, decode("CQ W1AW FN31", BASE + 300)));
    assert_eq!(reporter.status().sent, 1);
    assert_eq!(reporter.status().deduplicated, 1);
    assert_eq!(reporter.status().queued, 0);
    reporter.on_event(&event(0, decode("CQ K1ABC FN42", BASE + 300)));
    advance(&reporter, &clock, 600);
    let (next, next_addr) = receive(&listener);
    assert_eq!(next_addr, first_addr);
    assert_eq!(domain(&next), domain(&first));
    assert_eq!(sequence(&next), sequence(&first) + 1);
    assert!(
        next.windows(b"vertical".len())
            .any(|part| part == b"vertical")
    );
}

#[test]
fn eligibility_tracks_current_live_digital_slices() {
    let reporter = Reporter::offline();
    reporter.configure(Some(receiver())).unwrap();
    reporter.set_session_live(true);
    reporter.on_event(&slice(0, Mode::Ft8, 14_074_000));
    reporter.on_event(&slice(0, Mode::Ft4, 14_080_000));
    assert!(reporter.status().eligible);
    for (mode, dial) in [(Mode::Ft8, 14_074_000), (Mode::Ft4, 14_080_000)] {
        let SessionEvent::SliceState(mut s) = slice(1, mode, dial) else {
            unreachable!()
        };
        s.phase = SlicePhase::OutsideUsableSpan;
        s.offset_hz = None;
        reporter.on_event(&SessionEvent::SliceState(s));
    }
    assert!(!reporter.status().eligible);
    reporter.clear_session();
    reporter.on_event(&slice(0, Mode::Ft8, 14_074_000));
    assert!(!reporter.status().eligible);
    reporter.set_session_live(true);
    assert!(!reporter.status().eligible);
}

#[test]
fn revoke_while_socket_setup_is_blocked() {
    let listener = socket();
    let address = listener.local_addr().unwrap();
    let (called, started) = std::sync::mpsc::channel();
    let (release, gate) = std::sync::mpsc::channel();
    let gate = Mutex::new(gate);
    let (mut reporter, clock) = fake_reporter(Box::new(move || Ok(vec![address])), 2);
    Arc::get_mut(&mut Arc::get_mut(&mut reporter.0).unwrap().0)
        .unwrap()
        .open_connection = Box::new(move |addresses| {
        called.send(()).unwrap();
        gate.lock().unwrap().recv().unwrap();
        Connection::open(addresses)
    });
    reporter.configure(Some(receiver())).unwrap();
    reporter.on_event(&slice(0, Mode::Ft8, 14_074_000));
    reporter.on_event(&event(0, decode("CQ W1AW FN31", BASE)));
    advance(&reporter, &clock, 300);
    started.recv_timeout(Duration::from_secs(3)).unwrap();
    let (finished, result) = std::sync::mpsc::channel();
    let revoker = reporter.clone();
    let worker = thread::spawn(move || {
        revoker.configure(None).unwrap();
        finished.send(()).unwrap();
    });
    let revoked = result.recv_timeout(Duration::from_secs(1));
    release.send(()).unwrap();
    worker.join().unwrap();
    revoked.expect("revocation blocked by socket setup");
    assert_eq!(reporter.status().queued, 0);
    listener
        .set_read_timeout(Some(Duration::from_millis(100)))
        .unwrap();
    assert!(listener.recv(&mut [0u8; 952]).is_err());
    assert_eq!(reporter.status().sent, 0);
}
