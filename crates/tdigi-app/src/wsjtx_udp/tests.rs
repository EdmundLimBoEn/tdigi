use super::*;
use std::net::UdpSocket;
use tdigi_core::{
    decoder::Provenance,
    session::{ReceiveRecord, RfContext, SessionEvent, SlicePhase, SliceState},
    wsjt_udp::parse_decode,
};
use time::macros::datetime;

fn config(target: SocketAddr) -> Config {
    Config {
        target,
        client_id: "TDIGI".into(),
        multicast_ttl: 1,
        de_call: "K0EDL".into(),
        de_grid: "OJ11".into(),
        tx_df: 1500,
    }
}

fn target() -> SocketAddr {
    "127.0.0.1:2237".parse().unwrap()
}

fn decode(slice: &str, dial_hz: i64, mode: Mode, message: &str) -> Decode {
    Decode {
        slot_utc: datetime!(2026-12-13 04:00:15 UTC),
        snr_db: -11,
        dt_s: 0.2,
        df_hz: 1022,
        mode,
        message: message.into(),
        slice: slice.into(),
        dial_hz,
        low_confidence: false,
        off_air: None,
        provenance: Provenance::Live,
        js8: None,
    }
}

fn qso() -> LoggedQso {
    LoggedQso {
        dx_call: "JA1ABC".into(),
        dx_grid: "PM95".into(),
        mode: Mode::Ft8,
        tx_frequency_hz: 14_075_022,
        report_sent: "-11".into(),
        report_received: "-09".into(),
        tx_power: String::new(),
        comments: String::new(),
        name: String::new(),
        time_on: datetime!(2026-12-13 04:00:00 UTC),
        time_off: datetime!(2026-12-13 04:01:00 UTC),
        operator_call: String::new(),
        my_call: "K0EDL".into(),
        my_grid: "OJ11".into(),
        exchange_sent: String::new(),
        exchange_received: String::new(),
        propagation_mode: String::new(),
    }
}

/// (id, message type) pairs, the observable order on the wire.
fn kinds(out: &[Outgoing]) -> Vec<(String, u32)> {
    out.iter()
        .map(|o| (o.id.clone(), o.message.kind()))
        .collect()
}

fn pairs(items: &[(&str, u32)]) -> Vec<(String, u32)> {
    items
        .iter()
        .map(|(id, kind)| ((*id).into(), *kind))
        .collect()
}

#[test]
fn disabled_planner_emits_nothing() {
    let mut planner = Planner::default();
    assert!(
        planner
            .decode(&decode("ft8", 14_074_000, Mode::Ft8, "CQ JA1ABC PM95"))
            .is_empty()
    );
    assert!(planner.heartbeat().is_empty());
    assert!(planner.logged(&qso()).is_empty());
}

#[test]
fn status_precedes_first_decode_and_follows_dial_changes() {
    let mut planner = Planner::default();
    assert_eq!(
        kinds(&planner.configure(Some(config(target())))),
        pairs(&[("TDIGI", 0)])
    );
    planner.begin_session(true);
    let first = planner.decode(&decode("ft8", 14_074_000, Mode::Ft8, "CQ JA1ABC PM95"));
    assert_eq!(kinds(&first), pairs(&[("TDIGI", 1), ("TDIGI", 2)]));
    let Message::Status(status) = &first[0].message else {
        panic!()
    };
    assert_eq!((status.dial_hz, status.mode.as_str()), (14_074_000, "FT8"));
    assert_eq!(
        (status.de_call.as_str(), status.de_grid.as_str()),
        ("K0EDL", "OJ11")
    );
    assert_eq!(status.config_name, "ft8");
    let Message::Decode(sent) = &first[1].message else {
        panic!()
    };
    assert_eq!(
        (sent.time_ms, sent.mode.as_str(), sent.off_air),
        (14_415_000, "~", false)
    );

    let again = planner.decode(&decode("ft8", 14_074_000, Mode::Ft8, "JA1ABC K0EDL OJ11"));
    assert_eq!(kinds(&again), pairs(&[("TDIGI", 2)]));
    let moved = planner.slice("ft8", 7_074_000, Mode::Ft8);
    assert_eq!(kinds(&moved), pairs(&[("TDIGI", 1)]));
    let Message::Status(status) = &moved[0].message else {
        panic!()
    };
    assert_eq!(status.dial_hz, 7_074_000);
    assert!(planner.slice("ft8", 7_074_000, Mode::Ft8).is_empty());
}

#[test]
fn each_digital_slice_gets_a_stable_identity() {
    let mut planner = Planner::default();
    planner.configure(Some(config(target())));
    planner.begin_session(true);
    assert!(planner.slice("cw", 14_030_000, Mode::Cw).is_empty());
    assert!(
        planner
            .decode(&decode("js8", 14_078_000, Mode::Js8, "K0EDL: HB"))
            .is_empty()
    );
    planner.slice("ft8", 14_074_000, Mode::Ft8);
    let ft4 = planner.decode(&decode("ft4", 14_080_000, Mode::Ft4, "CQ W1AW FN31"));
    assert_eq!(kinds(&ft4), pairs(&[("TDIGI-2", 1), ("TDIGI-2", 2)]));
    let Message::Decode(sent) = &ft4[1].message else {
        panic!()
    };
    assert_eq!(sent.mode, "+");
    assert_eq!(planner.clients(), ["TDIGI", "TDIGI-2"]);

    let beat = planner.heartbeat();
    assert_eq!(
        kinds(&beat),
        pairs(&[("TDIGI", 0), ("TDIGI-2", 0), ("TDIGI", 1), ("TDIGI-2", 1)])
    );
    // A QSO is attributed to the slice identity with its mode.
    let mut ft4_qso = qso();
    ft4_qso.mode = Mode::Ft4;
    assert_eq!(
        kinds(&planner.logged(&ft4_qso)),
        pairs(&[("TDIGI-2", 5), ("TDIGI-2", 12)])
    );
    assert_eq!(
        kinds(&planner.logged(&qso())),
        pairs(&[("TDIGI", 5), ("TDIGI", 12)])
    );

    let ended = planner.end_session();
    assert_eq!(
        kinds(&ended),
        pairs(&[("TDIGI", 6), ("TDIGI-2", 6), ("TDIGI", 0)])
    );
    assert_eq!(planner.clients(), ["TDIGI"]);
}

#[test]
fn replayed_decodes_are_marked_off_air() {
    let mut planner = Planner::default();
    planner.configure(Some(config(target())));
    planner.begin_session(false);
    let out = planner.decode(&decode("ft8", 14_074_000, Mode::Ft8, "CQ JA1ABC PM95"));
    let Message::Decode(sent) = &out[1].message else {
        panic!()
    };
    assert!(sent.off_air);
    planner.begin_session(true);
    let mut replay = decode("ft8", 14_074_000, Mode::Ft8, "CQ JA1ABC PM95");
    replay.provenance = Provenance::Replay;
    let out = planner.decode(&replay);
    let Message::Decode(sent) = &out[1].message else {
        panic!()
    };
    assert!(sent.off_air);
}

#[test]
fn reconfiguring_closes_old_identities_at_the_old_target() {
    let mut planner = Planner::default();
    planner.configure(Some(config(target())));
    planner.decode(&decode("ft8", 14_074_000, Mode::Ft8, "CQ JA1ABC PM95"));

    let mut station = config(target());
    station.de_grid = "OJ11xi".into();
    let out = planner.configure(Some(station.clone()));
    assert_eq!(kinds(&out), pairs(&[("TDIGI", 0), ("TDIGI", 1)]));

    let mut moved = station.clone();
    moved.target = "239.255.0.1:2238".parse().unwrap();
    moved.client_id = "SHACK".into();
    let out = planner.configure(Some(moved.clone()));
    assert_eq!(
        kinds(&out),
        pairs(&[("TDIGI", 6), ("SHACK", 0), ("SHACK", 1)])
    );
    assert_eq!(out[0].target, target());
    assert!(out[1..].iter().all(|o| o.target == moved.target));

    let off = planner.configure(None);
    assert_eq!(kinds(&off), pairs(&[("SHACK", 6)]));
    assert!(planner.heartbeat().is_empty());
}

#[test]
fn multicast_socket_uses_configured_ttl() {
    let socket = open_socket("239.255.0.1:2237".parse().unwrap(), 4).unwrap();
    assert_eq!(socket.multicast_ttl_v4().unwrap(), 4);
    assert!(socket.multicast_loop_v4().unwrap());
    let unicast = open_socket(target(), 4).unwrap();
    assert!(unicast.local_addr().unwrap().is_ipv4());
}

fn receive(socket: &UdpSocket) -> Vec<u8> {
    let mut buffer = [0u8; 65_536];
    let (len, _) = socket
        .recv_from(&mut buffer)
        .expect("datagram before timeout");
    buffer[..len].to_vec()
}

fn header(bytes: &[u8]) -> (u32, u32, String) {
    let word = |at: usize| u32::from_be_bytes(bytes[at..at + 4].try_into().unwrap());
    assert_eq!(word(0), 0xADBC_CBDA);
    let len = word(12) as usize;
    (
        word(4),
        word(8),
        String::from_utf8(bytes[16..16 + len].to_vec()).unwrap(),
    )
}

#[derive(Default)]
struct TestSender {
    planner: Planner,
    stats: Mutex<WsjtxStatus>,
    sent: Vec<Vec<u8>>,
    fail_once: Option<(&'static str, u32, std::io::Result<usize>)>,
}

impl TestSender {
    fn enabled() -> Self {
        let mut sender = Self::default();
        sender.send(|p| p.configure(Some(config(target()))));
        sender
    }

    fn fail_next(&mut self, id: &'static str, kind: u32) {
        self.fail_once = Some((id, kind, Err(std::io::Error::other("offline"))));
    }

    fn send(&mut self, plan: impl FnOnce(&mut Planner) -> Vec<Outgoing>) {
        let outgoing = plan(&mut self.planner);
        send_all(&mut self.planner, outgoing, &self.stats, |bytes, addr| {
            assert_eq!(addr, target());
            let (_, kind, id) = header(bytes);
            if let Some((_, _, result)) = self
                .fail_once
                .take_if(|(client, message, _)| id == *client && kind == *message)
            {
                return result;
            }
            self.sent.push(bytes.to_vec());
            Ok(bytes.len())
        });
    }

    fn kinds(&self) -> Vec<(String, u32)> {
        self.sent
            .iter()
            .map(|bytes| {
                let (_, kind, id) = header(bytes);
                (id, kind)
            })
            .collect()
    }

    fn counts(&self) -> (u64, u64, u64) {
        let stats = self.stats.lock().unwrap();
        (stats.sent, stats.errors, stats.dropped)
    }
}

fn status_dial(bytes: &[u8]) -> u64 {
    let (_, kind, id) = header(bytes);
    assert_eq!(kind, encode::STATUS);
    let start = 16 + id.len();
    u64::from_be_bytes(bytes[start..start + 8].try_into().unwrap())
}

#[test]
fn failed_retune_status_drops_only_its_decode_and_retries_before_the_next() {
    let mut sender = TestSender::enabled();
    sender.send(|p| p.slice("a", 21_074_000, Mode::Ft8));
    sender.send(|p| p.slice("b", 7_074_000, Mode::Ft8));
    let initial = sender.sent.len();
    assert_eq!(status_dial(sender.sent.last().unwrap()), 7_074_000);
    sender.stats.get_mut().unwrap().last_send_utc = Some(123);
    sender.fail_next("TDIGI-2", encode::STATUS);
    sender.send(|p| p.decode(&decode("b", 14_074_000, Mode::Ft8, "CQ LOST")));
    assert_eq!(sender.counts(), (initial as u64, 1, 1));
    assert_eq!(sender.stats.lock().unwrap().last_send_utc, Some(123));

    sender.send(|p| p.decode(&decode("a", 21_074_000, Mode::Ft8, "CQ OTHER")));
    sender.send(|p| p.decode(&decode("b", 14_074_000, Mode::Ft8, "CQ NEXT")));
    sender.send(|p| p.decode(&decode("b", 14_074_000, Mode::Ft8, "CQ AGAIN")));
    let received: Vec<_> = sender.sent[initial..]
        .iter()
        .filter(|bytes| header(bytes).1 != encode::HEARTBEAT)
        .collect();
    assert_eq!(received.len(), 4);
    let other = parse_decode(received[0]).unwrap().unwrap();
    assert_eq!(
        (other.id.as_str(), other.message.as_str()),
        ("TDIGI", "CQ OTHER")
    );
    assert_eq!(header(received[1]).2, "TDIGI-2");
    assert_eq!(status_dial(received[1]), 14_074_000);
    for (bytes, text) in received[2..].iter().zip(["CQ NEXT", "CQ AGAIN"]) {
        let decoded = parse_decode(bytes).unwrap().unwrap();
        assert_eq!(
            (decoded.id.as_str(), decoded.message.as_str()),
            ("TDIGI-2", text)
        );
    }
    assert_eq!(sender.counts(), (sender.sent.len() as u64, 1, 1));
    assert_eq!(
        sender.stats.lock().unwrap().last_error.as_deref(),
        Some("offline")
    );
}

#[test]
fn short_status_on_heartbeat_invalidates_only_the_affected_receiver() {
    let mut sender = TestSender::enabled();
    sender.send(|p| p.slice("a", 7_074_000, Mode::Ft8));
    sender.send(|p| p.slice("b", 14_074_000, Mode::Ft8));
    let initial = sender.sent.len();
    sender.fail_once = Some(("TDIGI", encode::STATUS, Ok(1)));
    sender.send(Planner::heartbeat);
    assert_eq!(sender.counts(), (initial as u64 + 3, 1, 0));
    assert_eq!(
        sender.stats.lock().unwrap().last_error,
        Some(format!(
            "WSJT-X UDP sent 1 of {} bytes",
            sender.sent[1].len()
        ))
    );
    sender.send(|p| p.decode(&decode("b", 14_074_000, Mode::Ft8, "CQ OTHER")));
    sender.send(|p| p.decode(&decode("a", 7_074_000, Mode::Ft8, "CQ NEXT")));
    assert_eq!(
        &sender.kinds()[initial..],
        pairs(&[
            ("TDIGI", 0),
            ("TDIGI-2", 0),
            ("TDIGI-2", 1),
            ("TDIGI-2", 2),
            ("TDIGI", 1),
            ("TDIGI", 2),
        ])
    );
    assert_eq!(status_dial(&sender.sent[initial + 2]), 14_074_000);
    assert_eq!(status_dial(&sender.sent[initial + 4]), 7_074_000);
    assert_eq!(sender.counts(), (initial as u64 + 6, 1, 0));
}

#[test]
fn heartbeat_and_decode_errors_do_not_discard_a_successful_status() {
    let mut sender = TestSender::enabled();
    sender.send(|p| p.slice("a", 7_074_000, Mode::Ft8));
    sender.fail_next("TDIGI", encode::HEARTBEAT);
    sender.send(Planner::heartbeat);
    let record = decode("a", 7_074_000, Mode::Ft8, "CQ JA1ABC PM95");
    sender.fail_next("TDIGI", encode::DECODE);
    sender.send(|p| p.decode(&record));
    sender.send(|p| p.decode(&record));
    assert_eq!(
        sender.kinds(),
        pairs(&[("TDIGI", 0), ("TDIGI", 1), ("TDIGI", 1), ("TDIGI", 2)])
    );
    assert_eq!(sender.counts(), (4, 2, 0));
}

#[test]
fn oversized_status_suppresses_each_decode_but_the_exact_limit_fits() {
    let send_twice = |name_len| {
        let mut sender = TestSender::enabled();
        let slice = "a".repeat(name_len);
        let record = decode(&slice, 14_074_000, Mode::Ft8, "CQ JA1ABC PM95");
        sender.send(|p| p.decode(&record));
        sender.send(|p| p.decode(&record));
        sender
    };
    let fits = send_twice(65_401);
    assert_eq!(fits.sent[1].len(), encode::MAX_DATAGRAM);
    assert_eq!(status_dial(&fits.sent[1]), 14_074_000);
    assert_eq!(
        fits.kinds(),
        pairs(&[("TDIGI", 0), ("TDIGI", 1), ("TDIGI", 2), ("TDIGI", 2)])
    );
    assert_eq!(fits.counts(), (4, 0, 0));

    let oversized = send_twice(65_402);
    assert_eq!(oversized.kinds(), pairs(&[("TDIGI", 0)]));
    assert_eq!(oversized.counts(), (1, 2, 2));
    assert_eq!(
        oversized.stats.lock().unwrap().last_error,
        Some(encode::EncodeError::TooLarge(encode::MAX_DATAGRAM + 1).to_string())
    );
}

#[test]
fn loopback_datagrams_arrive_intact_and_in_order() {
    let listener = UdpSocket::bind("127.0.0.1:0").unwrap();
    listener
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let broadcaster = Broadcaster::with_interval(Duration::from_millis(1000));
    // Off: events are ignored and no worker is started.
    broadcaster.on_event(&SessionEvent::Decode(ReceiveRecord::Digital(decode(
        "ft8",
        14_074_000,
        Mode::Ft8,
        "CQ IGNORED",
    ))));
    assert!(broadcaster.log_qso(qso()).is_err());

    broadcaster.configure(Some(config(listener.local_addr().unwrap())));
    broadcaster.begin_session(true);
    broadcaster.on_event(&SessionEvent::SliceState(SliceState {
        slice: "ft8".into(),
        mode: Mode::Ft8,
        phase: SlicePhase::Capturing,
        receiver_id: "default".into(),
        session_id: 1,
        rf_epoch: 0,
        dial_hz: 14_074_000,
        offset_hz: Some(0),
    }));
    broadcaster.on_event(&SessionEvent::DecodeInEpoch {
        context: RfContext {
            receiver_id: "default".into(),
            session_id: 1,
            rf_epoch: 0,
            slice_id: "ft8".into(),
        },
        record: ReceiveRecord::Digital(decode("ft8", 14_074_000, Mode::Ft8, "CQ JA1ABC PM95")),
    });
    broadcaster.log_qso(qso()).unwrap();

    let beat = receive(&listener);
    assert_eq!(header(&beat), (2, 0, "TDIGI".into()));
    assert_eq!(&beat[21..25], &3u32.to_be_bytes(), "max schema");
    let status = receive(&listener);
    assert_eq!(header(&status), (2, 1, "TDIGI".into()));
    assert_eq!(&status[21..29], &14_074_000u64.to_be_bytes());
    let decoded = parse_decode(&receive(&listener)).unwrap().unwrap();
    assert_eq!(decoded.id, "TDIGI");
    assert_eq!(decoded.message, "CQ JA1ABC PM95");
    assert_eq!(
        (decoded.snr_db, decoded.df_hz, decoded.time_ms),
        (-11, 1022, 14_415_000)
    );
    assert_eq!(decoded.off_air, Some(false));
    let logged = receive(&listener);
    assert_eq!(header(&logged).1, 5);
    assert!(logged.windows(6).any(|w| w == b"JA1ABC"));
    let adif = receive(&listener);
    assert_eq!(header(&adif).1, 12);
    let text = String::from_utf8_lossy(&adif[21..]);
    assert!(
        text.contains("<call:6>JA1ABC <gridsquare:4>PM95 <mode:3>FT8"),
        "{text}"
    );
    assert!(text.ends_with("<eor>"), "{text}");

    // The periodic heartbeat repeats the status so a late listener learns the dial.
    assert_eq!(header(&receive(&listener)).1, 0);
    assert_eq!(header(&receive(&listener)).1, 1);

    broadcaster.configure(None);
    let mut received = 7;
    loop {
        let (_, kind, id) = header(&receive(&listener));
        received += 1;
        if kind == 6 {
            assert_eq!(id, "TDIGI");
            break;
        }
        assert!(matches!(kind, 0 | 1), "unexpected type {kind}");
    }
    // The worker counts a datagram just after handing it to the socket.
    let deadline = Instant::now() + Duration::from_secs(2);
    while broadcaster.status().sent < received && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(10));
    }
    let status = broadcaster.status();
    assert!(!status.enabled);
    assert_eq!(status.sent, received, "{status:?}");
    assert_eq!((status.errors, status.dropped), (0, 0));
    assert!(status.last_send_utc.is_some());
}
