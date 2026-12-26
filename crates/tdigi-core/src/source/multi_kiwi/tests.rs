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
/// an idle machine. The mock streams IQ up to ten times faster than real time and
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
    BackoffWithInvalidTuning { streaming: bool },
    DropAfterFirstFrame,
    DropOnce(i64),
    GapsThenDrop,
    Limit,
    Kick,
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
/// Cancellation can end the script at any step, either with a WebSocket
/// Close or by dropping the connection before the handshake completes.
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
    if matches!(behavior, Behavior::Limit) {
        return send(&mut socket, Message::text("MSG ip_limit=60,192.0.2.1"));
    }
    if let Behavior::BackoffWithInvalidTuning { streaming } = behavior {
        if streaming {
            let mut packet = b"SND\x8c\x01\x00\x00\x00".to_vec();
            packet.extend([0; 12]);
            packet.extend([1, 0, 2, 0]);
            send(&mut socket, Message::binary(packet))?;
        }
        return send(
            &mut socket,
            Message::text("MSG backoff=5 freq_offset=0.001"),
        );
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
            if matches!(behavior, Behavior::GapsThenDrop) {
                if attempt == 0 && matches!(seq, 4 | 8) {
                    seq += 1;
                }
                // Keep every segment shorter than a slot, even with a slow consumer.
                if seq == 14 {
                    if attempt != 0 {
                        while !stop.is_cancelled() {
                            thread::sleep(Duration::from_millis(10));
                        }
                    }
                    return Some(());
                }
            }
            if matches!(behavior, Behavior::Kick) && seq == 10 {
                return send(&mut socket, Message::text("MSG kiwi_kick=1,private%20note"));
            }
            if matches!(behavior, Behavior::DropOnce(hz) if hz == center && attempt == 0)
                && seq == 100
            {
                disconnected.lock().unwrap().push(Instant::now());
                return Some(());
            }
            if matches!(behavior, Behavior::DropAfterFirstFrame) && seq == 2 {
                // Only the running session reads past the first IQ frame.
                send(&mut socket, Message::Ping(Default::default()))?;
                loop {
                    match socket.read() {
                        Ok(Message::Pong(_)) => break,
                        Ok(Message::Text(text)) if text == "SET keepalive" => {}
                        Ok(Message::Close(_)) => return None,
                        Err(error) if client_gone(&error) => return None,
                        other => panic!("expected pong, got {other:?}"),
                    }
                }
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
            // An accelerated sender can fill even the healthy sibling's TCP
            // buffer while debug DSP is running. Limit unread IQ to two frames.
            if seq.is_multiple_of(2) {
                let token = seq.to_le_bytes();
                send(&mut socket, Message::Ping(token.to_vec().into()))?;
                loop {
                    match receive(&mut socket)? {
                        Message::Pong(data) if data[..] == token => break,
                        Message::Text(text) if text == "SET keepalive" => {}
                        other => panic!("expected pong for frame {seq}, got {other:?}"),
                    }
                }
            }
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
    Some(receive(socket)?.into_text().unwrap().to_string())
}

fn receive(socket: &mut WebSocket<TcpStream>) -> Option<Message> {
    match socket.read() {
        Ok(Message::Close(_)) => None,
        Ok(message) => Some(message),
        Err(error) if client_gone(&error) => None,
        Err(error) => panic!("mock read failed: {error}"),
    }
}

#[test]
fn a_websocket_close_is_not_an_empty_setup_command() {
    use tungstenite::protocol::Role;

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let tcp = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    let mut client = WebSocket::from_raw_socket(tcp, Role::Client, None);
    let (tcp, _) = listener.accept().unwrap();
    tcp.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
    let mut peer = WebSocket::from_raw_socket(tcp, Role::Server, None);

    // Keep the TCP connection open so EOF cannot stand in for the Close frame.
    client.send(Message::text("")).unwrap();
    client.close(None).unwrap();
    assert_eq!(read(&mut peer).as_deref(), Some(""));
    assert_eq!(read(&mut peer), None);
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
    done: impl FnMut(&[KiwiSliceStatus], &[(RfContext, ReceiveRecord)]) -> bool,
) -> (Vec<KiwiSliceStatus>, Records, SessionStats) {
    run_observed(plans, shared, Instant::now, done, |_| {})
}

fn run_observed(
    plans: Vec<SlicePlan>,
    shared: bool,
    now: impl Fn() -> Instant + Copy + Send,
    done: impl FnMut(&[KiwiSliceStatus], &[(RfContext, ReceiveRecord)]) -> bool,
    observe: impl FnMut(&MultiKiwiEvent),
) -> (Vec<KiwiSliceStatus>, Records, SessionStats) {
    run_source(
        MultiKiwiSource::new(plans, shared).unwrap(),
        now,
        done,
        observe,
    )
}

fn run_source(
    mut source: MultiKiwiSource,
    now: impl Fn() -> Instant + Copy + Send,
    mut done: impl FnMut(&[KiwiSliceStatus], &[(RfContext, ReceiveRecord)]) -> bool,
    mut observe: impl FnMut(&MultiKiwiEvent),
) -> (Vec<KiwiSliceStatus>, Records, SessionStats) {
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
        .run_with_stability_clock(
            &cancel,
            42,
            Path::new("unused-for-cw"),
            Depth::Normal,
            now,
            |_, event| {
                observe(&event);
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
fn only_losing_primary_iq_revokes_the_capture_watch() {
    let primary = Mock::new(Behavior::Healthy, None, 0);
    let other = Mock::new(Behavior::Healthy, None, 0);
    let source = MultiKiwiSource::new(
        vec![
            plan(primary.url(), 14_030_000, 0),
            plan(other.url(), 14_090_000, 0),
        ],
        true,
    )
    .unwrap();
    let watch = source.primary_capture();
    assert!(watch.current().is_none());
    let mut queued = None;
    let mut after_other = None;
    let mut after_primary = None;
    run_source(
        source,
        Instant::now,
        |states, records| {
            let dropped = |id| {
                states
                    .iter()
                    .any(|s| s.id == id && s.phase == ConnectionPhase::Dropped)
            };
            if queued.is_none()
                && ["kiwi1", "kiwi2"]
                    .into_iter()
                    .all(|name| records.iter().any(|(ctx, _)| ctx.receiver_id == name))
            {
                queued = watch.current();
                if queued.is_none() {
                    return true;
                }
                other.stop.cancel();
            }
            if let Some(request) = &queued {
                if dropped(1) && after_other.is_none() {
                    after_other = Some(request.is_cancelled());
                    primary.stop.cancel();
                }
                if dropped(0) {
                    after_primary = Some(request.is_cancelled());
                    return true;
                }
            }
            false
        },
        |_| {},
    );
    assert_eq!(after_other, Some(false));
    assert_eq!(after_primary, Some(true));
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
fn retry_delay_resets_only_after_thirty_seconds_connected() {
    let mock = Mock::new(Behavior::DropAfterFirstFrame, None, 0);
    let start = Instant::now();
    let now = || {
        // Each setup costs five seconds. The streams last 0, 29 and 30 seconds.
        let setup = mock.accepts.lock().unwrap().len() as u64 * 5;
        let drops = mock.drops.lock().unwrap().len();
        let connected: u64 = [0, 29, 30].into_iter().take(drops).sum();
        start + Duration::from_secs(setup + connected)
    };
    let (statuses, _, _) = run_observed(
        vec![plan(mock.url(), 14_030_000, 0)],
        false,
        now,
        |states, _| {
            states
                .iter()
                .any(|s| s.attempt == 3 && s.phase == ConnectionPhase::Dropped)
        },
        |_| {},
    );
    let retries: Vec<_> = statuses
        .iter()
        .filter(|s| s.phase == ConnectionPhase::Dropped && s.attempt <= 3)
        .map(|s| s.retry_in_ms)
        .collect();
    assert_eq!(retries, [Some(150), Some(300), Some(150)]);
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
fn a_listening_limit_stops_one_receiver_while_its_sibling_decodes() {
    let limited = Mock::new(Behavior::Limit, None, 0);
    let healthy = Mock::new(Behavior::Healthy, None, 0);
    let mut count_at_limit = None;
    let (states, records, _) = run(
        vec![
            plan(limited.url(), 14_030_000, 0),
            plan(healthy.url(), 14_090_000, 0),
        ],
        true,
        |states, records| {
            if states.iter().any(|s| s.id == 0 && s.retry_in_ms.is_some()) {
                return true;
            }
            states
                .iter()
                .any(|s| s.id == 0 && s.phase == ConnectionPhase::Stopped)
                && records.len() >= *count_at_limit.get_or_insert(records.len()) + 3
        },
    );
    assert!(count_at_limit.is_some(), "{states:?}");
    assert!(records.iter().all(|(ctx, _)| ctx.receiver_id == "kiwi2"));
    assert_eq!(limited.accepts.lock().unwrap().len(), 1);
    assert_eq!(healthy.accepts.lock().unwrap().len(), 1);
}

#[test]
fn terminal_notices_end_the_session_when_no_receiver_remains() {
    let limited = Mock::new(Behavior::Limit, None, 0);
    let kicked = Mock::new(Behavior::Kick, None, 0);
    let source = MultiKiwiSource::new(
        vec![
            plan(limited.url(), 14_030_000, 0),
            plan(kicked.url(), 14_090_000, 0),
        ],
        true,
    )
    .unwrap();
    let cancel = Cancel::new();
    let mut states = Vec::new();
    let result = source.run(
        &cancel,
        42,
        Path::new("unused-for-cw"),
        Depth::Normal,
        |event| {
            if let MultiKiwiEvent::Status(status) = event {
                if status.retry_in_ms.is_some() {
                    cancel.cancel();
                }
                states.push(status);
            }
        },
    );
    assert!(!cancel.is_cancelled(), "unexpected retry: {states:?}");
    assert!(result.unwrap_err().to_string().contains("All receivers"));
    assert!(
        states
            .iter()
            .any(|s| s.id == 1 && s.phase == ConnectionPhase::Connected)
    );
    for (id, expected) in [(0, "listening limit"), (1, "operator")] {
        let last = states.iter().rev().find(|s| s.id == id).unwrap();
        assert_eq!(last.phase, ConnectionPhase::Stopped);
        assert_eq!(last.attempt, 1);
        assert!(last.retry_in_ms.is_none());
        let reason = last.error.as_ref().unwrap();
        assert!(reason.contains(expected), "{reason}");
        assert!(!reason.contains("192.0.2.1") && !reason.contains("private"));
    }
}

#[test]
fn dropped_slice_reconnects_without_stopping_sibling_and_has_new_epoch() {
    let mock = Mock::new(Behavior::DropOnce(14_090_000), None, 0);
    let mut order = Vec::new();
    let (states, records, _) = run_observed(
        vec![
            plan(mock.url(), 14_030_000, 0),
            plan(mock.url(), 14_090_000, 0),
        ],
        true,
        Instant::now,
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
        |event| match event {
            MultiKiwiEvent::ReceiverEnded { id: 1 } => order.push(None),
            MultiKiwiEvent::Session(event) => match &**event {
                SessionEvent::DecodeInEpoch { context, .. } if context.receiver_id == "kiwi2" => {
                    order.push(Some(context.rf_epoch));
                }
                SessionEvent::SliceState(state) if state.receiver_id == "kiwi2" => {
                    order.push(Some(state.rf_epoch));
                }
                _ => {}
            },
            _ => {}
        },
    );
    let boundary = order.iter().position(Option::is_none).unwrap();
    assert!(boundary > 0 && boundary + 1 < order.len(), "{order:?}");
    assert!(order[..boundary].iter().all(|epoch| *epoch == Some(1)));
    assert!(order[boundary + 1..].iter().all(|epoch| *epoch == Some(2)));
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
fn gaps_advance_slot_epochs_without_changing_the_connection_attempt() {
    let mock = Mock::new(Behavior::GapsThenDrop, None, 0);
    let mut plan = plan(mock.url(), 14_074_000, 0);
    plan.slices.push(Slice {
        name: "ft8".into(),
        mode: Mode::Ft8,
        offset_hz: 0,
        decoder: "jt9".into(),
    });
    let mut source = MultiKiwiSource::new(vec![plan], false).unwrap();
    source.retry.initial = Duration::from_millis(50);
    let cancel = Cancel::new();
    let stop = cancel.clone();
    let (done, waiting) = mpsc::channel::<()>();
    let guard = thread::spawn(move || {
        if waiting.recv_timeout(HANG_GUARD) == Err(mpsc::RecvTimeoutError::Timeout) {
            stop.cancel();
        }
    });
    let mut states = Vec::new();
    let mut ended = Vec::new();
    let stats = source
        .run_with_attempt(
            &cancel,
            42,
            &std::env::current_exe().unwrap(),
            Depth::Normal,
            |attempt, event| {
                if let MultiKiwiEvent::ReceiverEnded { id } = &event {
                    ended.push((*id, attempt));
                }
                if let MultiKiwiEvent::Session(event) = event
                    && let SessionEvent::SliceState(s) = *event
                {
                    states.push((attempt, s.mode, s.phase, s.rf_epoch));
                    if attempt == 2 && s.mode == Mode::Ft8 && s.phase == SlicePhase::Capturing {
                        cancel.cancel();
                    }
                }
            },
        )
        .unwrap();
    drop(done);
    guard.join().unwrap();
    assert_eq!(ended, [(0, 1)]);
    assert_eq!(stats.dropped_samples, 2400);
    assert_eq!(stats.slots_decoded, 0);
    for expected in [
        (1, Mode::Cw, SlicePhase::CaptureEnded, 1),
        (1, Mode::Ft8, SlicePhase::CaptureEnded, 3),
        (2, Mode::Ft8, SlicePhase::Capturing, 4),
    ] {
        assert!(states.contains(&expected), "{states:?}");
    }
}

#[test]
fn retry_countdown_reaches_a_consumer_that_was_busy_during_the_drop() {
    let mock = Mock::new(Behavior::DropOnce(14_090_000), None, 0);
    let mut stalled = false;
    let (states, _, _) = run(
        vec![plan(mock.url(), 14_090_000, 0)],
        true,
        |states, records| {
            // Hold the fan-in across the actual drop and backoff, even when
            // processing the first stream takes longer than real time.
            if !stalled && states.iter().any(|s| s.phase == ConnectionPhase::Connected) {
                stalled = true;
                let start = Instant::now();
                while mock.accepts.lock().unwrap().len() < 2 {
                    assert!(start.elapsed() < HANG_GUARD, "missing retry");
                    thread::sleep(Duration::from_millis(5));
                }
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
fn saved_kiwi_plan_uses_the_configured_rate_only_for_the_primary() {
    for (rate, center, ft4_offset) in [
        (12_000, 10_139_500, 500),
        (20_250, 10_136_500, 3_500),
        (24_000, 10_136_500, 3_500),
    ] {
        let mut config = crate::config::parse_config(&format!(
            r#"version: 1
swl: true
source:
  type: web_sdr
  url: ws://primary.example
  rate: {rate}
  freq_hz: 10136000
  opted_in: true
  extra_slices:
    - url: ws://extra.example
      center_hz: 10115300
      slices: [{{name: cw, mode: CW, decoder: cw, offset_hz: 0}}]
receive_plan: {{kind: kiwi, meters: 30, focus: FT8}}
decode: {{hidden_modes: [JS8Call]}}
"#
        ))
        .unwrap();
        let source = MultiKiwiSource::from_config(&config.source, &config.slices).unwrap();
        let [primary, extra] = source.plans() else {
            panic!()
        };
        assert_eq!(primary.receiver.dial_hz, center);
        let ft4 = primary.slices.iter().find(|s| s.mode == Mode::Ft4).unwrap();
        assert_eq!(ft4.offset_hz, ft4_offset);
        assert_eq!(extra.slices[0].mode, Mode::Cw);
        assert_eq!(
            MultiKiwiSource::new(source.plans().to_vec(), false).is_ok(),
            rate == 12_000
        );

        let mut outside = config.slices[0].clone();
        outside.offset_hz = -i64::from(rate) / 2 - 1;
        assert!(MultiKiwiSource::from_config(&config.source, &[outside]).is_err());

        let Source::WebSdr { extra_slices, .. } = &mut config.source else {
            unreachable!()
        };
        extra_slices[0].slices[0].offset_hz = 3_500;
        assert!(MultiKiwiSource::from_config(&config.source, &config.slices).is_err());
        assert!(crate::config::validate(&config, true).is_err());
    }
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
                loop {
                    match ws.read().unwrap() {
                        Message::Pong(_) => break,
                        Message::Text(text) if text == "SET keepalive" => {}
                        other => panic!("expected pong, got {other:?}"),
                    }
                }
                resume.send(()).unwrap();
                finish.recv_timeout(HANG_GUARD).unwrap();
            }
        }
    });
    let mut rates = Vec::new();
    let mut phase = (0, ConnectionPhase::Connecting, 0);
    source
        .run_with_attempt(
            &cancel,
            100,
            Path::new("unused"),
            Depth::Normal,
            |attempt, e| match e {
                MultiKiwiEvent::Status(s) => {
                    assert_eq!(attempt, s.attempt);
                    if s.phase == ConnectionPhase::Connecting {
                        start.send(()).unwrap();
                        let result = ready.recv_timeout(HANG_GUARD);
                        cancel.cancel();
                        result.unwrap();
                        end.send(()).unwrap();
                    }
                    phase = (s.attempt, s.phase, s.rate_hz);
                }
                MultiKiwiEvent::Spectrum { info, .. } => {
                    assert_eq!(attempt, phase.0);
                    rates.push((phase.clone(), info.rate_hz));
                }
                _ => {}
            },
        )
        .unwrap();
    server.join().unwrap();
    assert_eq!(rates, [((1, ConnectionPhase::Connected, 12_000), 12_000)]);
    assert_eq!(phase, (2, ConnectionPhase::Stopped, 24_000));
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
fn overlapping_cw_breaks_the_line_only_where_a_character_was_suppressed() {
    let mut dedup = Dedup::default();
    let mut deliver = |id: usize, name: &str, text: &str, ms, segment| {
        let slice = format!("kiwi{}-{name}", id + 1);
        let start = time::OffsetDateTime::UNIX_EPOCH + time::Duration::milliseconds(ms);
        let mut event = SessionEvent::DecodeInEpoch {
            context: RfContext {
                receiver_id: format!("kiwi{}", id + 1),
                session_id: 1,
                rf_epoch: 1,
                slice_id: slice.clone(),
            },
            record: ReceiveRecord::Cw(crate::session::CwRecord {
                lower_sideband: false,
                segment,
                slice,
                dial_hz: 14_030_000,
                provenance: crate::decoder::Provenance::Live,
                event: crate::cw::CwEvent {
                    utc: start + time::Duration::milliseconds(450),
                    mark_start_utc: start,
                    tone_hz: 700.,
                    wpm: 20.,
                    confidence: 1.,
                    text: text.into(),
                },
            }),
        };
        if !dedup.accept_event(id, &mut event) {
            return None;
        }
        let SessionEvent::DecodeInEpoch {
            record: ReceiveRecord::Cw(cw),
            ..
        } = event
        else {
            panic!()
        };
        Some(cw.segment)
    };

    let c = deliver(0, "a", "C", 0, 1).unwrap();
    let x = deliver(1, "a", "X", 950, 1).unwrap();
    assert_eq!(deliver(0, "a", "X", 1000, 1), None);
    let q = deliver(0, "a", "Q", 2000, 1).unwrap();
    assert_ne!(c, q, "the missing X would turn CXQ into CQ");
    assert_eq!(deliver(0, "a", "R", 3000, 1), Some(q));
    assert_eq!(deliver(1, "a", "S", 3100, 1), Some(x));
    assert_eq!(deliver(0, "other", "T", 3200, 1), Some(c));
    let after_gap = deliver(0, "a", "E", 3500, 2).unwrap();
    assert_ne!(after_gap, q);
    assert_eq!(deliver(1, "a", "T", 3800, 1), Some(x));
    assert_eq!(deliver(0, "a", "T", 3850, 2), None);
    assert_ne!(deliver(0, "a", "U", 4600, 2).unwrap(), after_gap);
}

#[test]
fn distinct_receiver_hosts_do_not_require_shared_slots() {
    for hosts in [
        ["127.0.0.1", "[::ffff:127.0.0.2]", "[::1]"],
        ["192.0.2.1", "[::192.0.2.1]", "[::1]"],
        ["127.1", "127.0.0.2", "128.1"],
        ["127.0.0.1", "127.0.0.1.example", "127.1.local"],
        ["0.0.0.0", "0x", "4294967296"],
        ["255.255.255.255", "255.255.65536", "255.256.255.255"],
        ["localhost", "127.0.0.1", "other.example"],
        ["[2001:db8::1]", "[2001:db8::2]", "[::2]"],
    ] {
        let plans = hosts.map(|host| plan(host.into(), 14_030_000, 0));
        MultiKiwiSource::new(plans.into(), false).unwrap();
    }
}

#[test]
fn shared_slot_consent_does_not_share_passwords_with_ip_aliases() {
    let mut config = crate::config::parse_config(
        r#"swl: true
source:
  type: web_sdr
  url: "https://[::1]/"
  rate: 12000
  freq_hz: 14030000
  opted_in: true
  allow_shared_receiver: true
  extra_slices:
    - url: "wss://[0:0:0:0:0:0:0:1]"
      center_hz: 14090000
      slices: [{name: cw, mode: CW, decoder: cw, offset_hz: 0}]
    - url: "wss://[::1]"
      center_hz: 14050000
      slices: [{name: cw, mode: CW, decoder: cw, offset_hz: 0}]
slices: [{name: cw, mode: CW, decoder: cw, offset_hz: 0}]"#,
    )
    .unwrap();
    let Source::WebSdr { password, .. } = &mut config.source else {
        unreachable!()
    };
    *password = Some(String::from("test").into());
    let source = MultiKiwiSource::from_config(&config.source, &config.slices).unwrap();
    let plans = source.plans();
    assert_eq!(plans[0].receiver.url, "wss://[::1]");
    assert_eq!(plans[1].receiver.url, "wss://[0:0:0:0:0:0:0:1]");
    assert!(plans[0].receiver.password.is_some());
    assert!(plans[1].receiver.password.is_none());
    assert_eq!(plans[2].receiver.password, plans[0].receiver.password);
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
    for (first, second) in [
        ("http://HOST:8073", "ws://host:8073/"),
        ("https://kiwi.example.", "ws://kiwi.example:8073"),
        ("[::1]", "[0:0:0:0:0:0:0:1]"),
        ("127.0.0.1", "[::ffff:127.0.0.1]"),
        ("[::FFFF:7F00:1]:8073", "127.0.0.1.:8074"),
        ("127.0.0.1", "127.1"),
        ("127.0.0.1", "0177.0.0.1"),
        ("[::ffff:127.0.0.1]", "2130706433"),
        ("ws://127.0.0.1:8073", "0X7F.0x1:8074"),
        ("192.0.2.1", "0300.0.513"),
        ("192.0.2.1", "0xc0000201"),
        ("255.255.255.255", "4294967295"),
        ("255.255.255.255", "255.16777215"),
        ("255.255.255.255", "255.255.65535"),
    ] {
        let mut plans = vec![
            plan(first.into(), 14_030_000, 0),
            plan(second.into(), 14_090_000, 0),
        ];
        let Err(error) = MultiKiwiSource::new(plans.clone(), false) else {
            panic!("accepted duplicate receivers {first} and {second}");
        };
        assert_eq!(
            error.to_string(),
            "Allow multiple slots on the same receiver, or choose a different receiver address.",
            "{first} and {second}"
        );
        plans.insert(0, plan("other.example".into(), 14_050_000, 0));
        assert!(MultiKiwiSource::new(plans.clone(), false).is_err());
        MultiKiwiSource::new(plans, true).unwrap();
    }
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
fn a_questionable_decode_cannot_hide_a_confident_copy_from_another_receiver() {
    let delivered = |markers: [char; 3], frequencies: [u32; 3]| {
        let mut dedup = Dedup::default();
        let mut copies = Vec::new();
        for (id, (marker, hz)) in markers.into_iter().zip(frequencies).enumerate() {
            let output = format!(
                "000000 -12 -0.2 {hz:4} ~  {:<36}{marker}\n<DecodeFinished> 0 1 0",
                "CQ K1ABC FN42"
            );
            let mut decode = crate::decoder::parse_jt9(
                &output,
                time::OffsetDateTime::UNIX_EPOCH,
                "ft8",
                14_074_000,
            )
            .unwrap()
            .pop()
            .unwrap();
            decode.provenance = crate::decoder::Provenance::Live;
            let copy = (id, decode.low_confidence);
            if dedup.accept(id, &ReceiveRecord::Digital(decode)) {
                copies.push(copy);
            }
        }
        copies
    };
    let same = [1200; 3];
    assert_eq!(delivered(['?', ' ', ' '], same), [(0, true), (1, false)]);
    assert_eq!(delivered(['?', '?', ' '], same), [(0, true), (2, false)]);
    assert_eq!(delivered([' ', '?', ' '], same), [(0, false)]);
    assert_eq!(delivered(['?', '?', '?'], same), [(0, true)]);

    // The confident copy is at 1225 Hz. Only 1250 is within 25 Hz of it.
    assert_eq!(
        delivered(['?', ' ', ' '], [1200, 1225, 1250]),
        [(0, true), (1, false)]
    );
    assert_eq!(
        delivered(['?', ' ', ' '], [1200, 1225, 1175]),
        [(0, true), (1, false), (2, false)]
    );
}

#[test]
fn digital_dedup_matches_absolute_frequency_and_slot_not_slice_offset() {
    let make = |dial_hz, df_hz, seconds, message: &str| {
        ReceiveRecord::Digital(crate::Decode {
            lower_sideband: false,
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
    assert!(dedup.seen.len() <= 4096);
}

#[test]
fn backoff_keeps_its_retry_status_when_the_same_message_invalidates_tuning() {
    for streaming in [false, true] {
        let mock = Mock::new(Behavior::BackoffWithInvalidTuning { streaming }, None, 0);
        let (states, _, _) = run(vec![plan(mock.url(), 14_030_000, 0)], false, |states, _| {
            states.iter().any(|s| s.retry_in_ms.is_some())
        });
        let retry = states.iter().find(|s| s.retry_in_ms.is_some()).unwrap();
        assert_eq!(retry.phase, ConnectionPhase::TooBusy, "{states:?}");
        assert_eq!(retry.retry_in_ms, Some(150));
        let reason = retry.error.as_deref().unwrap();
        assert!(
            reason.contains("pause") && reason.contains("offset"),
            "{reason}"
        );
        assert_eq!(
            states.iter().any(|s| s.phase == ConnectionPhase::Connected),
            streaming
        );
    }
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
fn subscriber_panic_stops_reconnecting_receivers() {
    crate::cancel_tests::without_rescue(|cancel| {
        let mock = Mock::new(Behavior::Busy(14_030_000), None, 0);
        let source = MultiKiwiSource::new(vec![plan(mock.url(), 14_030_000, 0)], false).unwrap();
        let panic = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            source.run(
                cancel,
                42,
                Path::new("unused-for-cw"),
                Depth::Normal,
                |event| {
                    if let MultiKiwiEvent::Status(status) = event
                        && status.phase == ConnectionPhase::TooBusy
                    {
                        panic!("status subscriber fault");
                    }
                },
            )
        }))
        .expect_err("subscriber panic was swallowed");
        assert_eq!(
            panic.downcast_ref::<&str>(),
            Some(&"status subscriber fault")
        );
        assert!(cancel.is_cancelled());
    });
}
