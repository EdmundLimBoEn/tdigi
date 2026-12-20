use super::*;
use std::{
    net::{TcpListener, TcpStream},
    sync::{
        Barrier,
        atomic::{AtomicBool, Ordering},
    },
};
use tungstenite::{Message, WebSocket};

type Accepts = Arc<Mutex<Vec<(i64, Instant, String)>>>;
type Records = Vec<(RfContext, ReceiveRecord)>;

/// Every scenario ends when its condition holds, which takes about a second on
/// an idle machine. The mock streams IQ ten times faster than real time and
/// each slice runs a CW decoder, so how long that takes is set by the CPU the
/// runner can spare (a busy three-core macOS runner needs several times
/// longer). This bound is only there to turn a genuine hang into a failure.
const HANG_GUARD: Duration = Duration::from_secs(60);

struct Mock {
    port: u16,
    stop: Cancel,
    accepts: Accepts,
    drops: Arc<Mutex<Vec<Instant>>>,
    worker: Option<thread::JoinHandle<()>>,
}

#[derive(Clone, Copy)]
enum Behavior {
    Healthy,
    Busy(i64),
    DropOnce(i64),
}

impl Mock {
    fn new(behavior: Behavior, barrier: Option<Arc<Barrier>>, offset: i64) -> Self {
        Self::with_tail(behavior, barrier, offset, "")
    }

    fn with_tail(
        behavior: Behavior,
        barrier: Option<Arc<Barrier>>,
        offset: i64,
        tail: &'static str,
    ) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let port = listener.local_addr().unwrap().port();
        let stop = Cancel::new();
        let quit = stop.clone();
        let accepts = Arc::new(Mutex::new(Vec::new()));
        let seen = accepts.clone();
        let drops = Arc::new(Mutex::new(Vec::new()));
        let disconnected = drops.clone();
        let worker = thread::spawn(move || {
            let mut peers = Vec::new();
            while !quit.is_cancelled() {
                let (tcp, _) = match listener.accept() {
                    Ok(peer) => peer,
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(5));
                        continue;
                    }
                    Err(e) => panic!("{e}"),
                };
                let stop = quit.clone();
                let seen = seen.clone();
                let barrier = barrier.clone();
                let disconnected = disconnected.clone();
                peers.push(thread::spawn(move || {
                    // None means the client went away mid-script (see 'read').
                    let _ = serve_peer(
                        tcp,
                        behavior,
                        barrier,
                        offset,
                        tail,
                        &stop,
                        &seen,
                        &disconnected,
                    );
                }));
            }
            for peer in peers {
                peer.join().unwrap();
            }
        });
        Self {
            port,
            stop,
            accepts,
            drops,
            worker: Some(worker),
        }
    }
    fn url(&self) -> String {
        format!("http://127.0.0.1:{}/?f=14074usb", self.port)
    }
}
impl Drop for Mock {
    fn drop(&mut self) {
        self.stop.cancel();
        let joined = self.worker.take().unwrap().join();
        // A second panic while a failing test unwinds aborts the whole test binary.
        if !thread::panicking() {
            joined.unwrap();
        }
    }
}
/// One mock Kiwi connection. A client that is cancelled (or retires an attempt)
/// while this script is still talking closes its socket without a WebSocket
/// close frame, which is how a real client leaves; that ends the script quietly
/// instead of failing the test.
#[allow(clippy::too_many_arguments)]
fn serve_peer(
    tcp: TcpStream,
    behavior: Behavior,
    barrier: Option<Arc<Barrier>>,
    offset: i64,
    tail: &str,
    stop: &Cancel,
    seen: &Accepts,
    disconnected: &Arc<Mutex<Vec<Instant>>>,
) -> Option<()> {
    // macOS and Windows hand accepted sockets the listener's non-blocking
    // mode (Linux does not), so blocking reads would return WouldBlock.
    tcp.set_nonblocking(false).unwrap();
    tcp.set_nodelay(true).unwrap();
    tcp.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
    tcp.set_write_timeout(Some(Duration::from_secs(3))).unwrap();
    let mut path = String::new();
    let Ok(mut socket) = tungstenite::accept_hdr(
        tcp,
        |request: &tungstenite::handshake::server::Request, response| {
            path = request.uri().path().to_string();
            Ok(response)
        },
    ) else {
        return None;
    };
    assert!(path.ends_with("/SND"));
    assert!(read(&mut socket)?.starts_with("SET auth "));
    assert!(read(&mut socket)?.starts_with("SET ident_user="));
    send(
        &mut socket,
        Message::text("MSG badp=0 audio_rate=12000 sample_rate=12000"),
    )?;
    assert_eq!(read(&mut socket)?, "SET AR OK in=12000 out=48000");
    let command = read(&mut socket)?;
    let center = (command
        .split("freq=")
        .nth(1)
        .unwrap()
        .parse::<f64>()
        .unwrap()
        * 1000.0)
        .round() as i64;
    for _ in 0..5 {
        read(&mut socket)?;
    }
    let attempt = {
        let mut seen = seen.lock().unwrap();
        let attempt = seen.iter().filter(|(hz, _, _)| *hz == center).count();
        seen.push((center, Instant::now(), path));
        attempt
    };
    if matches!(behavior, Behavior::Busy(hz) if hz == center) {
        send(&mut socket, Message::text("MSG too_busy=4"))?;
        return Some(());
    }
    if let Some(barrier) = barrier {
        barrier.wait();
    }
    let iq = morse_iq(offset as f32 + 700.0, tail);
    let mut seq = 0u32;
    while !stop.is_cancelled() {
        for samples in iq.chunks(1200) {
            if stop.is_cancelled() {
                return Some(());
            }
            seq += 1;
            if matches!(behavior, Behavior::DropOnce(hz) if hz == center && attempt == 0)
                && seq == 100
            {
                disconnected.lock().unwrap().push(Instant::now());
                return Some(());
            }
            let mut bytes = b"SND".to_vec();
            bytes.push(if seq == 1 { 0x8c } else { 0x88 });
            bytes.extend(seq.to_le_bytes());
            bytes.extend([0; 12]);
            for (i, q) in samples {
                bytes.extend(i.to_le_bytes());
                bytes.extend(q.to_le_bytes());
            }
            send(&mut socket, Message::binary(bytes))?;
            thread::sleep(Duration::from_millis(10));
        }
    }
    Some(())
}

fn client_gone(error: &tungstenite::Error) -> bool {
    use std::io::ErrorKind::{BrokenPipe, ConnectionAborted, ConnectionReset, UnexpectedEof};
    match error {
        tungstenite::Error::ConnectionClosed | tungstenite::Error::AlreadyClosed => true,
        tungstenite::Error::Protocol(protocol) => {
            *protocol == tungstenite::error::ProtocolError::ResetWithoutClosingHandshake
        }
        tungstenite::Error::Io(io) => matches!(
            io.kind(),
            BrokenPipe | ConnectionAborted | ConnectionReset | UnexpectedEof
        ),
        _ => false,
    }
}

/// None when the client has gone away; any other failure (a stalled client
/// hitting the socket timeout, bad framing) still fails the test.
fn send(socket: &mut WebSocket<TcpStream>, message: Message) -> Option<()> {
    match socket.send(message) {
        Ok(()) => Some(()),
        Err(error) if client_gone(&error) => None,
        Err(error) => panic!("mock send failed: {error}"),
    }
}

fn read(socket: &mut WebSocket<TcpStream>) -> Option<String> {
    match socket.read() {
        Ok(message) => Some(message.into_text().unwrap().to_string()),
        Err(error) if client_gone(&error) => None,
        Err(error) => panic!("mock read failed: {error}"),
    }
}

// Independent Morse encoder: SOS at 20 WPM, with a complex 700 Hz tone.
fn morse_iq(hz: f32, tail: &str) -> Vec<(i16, i16)> {
    let mut envelope = vec![false; 6000];
    for code in ["...", "---", "...", "...", "---", "..."]
        .into_iter()
        .chain(std::iter::once(tail).filter(|s| !s.is_empty()))
    {
        for mark in code.chars() {
            envelope.extend(std::iter::repeat_n(
                true,
                if mark == '.' { 720 } else { 2160 },
            ));
            envelope.extend(std::iter::repeat_n(false, 720));
        }
        envelope.extend(std::iter::repeat_n(false, 1440));
    }
    envelope.extend(std::iter::repeat_n(false, 24000));
    envelope
        .iter()
        .enumerate()
        .map(|(i, on)| {
            let phase = std::f32::consts::TAU * hz * i as f32 / 12000.0;
            let level = if *on { 14000.0 } else { 0.0 };
            ((phase.cos() * level) as i16, (phase.sin() * level) as i16)
        })
        .collect()
}

fn plan(url: String, center: i64, offset: i64) -> SlicePlan {
    SlicePlan {
        receiver: KiwiIqConfig {
            url,
            password: None,
            callsign: String::new(),
            dial_hz: center,
            low_cut_hz: -5000,
            high_cut_hz: 5000,
            opted_in: true,
        },
        slices: vec![Slice {
            name: "cw".into(),
            mode: Mode::Cw,
            decoder: "cw".into(),
            offset_hz: offset,
        }],
    }
}

fn run(
    plans: Vec<SlicePlan>,
    shared: bool,
    mut done: impl FnMut(&[KiwiSliceStatus], &[(RfContext, ReceiveRecord)]) -> bool,
) -> (Vec<KiwiSliceStatus>, Records, SessionStats) {
    let mut source = MultiKiwiSource::new(plans, shared).unwrap();
    source.retry = RetryPolicy {
        initial: Duration::from_millis(150),
        maximum: Duration::from_millis(400),
        stable: Duration::from_secs(30),
    };
    let cancel = Cancel::new();
    let mut statuses = Vec::new();
    let mut records = Vec::new();
    let started = Instant::now();
    // Events can stop arriving altogether when something hangs, so the guard
    // cannot live in the event callback.
    let finished = Arc::new(AtomicBool::new(false));
    let watchdog = {
        let (cancel, finished) = (cancel.clone(), finished.clone());
        thread::spawn(move || {
            while !finished.load(Ordering::Relaxed) {
                if started.elapsed() >= HANG_GUARD {
                    cancel.cancel();
                    return;
                }
                thread::sleep(Duration::from_millis(20));
            }
        })
    };
    let stats = source
        .run(
            &cancel,
            42,
            Path::new("unused-for-cw"),
            Depth::Normal,
            |event| {
                match event {
                    MultiKiwiEvent::Status(status) => statuses.push(status),
                    MultiKiwiEvent::Session(event) => {
                        if let SessionEvent::DecodeInEpoch { context, record } = *event {
                            records.push((context, record));
                        }
                    }
                    _ => {}
                }
                if done(&statuses, &records) {
                    cancel.cancel();
                }
            },
        )
        .unwrap();
    finished.store(true, Ordering::Relaxed);
    watchdog.join().unwrap();
    assert!(
        started.elapsed() < HANG_GUARD,
        "timed out: {statuses:?} {records:?}"
    );
    (statuses, records, stats)
}

#[test]
fn simultaneous_sockets_decode_into_one_band_with_absolute_frequencies() {
    let mock = Mock::new(Behavior::Healthy, Some(Arc::new(Barrier::new(2))), 1200);
    let (statuses, records, stats) = run(
        vec![
            plan(mock.url(), 14_030_000, 1200),
            plan(mock.url(), 14_090_000, 1200),
        ],
        true,
        |_, records| {
            ["kiwi1", "kiwi2"].iter().all(|id| {
                records
                    .iter()
                    .filter(|(ctx, _)| ctx.receiver_id == *id)
                    .count()
                    >= 6
            })
        },
    );
    assert!(
        statuses
            .iter()
            .filter(|s| s.phase == ConnectionPhase::Connected)
            .count()
            >= 2
    );
    for id in ["kiwi1", "kiwi2"] {
        let text: String = records
            .iter()
            .filter(|(ctx, _)| ctx.receiver_id == id)
            .map(|(ctx, record)| {
                assert_eq!(ctx.session_id, 42);
                let ReceiveRecord::Cw(record) = record else {
                    panic!("expected CW")
                };
                let expected = if id == "kiwi1" {
                    14_031_900
                } else {
                    14_091_900
                };
                assert!(
                    (record.dial_hz + record.event.tone_hz.round() as i64 - expected).abs() < 25
                );
                record.event.text.as_str()
            })
            .collect();
        assert!(text.replace(' ', "").contains("SOS"), "{text}");
    }
    assert!(stats.captured_samples > 100_000);
    let accepts = mock.accepts.lock().unwrap();
    assert_eq!(accepts.len(), 2);
    assert_ne!(accepts[0].2, accepts[1].2, "socket IDs must be unique");
}

#[test]
fn extra_slot_too_busy_keeps_primary_decoding_and_caps_retry_delay() {
    let mock = Mock::new(Behavior::Busy(14_090_000), None, 0);
    let mut records_at_fourth_refusal = None;
    let (states, records, _) = run(
        vec![
            plan(mock.url(), 14_030_000, 0),
            plan(mock.url(), 14_090_000, 0),
        ],
        true,
        |states, records| {
            if states
                .iter()
                .filter(|s| s.phase == ConnectionPhase::TooBusy)
                .count()
                >= 4
            {
                let count = records_at_fourth_refusal.get_or_insert(records.len());
                records.len() >= *count + 3
            } else {
                false
            }
        },
    );
    assert!(records.iter().all(|(ctx, _)| ctx.receiver_id == "kiwi1"));
    assert_eq!(
        states
            .iter()
            .filter(|s| s.id == 1 && s.phase == ConnectionPhase::TooBusy)
            .take(4)
            .map(|s| s.retry_in_ms.unwrap())
            .collect::<Vec<_>>(),
        [150, 300, 400, 400]
    );
    let accepts = mock.accepts.lock().unwrap();
    assert_eq!(
        accepts
            .iter()
            .filter(|(hz, _, _)| *hz == 14_030_000)
            .count(),
        1
    );
    let attempts: Vec<_> = accepts
        .iter()
        .filter(|(hz, _, _)| *hz == 14_090_000)
        .collect();
    for pair in attempts.windows(2) {
        assert!(pair[1].1.duration_since(pair[0].1) >= Duration::from_millis(145));
    }
}

#[test]
fn dropped_slice_reconnects_without_stopping_sibling_and_has_new_epoch() {
    let mock = Mock::new(Behavior::DropOnce(14_090_000), None, 0);
    let (states, records, _) = run(
        vec![
            plan(mock.url(), 14_030_000, 0),
            plan(mock.url(), 14_090_000, 0),
        ],
        true,
        |_, records| {
            records
                .iter()
                .any(|(ctx, _)| ctx.receiver_id == "kiwi2" && ctx.rf_epoch == 2)
                && records
                    .iter()
                    .filter(|(ctx, _)| ctx.receiver_id == "kiwi1")
                    .count()
                    >= 12
        },
    );
    assert!(
        states.iter().any(|s| s.id == 1
            && s.phase == ConnectionPhase::Dropped
            && s.retry_in_ms == Some(150)),
        "{states:?}"
    );
    assert!(
        records
            .iter()
            .any(|(ctx, _)| ctx.receiver_id == "kiwi2" && ctx.rf_epoch == 1)
    );
    assert!(
        records
            .iter()
            .filter(|(ctx, _)| ctx.receiver_id == "kiwi1")
            .all(|(ctx, _)| ctx.rf_epoch == 1)
    );
    let accepts = mock.accepts.lock().unwrap();
    assert_eq!(
        accepts
            .iter()
            .filter(|(hz, _, _)| *hz == 14_030_000)
            .count(),
        1
    );
    let attempts: Vec<_> = accepts
        .iter()
        .filter(|(hz, _, _)| *hz == 14_090_000)
        .collect();
    assert_eq!(attempts.len(), 2);
    assert!(
        attempts[1].1.duration_since(mock.drops.lock().unwrap()[0]) >= Duration::from_millis(145)
    );
}

#[test]
fn retry_countdown_reaches_a_consumer_that_was_busy_during_the_drop() {
    let mock = Mock::new(Behavior::DropOnce(14_090_000), None, 0);
    let mut stalled = false;
    let (states, _, _) = run(
        vec![plan(mock.url(), 14_090_000, 0)],
        true,
        |states, records| {
            // Hold the fan-in loop across the drop (about 1 s of IQ after
            // connecting) and the whole 150 ms retry delay.
            if !stalled && states.iter().any(|s| s.phase == ConnectionPhase::Connected) {
                stalled = true;
                thread::sleep(Duration::from_millis(1_800));
            }
            records.iter().any(|(ctx, _)| ctx.rf_epoch == 2)
        },
    );
    let phases: Vec<_> = states
        .iter()
        .map(|s| (s.attempt, s.phase.clone()))
        .collect();
    assert!(
        states
            .iter()
            .any(|s| s.phase == ConnectionPhase::Dropped && s.retry_in_ms == Some(150)),
        "{phases:?}"
    );
    let dropped = phases
        .iter()
        .position(|p| *p == (1, ConnectionPhase::Dropped))
        .unwrap();
    let reconnecting = phases
        .iter()
        .position(|p| *p == (2, ConnectionPhase::Reconnecting))
        .unwrap();
    assert!(dropped < reconnecting, "{phases:?}");
}

#[test]
fn mixed_receiver_addresses_normalize_and_overlap_decodes_are_deduplicated() {
    let barrier = Arc::new(Barrier::new(2));
    // Both carry SOS, followed by a distinct character proving that each
    // receiver decoded through the fan-in even when shared characters disappear.
    let first = Mock::with_tail(Behavior::Healthy, Some(barrier.clone()), 0, ".");
    let second = Mock::with_tail(Behavior::Healthy, Some(barrier), 1000, "-");
    let (states, records, _) = run(
        vec![
            plan(first.url(), 14_030_000, 0),
            plan(format!("ws://localhost:{}/", second.port), 14_029_000, 1000),
        ],
        false,
        |_, records| {
            [("kiwi1", "E"), ("kiwi2", "T")].iter().all(|(id, text)| {
                records.iter().any(|(ctx, record)| {
                    ctx.receiver_id == *id
                        && matches!(record, ReceiveRecord::Cw(cw) if cw.event.text == *text)
                })
            })
        },
    );
    assert!(
        states
            .iter()
            .any(|s| s.receiver == format!("ws://127.0.0.1:{}", first.port))
    );
    assert!(
        states
            .iter()
            .any(|s| s.receiver == format!("ws://localhost:{}", second.port))
    );
    for (i, (_, record)) in records.iter().enumerate() {
        let ReceiveRecord::Cw(cw) = record else {
            panic!()
        };
        assert!((cw.dial_hz + cw.event.tone_hz.round() as i64 - 14_030_700).abs() < 25);
        assert!(
            !records[..i].iter().any(|(_, old)| match old {
                ReceiveRecord::Cw(old) =>
                    old.event.text == cw.event.text
                        && (old.event.mark_start_utc - cw.event.mark_start_utc).abs()
                            < time::Duration::milliseconds(150),
                _ => false,
            }),
            "overlap character emitted twice"
        );
    }
    assert_eq!(first.accepts.lock().unwrap().len(), 1);
    assert_eq!(second.accepts.lock().unwrap().len(), 1);
}

#[test]
fn every_slice_uses_smart_parser_and_duplicate_receivers_require_opt_in() {
    for (raw, normalized) in [
        ("host:8073", "ws://host:8073"),
        ("http://host:8073/?f=1", "ws://host:8073"),
        ("https://host/", "wss://host"),
        ("ws://host/", "ws://host"),
        ("wss://host/", "wss://host"),
    ] {
        for index in 0..3 {
            let mut plans = (0..3)
                .map(|i| plan(format!("ws://other{i}"), 14_030_000, 0))
                .collect::<Vec<_>>();
            plans[index].receiver.url = raw.into();
            let source = MultiKiwiSource::new(plans, false).unwrap();
            assert_eq!(source.plans()[index].receiver.url, normalized);
        }
    }
    assert!(
        MultiKiwiSource::new(
            vec![
                plan("http://HOST:8073".into(), 14_030_000, 0),
                plan("ws://host:8073/".into(), 14_090_000, 0)
            ],
            false
        )
        .is_err()
    );
    for bad in ["ftp://host", "https://host/wb/", "host:8073/?camp=1"] {
        assert!(
            MultiKiwiSource::new(
                vec![
                    plan("ws://good".into(), 14_030_000, 0),
                    plan(bad.into(), 14_090_000, 0)
                ],
                false
            )
            .is_err()
        );
    }
}

#[test]
fn digital_dedup_matches_absolute_frequency_and_slot_not_slice_offset() {
    let make = |dial_hz, df_hz, seconds, message: &str| {
        ReceiveRecord::Digital(crate::Decode {
            slot_utc: time::OffsetDateTime::UNIX_EPOCH + time::Duration::seconds(seconds),
            snr_db: -10,
            dt_s: 0.0,
            df_hz,
            mode: Mode::Ft8,
            message: message.into(),
            slice: "ft8".into(),
            dial_hz,
            low_confidence: false,
            off_air: None,
            provenance: crate::decoder::Provenance::Live,
            js8: None,
        })
    };
    let mut dedup = Dedup::default();
    assert!(dedup.accept(0, &make(14_074_000, 1200, 15, "CQ K1ABC FN42")));
    assert!(!dedup.accept(1, &make(14_075_000, 205, 15, "CQ K1ABC FN42")));
    assert!(!dedup.accept(2, &make(14_074_000, 1198, 15, "CQ K1ABC FN42")));
    assert!(dedup.accept(1, &make(14_074_000, 1500, 15, "CQ K1ABC FN42")));
    assert!(dedup.accept(1, &make(14_074_000, 1200, 30, "CQ K1ABC FN42")));
    assert!(dedup.accept(1, &make(14_074_000, 1200, 15, "CQ W1XYZ FN31")));
    for second in 0..5000 {
        assert!(dedup.accept(0, &make(14_074_000, 1200, second, "bounded")));
    }
    assert!(dedup.0.len() <= 4096);
}

#[test]
fn stop_interrupts_a_busy_slots_backoff() {
    let mock = Mock::new(Behavior::Busy(14_030_000), None, 0);
    let source = MultiKiwiSource::new(vec![plan(mock.url(), 14_030_000, 0)], false).unwrap();
    let cancel = Cancel::new();
    let mut stopped_at = None;
    let mut stopped = false;
    source
        .run(
            &cancel,
            42,
            Path::new("unused-for-cw"),
            Depth::Normal,
            |event| {
                if let MultiKiwiEvent::Status(status) = event {
                    if status.phase == ConnectionPhase::TooBusy {
                        assert_eq!(status.retry_in_ms, Some(2000));
                        stopped_at = Some(Instant::now());
                        cancel.cancel();
                    }
                    stopped |= status.phase == ConnectionPhase::Stopped;
                }
            },
        )
        .unwrap();
    assert!(stopped);
    assert!(stopped_at.unwrap().elapsed() < Duration::from_secs(1));
    assert_eq!(mock.accepts.lock().unwrap().len(), 1);
}

#[test]
fn mock_ends_quietly_when_a_client_leaves_mid_script() {
    // Cancelling a slice that is still connecting closes its socket without a
    // WebSocket close frame. The mock used to panic on that, failing whichever
    // test happened to stop while a reconnect was in flight.
    let mock = Mock::new(Behavior::Healthy, None, 0);
    let (mut client, _) =
        tungstenite::connect(format!("ws://127.0.0.1:{}/1/SND", mock.port)).unwrap();
    client.send(Message::text("SET auth t=kiwi p=#")).unwrap();
    drop(client);
    drop(mock);
}

#[test]
fn slow_consumer_gets_the_last_spectrum_before_the_next_connection() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let mut source = MultiKiwiSource::new(
        vec![plan(
            format!("ws://{}", listener.local_addr().unwrap()),
            14_060_000,
            0,
        )],
        false,
    )
    .unwrap();
    source.retry.initial = Duration::from_millis(20);
    let (start, run) = mpsc::channel();
    let (resume, ready) = mpsc::channel();
    let (end, finish) = mpsc::channel();
    let cancel = Cancel::new();
    let stop = cancel.clone();
    let server = thread::spawn(move || {
        run.recv_timeout(HANG_GUARD).unwrap();
        listener.set_nonblocking(true).unwrap();
        for rate in [12_000, 24_000] {
            let stream = loop {
                match listener.accept() {
                    Ok((stream, _)) => break stream,
                    Err(e)
                        if e.kind() == std::io::ErrorKind::WouldBlock && !stop.is_cancelled() =>
                    {
                        thread::sleep(Duration::from_millis(5));
                    }
                    Err(e) => panic!("{e}"),
                }
            };
            stream.set_nonblocking(false).unwrap();
            stream.set_read_timeout(Some(HANG_GUARD)).unwrap();
            stream.set_write_timeout(Some(HANG_GUARD)).unwrap();
            let mut ws = tungstenite::accept(stream).unwrap();
            assert!(read(&mut ws).unwrap().starts_with("SET auth "));
            assert!(read(&mut ws).unwrap().starts_with("SET ident_user="));
            ws.send(Message::text(format!(
                "MSG badp=0 audio_rate={rate} sample_rate={rate}"
            )))
            .unwrap();
            for _ in 0..7 {
                read(&mut ws).unwrap();
            }
            let n = if rate == 12_000 { 8 } else { 1 };
            for seq in 1..=n {
                let mut packet = vec![0_u8; 20 + 4 * 1024];
                packet[..4].copy_from_slice(if seq == 1 { b"SND\x8c" } else { b"SND\x88" });
                packet[4..8].copy_from_slice(&u32::to_le_bytes(seq));
                ws.send(Message::binary(packet)).unwrap();
            }
            if rate == 12_000 {
                ws.close(None).unwrap();
            } else {
                // The new session is polling for more IQ but cannot produce a 2048-bin row yet.
                ws.send(Message::Ping(vec![1, 2, 3].into())).unwrap();
                assert!(matches!(ws.read().unwrap(), Message::Pong(_)));
                resume.send(()).unwrap();
                finish.recv_timeout(HANG_GUARD).unwrap();
            }
        }
    });
    let mut rates = Vec::new();
    let mut phase = (ConnectionPhase::Connecting, 0);
    source
        .run(
            &cancel,
            100,
            Path::new("unused"),
            Depth::Normal,
            |e| match e {
                MultiKiwiEvent::Status(s) => {
                    if s.phase == ConnectionPhase::Connecting {
                        start.send(()).unwrap();
                        let result = ready.recv_timeout(HANG_GUARD);
                        cancel.cancel();
                        result.unwrap();
                        end.send(()).unwrap();
                    }
                    phase = (s.phase, s.rate_hz);
                }
                MultiKiwiEvent::Spectrum { info, .. } => rates.push((phase.clone(), info.rate_hz)),
                _ => {}
            },
        )
        .unwrap();
    server.join().unwrap();
    assert_eq!(rates, [((ConnectionPhase::Connected, 12_000), 12_000)]);
    assert_eq!(phase, (ConnectionPhase::Stopped, 24_000));
}
