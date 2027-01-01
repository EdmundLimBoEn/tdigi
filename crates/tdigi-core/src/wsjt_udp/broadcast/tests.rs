use super::*;
use crate::{
    decoder::Provenance,
    radio::{CentreProvenance, RetuneOutcome},
    session::{ReceiveRecord, RfContext, SessionEvent, SlicePhase, SliceState},
    source::SourceInfo,
    wsjt_udp::parse_decode,
};
use std::net::UdpSocket;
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
        lower_sideband: false,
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

fn slice_event(slice: &str, dial_hz: i64, mode: Mode) -> SessionEvent {
    SessionEvent::SliceState(SliceState {
        slice: slice.into(),
        mode,
        phase: SlicePhase::Capturing,
        receiver_id: "default".into(),
        session_id: 1,
        rf_epoch: 0,
        dial_hz,
        offset_hz: Some(0),
    })
}

fn retuned() -> SessionEvent {
    SessionEvent::BandRetuned(RetuneOutcome {
        info: SourceInfo {
            rate_hz: 240_000,
            rf_center_hz: 7_050_000,
            start_utc: datetime!(2026-12-13 04:00:15 UTC),
        },
        provenance: CentreProvenance::Verified,
        discarded_samples: 0,
    })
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
        qsl_sent: String::new(),
        qsl_received: String::new(),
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

fn assert_logged_client(planner: &mut Planner, contact: &LoggedQso, id: &str) {
    let headers: Vec<_> = planner
        .logged(contact)
        .iter()
        .map(|out| header(&encode::encode(&out.id, &out.message).unwrap()))
        .collect();
    assert_eq!(
        headers,
        [(2, 5, id.to_owned()), (2, 12, id.to_owned())],
        "{contact:?}"
    );
}

#[test]
fn logged_packets_follow_the_contact_band_in_either_slice_order() {
    let mut forty = qso();
    forty.tx_frequency_hz = 7_075_022;
    for (first, second, twenty_id, forty_id) in [
        (14_074_000, 7_074_000, "TDIGI", "TDIGI-2"),
        (7_074_000, 14_074_000, "TDIGI-2", "TDIGI"),
    ] {
        let mut planner = Planner::default();
        planner.configure(Some(config(target())));
        planner.begin_session(true);
        planner.slice("a", first, Mode::Ft8);
        planner.slice("b", second, Mode::Ft8);

        assert_logged_client(&mut planner, &qso(), twenty_id);
        assert_logged_client(&mut planner, &forty, forty_id);
    }
}

#[test]
fn logged_packets_keep_the_first_mode_match_for_unknown_or_ambiguous_bands() {
    let mut planner = Planner::default();
    planner.configure(Some(config(target())));
    planner.slice("a", 14_073_000, Mode::Ft8);
    planner.slice("b", 12_000_000, Mode::Ft8);
    let mut unknown = qso();
    unknown.tx_frequency_hz = 12_001_022;
    assert_logged_client(&mut planner, &unknown, "TDIGI");

    planner.slice("b", 14_074_000, Mode::Ft8);
    assert_logged_client(&mut planner, &qso(), "TDIGI");

    // Both 20 m candidates now come after the first FT8 slice.
    planner.slice("a", 7_074_000, Mode::Ft8);
    planner.slice("c", 14_075_000, Mode::Ft8);
    assert_logged_client(&mut planner, &qso(), "TDIGI");
}

#[test]
fn logged_packets_fall_back_to_mode_then_the_configured_id() {
    let mut planner = Planner::default();
    planner.configure(Some(config(target())));
    planner.slice("a", 14_080_000, Mode::Ft4);
    planner.slice("b", 7_074_000, Mode::Ft8);
    assert_logged_client(&mut planner, &qso(), "TDIGI-2");

    let mut cw = qso();
    cw.mode = Mode::Cw;
    cw.tx_frequency_hz = 7_030_000;
    assert_logged_client(&mut planner, &cw, "TDIGI");
}

#[test]
fn wsjtx_unicode_client_ids_keep_their_utf8_wire_lengths_and_slice_suffixes() {
    let id = "📻".repeat(32);
    let settings = Settings::parse(&format!(
        "version: 1\nswl: true\nreporting:\n  wsjtx_udp: {{enabled: true, client_id: ' \u{feff}{id}'}}\n"
    ))
    .unwrap();
    let mut planner = Planner::default();
    planner.configure(Config::from_settings(&settings));
    planner.begin_session(true);
    for (slice, expected, len) in [
        ("first", id.clone(), 128_u32),
        ("second", format!("{id}-2"), 130),
    ] {
        let batch = planner.decode(&decode(slice, 14_074_000, Mode::Ft8, "CQ JA1ABC PM95"));
        let packet = batch
            .iter()
            .find(|p| matches!(p.message, Message::Decode(_)))
            .unwrap();
        let wire = encode::encode(&packet.id, &packet.message).unwrap();
        assert_eq!(wire[12..16], len.to_be_bytes());
        assert_eq!(parse_decode(&wire).unwrap().unwrap().id, expected);
    }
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
    assert_eq!(
        kinds(&planner.slice("ft8", 14_074_000, Mode::Ft8)),
        pairs(&[("TDIGI", 1)])
    );
    let ft4 = planner.decode(&decode("ft4", 14_080_000, Mode::Ft4, "CQ W1AW FN31"));
    assert_eq!(
        kinds(&ft4),
        pairs(&[("TDIGI-2", 0), ("TDIGI-2", 1), ("TDIGI-2", 2)])
    );
    let Message::Decode(sent) = &ft4[2].message else {
        panic!()
    };
    assert_eq!(sent.mode, "+");
    assert!(planner.slice("ft4", 14_080_000, Mode::Ft4).is_empty());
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
fn initial_heartbeat_only_on_new_slice_or_session() {
    let mut planner = Planner::default();
    planner.configure(Some(config(target())));
    assert!(planner.begin_session(true).is_empty());
    let start = |planner: &mut Planner| {
        assert_eq!(
            kinds(&planner.slice("ft8", 14_074_000, Mode::Ft8)),
            pairs(&[("TDIGI", 1)])
        );
        assert_eq!(
            kinds(&planner.slice("ft4", 14_080_000, Mode::Ft4)),
            pairs(&[("TDIGI-2", 0), ("TDIGI-2", 1)])
        );
    };
    start(&mut planner);
    assert!(planner.slice("ft4", 14_080_000, Mode::Ft4).is_empty());
    assert_eq!(
        kinds(&planner.slice("ft4", 7_047_500, Mode::Ft4)),
        pairs(&[("TDIGI-2", 1)])
    );
    assert_eq!(
        kinds(&planner.slice("ft4", 7_047_500, Mode::Ft8)),
        pairs(&[("TDIGI-2", 1)])
    );
    // Starting over without an intervening End also closes the base ID.
    assert_eq!(
        kinds(&planner.begin_session(false)),
        pairs(&[("TDIGI", 6), ("TDIGI-2", 6), ("TDIGI", 0)])
    );
    start(&mut planner);
}

#[test]
fn receiver_drop_retires_all_its_modes_without_renumbering_a_sibling() {
    let mut planner = Planner::default();
    planner.configure(Some(config(target())));
    planner.begin_session(true);
    planner.slice("kiwi1-ft4", 14_080_000, Mode::Ft4);
    planner.slice("kiwi2-ft8", 7_074_000, Mode::Ft8);
    planner.slice("kiwi1-ft8", 14_074_000, Mode::Ft8);

    assert_eq!(
        kinds(&planner.end_receiver(0, true)),
        pairs(&[("TDIGI", 6), ("TDIGI-3", 6), ("TDIGI", 0)])
    );
    assert!(planner.end_receiver(0, true).is_empty());
    assert_eq!(
        kinds(&planner.heartbeat()),
        pairs(&[("TDIGI", 0), ("TDIGI-2", 0), ("TDIGI-2", 1)])
    );

    // The reconnect has a narrower passband. FT4 is gone and FT8 has a new dial.
    let first = planner.decode(&decode("kiwi1-ft8", 3_573_000, Mode::Ft8, "CQ K1ABC FN42"));
    assert_eq!(kinds(&first), pairs(&[("TDIGI", 1), ("TDIGI", 2)]));
    let Message::Status(status) = &first[0].message else {
        panic!()
    };
    assert_eq!(status.dial_hz, 3_573_000);
    let other = planner.decode(&decode("kiwi2-ft8", 7_074_000, Mode::Ft8, "CQ W1AW FN31"));
    assert_eq!(kinds(&other), pairs(&[("TDIGI-2", 2)]));
    assert_eq!(
        kinds(&planner.end_receiver(1, true)),
        pairs(&[("TDIGI-2", 6)])
    );
    assert_eq!(planner.clients(), ["TDIGI"]);
}

#[test]
fn a_full_queue_closes_after_the_last_decode_even_without_another_submission() {
    let socket = local_receiver();
    let broadcaster = Broadcaster::with_interval(Duration::from_millis(500));
    let (tx, rx) = mpsc::sync_channel(1);
    hold_worker(&broadcaster, tx);
    broadcaster.configure(Some(config(socket.local_addr().unwrap())));
    broadcaster.begin_session(true);
    for _ in 0..QUEUE - 3 {
        broadcaster.on_event(&slice_event("kiwi2-ft8", 7_074_000, Mode::Ft8));
    }
    broadcaster.on_event(&SessionEvent::Decode(ReceiveRecord::Digital(decode(
        "kiwi1-ft4",
        14_080_000,
        Mode::Ft4,
        "CQ K1ABC FN42",
    ))));
    assert_eq!(broadcaster.outbox.lock().unwrap().commands.len(), QUEUE);
    // A healthy sibling can be quiet while the other receiver disconnects.
    broadcaster.end_receiver(0);
    broadcaster.end_receiver(0);
    let outbox = broadcaster.outbox.clone();
    let interval = broadcaster.interval;
    let worker = thread::spawn(move || run(Planner::default(), rx, outbox, interval));
    assert_heartbeat(&receive(&socket), "TDIGI");
    assert_status(&receive(&socket), "TDIGI", 7_074_000);
    assert_heartbeat(&receive(&socket), "TDIGI-2");
    assert_status(&receive(&socket), "TDIGI-2", 14_080_000);
    let decoded = parse_decode(&receive(&socket)).unwrap().unwrap();
    assert_eq!(decoded.message, "CQ K1ABC FN42");
    assert_eq!(decoded.id, "TDIGI-2");
    assert_eq!(header(&receive(&socket)), (2, 6, "TDIGI-2".into()));
    assert_heartbeat(&receive(&socket), "TDIGI");
    assert_status(&receive(&socket), "TDIGI", 7_074_000);
    assert_eq!(broadcaster.status().dropped, 0);
    drop(broadcaster);
    worker.join().unwrap();
}

#[test]
fn a_retirement_cannot_take_the_only_space_left_for_disable() {
    let broadcaster = Broadcaster::default();
    let (tx, _rx) = mpsc::sync_channel(1);
    hold_worker(&broadcaster, tx);
    broadcaster.configure(Some(config(target())));
    for _ in 0..QUEUE - 2 {
        broadcaster.on_event(&slice_event("kiwi1-ft4", 14_080_000, Mode::Ft4));
    }
    broadcaster.end_receiver(0);
    broadcaster.configure(None);
    assert!(!broadcaster.status().enabled);
    assert_eq!(broadcaster.status().dropped, (QUEUE - 2) as u64);
    let mut outbox = broadcaster.outbox.lock().unwrap();
    assert!(matches!(outbox.pop(), Some(Command::Configure(None))));
    assert!(outbox.pop().is_none());
}

#[test]
fn listener_switch_carries_only_receivers_still_connected() {
    let old = local_receiver();
    let new = local_receiver();
    let mut planner = Planner::default();
    let initial = config(old.local_addr().unwrap());
    planner.configure(Some(initial.clone()));
    planner.begin_session(true);
    planner.slice("kiwi1-ft8", 14_074_000, Mode::Ft8);
    planner.slice("kiwi2-ft8", 7_074_000, Mode::Ft8);
    let broadcaster = Broadcaster::default();
    let (tx, rx) = mpsc::sync_channel(1);
    hold_worker(&broadcaster, tx);
    broadcaster.configure(Some(initial));
    broadcaster.on_event(&slice_event("kiwi1-ft4", 14_080_000, Mode::Ft4));
    broadcaster.end_receiver(0);
    broadcaster.configure(Some(config(new.local_addr().unwrap())));
    assert_eq!(broadcaster.status().dropped, 1);
    let outbox = broadcaster.outbox.clone();
    drop(broadcaster);
    run(planner, rx, outbox, HEARTBEAT_INTERVAL);

    for id in ["TDIGI", "TDIGI-2"] {
        assert_eq!(header(&receive(&old)), (2, 6, id.into()));
    }
    assert_heartbeat(&receive(&new), "TDIGI");
    assert_status(&receive(&new), "TDIGI", 7_074_000);
    assert_eq!(header(&receive(&new)), (2, 6, "TDIGI".into()));
}

#[test]
fn a_closed_base_stays_available_for_logging_and_reused_ids_get_a_heartbeat() {
    let mut planner = Planner::default();
    planner.configure(Some(config(target())));
    planner.begin_session(true);
    planner.slice("kiwi1-ft4", 14_080_000, Mode::Ft4);
    planner.slice("kiwi2-ft8", 7_074_000, Mode::Ft8);
    assert_eq!(
        kinds(&planner.end_receiver(0, true)),
        pairs(&[("TDIGI", 6), ("TDIGI", 0)])
    );
    let mut logged = qso();
    logged.mode = Mode::Ft4;
    assert_eq!(
        kinds(&planner.logged(&logged)),
        pairs(&[("TDIGI", 5), ("TDIGI", 12)])
    );
    assert_eq!(planner.clients(), ["TDIGI", "TDIGI-2"]);
    assert_eq!(
        kinds(&planner.end_receiver(1, true)),
        pairs(&[("TDIGI-2", 6)])
    );
    planner.slice("kiwi1-ft4", 7_047_500, Mode::Ft4);
    let returning = planner.slice("kiwi2-ft8", 3_573_000, Mode::Ft8);
    assert_eq!(kinds(&returning), pairs(&[("TDIGI-2", 0), ("TDIGI-2", 1)]));
    assert_eq!(
        kinds(&planner.configure(None)),
        pairs(&[("TDIGI", 6), ("TDIGI-2", 6)])
    );
}

#[test]
fn receiver_drop_skips_an_unannounced_id_and_retries_its_heartbeat_on_reuse() {
    let mut planner = Planner::default();
    planner.configure(Some(config(target())));
    planner.slice("kiwi1-ft8", 14_074_000, Mode::Ft8);
    planner.slice("kiwi2-ft4", 7_047_500, Mode::Ft4);
    planner.heartbeat_result("TDIGI-2", false);
    assert!(planner.end_receiver(1, true).is_empty());
    assert_eq!(planner.clients(), ["TDIGI"]);
    assert_eq!(
        kinds(&planner.slice("kiwi2-ft4", 7_047_500, Mode::Ft4)),
        pairs(&[("TDIGI-2", 0), ("TDIGI-2", 1)])
    );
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
fn changing_client_id_and_ttl_keeps_each_close_at_the_old_ttl() {
    let group = "239.255.0.1:2237".parse().unwrap();
    for (old_ttl, new_ttl) in [(7, 1), (1, 7)] {
        let mut planner = Planner::default();
        let mut settings = config(group);
        settings.multicast_ttl = old_ttl;
        planner.configure(Some(settings.clone()));
        planner.begin_session(true);
        planner.slice("ft8", 14_074_000, Mode::Ft8);
        planner.slice("ft4", 14_080_000, Mode::Ft4);

        settings.client_id = "SHACK".into();
        settings.multicast_ttl = new_ttl;
        let out = planner.configure(Some(settings));
        assert!(out.iter().all(|o| o.target == group));
        assert_eq!(
            out.iter()
                .map(|o| (o.id.as_str(), o.message.kind(), o.multicast_ttl))
                .collect::<Vec<_>>(),
            [
                ("TDIGI", 6, old_ttl),
                ("TDIGI-2", 6, old_ttl),
                ("SHACK", 0, new_ttl),
                ("SHACK-2", 0, new_ttl),
                ("SHACK", 1, new_ttl),
                ("SHACK-2", 1, new_ttl),
            ]
        );
    }
}

#[test]
fn changing_only_ttl_refreshes_the_same_client_and_updates_its_close() {
    let mut planner = Planner::default();
    let mut settings = config("239.255.0.1:2237".parse().unwrap());
    planner.configure(Some(settings.clone()));
    planner.slice("ft8", 14_074_000, Mode::Ft8);

    settings.multicast_ttl = 4;
    let refresh = planner.configure(Some(settings));
    assert_eq!(kinds(&refresh), pairs(&[("TDIGI", 0), ("TDIGI", 1)]));
    assert!(refresh.iter().all(|o| o.multicast_ttl == 4));

    let off = planner.configure(None);
    assert_eq!(kinds(&off), pairs(&[("TDIGI", 6)]));
    assert_eq!(off[0].multicast_ttl, 4);
}

#[test]
fn reconfiguring_closes_old_identities_at_the_old_target() {
    let mut planner = Planner::default();
    planner.configure(Some(config(target())));
    planner.decode(&decode("ft8", 14_074_000, Mode::Ft8, "CQ JA1ABC PM95"));
    planner.slice("ft4", 14_080_000, Mode::Ft4);

    let mut station = config(target());
    station.de_grid = "OJ11xi".into();
    let out = planner.configure(Some(station.clone()));
    assert_eq!(
        kinds(&out),
        pairs(&[("TDIGI", 0), ("TDIGI-2", 0), ("TDIGI", 1), ("TDIGI-2", 1)])
    );
    assert!(planner.configure(Some(station.clone())).is_empty());

    let mut moved = station.clone();
    moved.target = "239.255.0.1:2238".parse().unwrap();
    moved.client_id = "SHACK".into();
    let out = planner.configure(Some(moved.clone()));
    assert_eq!(
        kinds(&out),
        pairs(&[
            ("TDIGI", 6),
            ("TDIGI-2", 6),
            ("SHACK", 0),
            ("SHACK-2", 0),
            ("SHACK", 1),
            ("SHACK-2", 1)
        ])
    );
    assert!(out[..2].iter().all(|o| o.target == target()));
    assert!(out[2..].iter().all(|o| o.target == moved.target));
    assert!(planner.slice("ft4", 14_080_000, Mode::Ft4).is_empty());
    assert_eq!(
        kinds(&planner.slice("40m", 7_074_000, Mode::Ft8)),
        pairs(&[("SHACK-3", 0), ("SHACK-3", 1)])
    );

    let off = planner.configure(None);
    assert_eq!(
        kinds(&off),
        pairs(&[("SHACK", 6), ("SHACK-2", 6), ("SHACK-3", 6)])
    );
    assert!(planner.heartbeat().is_empty());
}

#[test]
fn mapped_ipv4_multicast_applies_the_saved_ttl_to_the_socket() {
    let settings = Settings::parse(
        r#"version: 1
swl: true
reporting:
  wsjtx_udp: {enabled: true, host: "::ffff:239.255.0.1", multicast_ttl: 7}
"#,
    )
    .unwrap();
    let config = Config::from_settings(&settings).unwrap();
    let socket = open_socket(config.target, config.multicast_ttl).unwrap();
    assert!(socket.local_addr().unwrap().is_ipv4());
    assert_eq!(socket.multicast_ttl_v4().unwrap(), 7);
    assert!(socket.multicast_loop_v4().unwrap());
}

#[test]
fn multicast_socket_uses_configured_ttl() {
    let socket = open_socket("239.255.0.1:2237".parse().unwrap(), 4).unwrap();
    assert_eq!(socket.multicast_ttl_v4().unwrap(), 4);
    assert!(socket.multicast_loop_v4().unwrap());
    let unicast = open_socket(target(), 4).unwrap();
    assert!(unicast.local_addr().unwrap().is_ipv4());
}

#[test]
fn replay_retune_preserves_off_air_and_finish_drains_through_close() {
    let listener = local_receiver();
    let broadcaster = Broadcaster::with_interval(Duration::from_secs(60));
    broadcaster.configure(Some(config(listener.local_addr().unwrap())));
    broadcaster.begin_session(false);
    broadcaster.on_event(&SessionEvent::BandRetuned(RetuneOutcome {
        info: SourceInfo {
            rate_hz: 240_000,
            rf_center_hz: 7_050_000,
            start_utc: datetime!(2026-12-13 04:00:15 UTC),
        },
        provenance: CentreProvenance::Verified,
        discarded_samples: 0,
    }));
    // Even a live-labelled record must stay off air in a replay session.
    let mut record = decode("ft8", 7_074_000, Mode::Ft8, "CQ JA1ABC PM95");
    record.off_air = Some(false);
    broadcaster.on_event(&SessionEvent::Decode(ReceiveRecord::Digital(
        record.clone(),
    )));
    record.lower_sideband = true;
    broadcaster.on_event(&SessionEvent::Decode(ReceiveRecord::Digital(record)));
    let status = broadcaster.finish(Duration::from_secs(2)).unwrap();
    assert!(!status.enabled && status.target.is_none() && status.clients.is_empty());
    assert_eq!((status.sent, status.dropped, status.errors), (4, 0, 0));
    assert_heartbeat(&receive(&listener), "TDIGI");
    assert_status(&receive(&listener), "TDIGI", 7_074_000);
    let sent = parse_decode(&receive(&listener)).unwrap().unwrap();
    assert_eq!(sent.off_air, Some(true));
    assert_eq!(header(&receive(&listener)), (2, 6, "TDIGI".into()));
}

#[test]
fn loopback_band_retune_retires_old_slices_after_their_last_decode() {
    let listener = UdpSocket::bind("127.0.0.1:0").unwrap();
    listener
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let broadcaster = Broadcaster::with_interval(Duration::from_secs(60));
    broadcaster.configure(Some(config(listener.local_addr().unwrap())));
    broadcaster.begin_session(true);
    let slice = |name: &str, mode, dial_hz, rf_epoch| SliceState {
        slice: name.into(),
        mode,
        phase: SlicePhase::Capturing,
        receiver_id: "default".into(),
        session_id: 1,
        rf_epoch,
        dial_hz,
        offset_hz: None,
    };
    let send_decode = |state: &SliceState, message: &str| {
        broadcaster.on_event(&SessionEvent::DecodeInEpoch {
            context: RfContext {
                receiver_id: state.receiver_id.clone(),
                session_id: state.session_id,
                rf_epoch: state.rf_epoch,
                slice_id: state.slice.clone(),
            },
            record: ReceiveRecord::Digital(decode(
                &state.slice,
                state.dial_hz,
                state.mode,
                message,
            )),
        });
    };
    let ft8 = slice("ft8", Mode::Ft8, 14_074_000, 0);
    let ft4 = slice("ft4", Mode::Ft4, 14_080_000, 0);
    for (state, id) in [(&ft8, "TDIGI"), (&ft4, "TDIGI-2")] {
        broadcaster.on_event(&SessionEvent::SliceState(state.clone()));
        let mut packet = header(&receive(&listener));
        if packet.1 == 0 {
            assert_eq!(packet.2, id);
            packet = header(&receive(&listener));
        }
        assert_eq!(packet, (2, 1, id.into()));
    }

    broadcaster.on_event(&SessionEvent::BandRetuneRejected(
        "unsupported centre".into(),
    ));
    for phase in [SlicePhase::Gap, SlicePhase::CaptureEnded] {
        for state in [&ft8, &ft4] {
            broadcaster.on_event(&SessionEvent::SliceState(SliceState {
                phase,
                rf_epoch: 1,
                ..state.clone()
            }));
        }
    }
    send_decode(&ft4, "CQ W1AW FN31");
    broadcaster.on_event(&retuned());
    let next = slice("ft8", Mode::Ft8, 7_074_000, 1);
    broadcaster.on_event(&SessionEvent::SliceState(next.clone()));
    send_decode(&next, "CQ JA1ABC PM95");

    let drained = parse_decode(&receive(&listener)).unwrap().unwrap();
    assert_eq!(drained.id, "TDIGI-2");
    assert_eq!(drained.message, "CQ W1AW FN31");
    assert_eq!(drained.off_air, Some(false));
    let mut closed = [header(&receive(&listener)), header(&receive(&listener))];
    closed.sort_unstable();
    assert_eq!(closed, [(2, 6, "TDIGI".into()), (2, 6, "TDIGI-2".into())]);
    assert_eq!(header(&receive(&listener)), (2, 0, "TDIGI".into()));
    let status = receive(&listener);
    assert_eq!(header(&status), (2, 1, "TDIGI".into()));
    assert_eq!(&status[21..29], &7_074_000u64.to_be_bytes());
    let decoded = parse_decode(&receive(&listener)).unwrap().unwrap();
    assert_eq!(decoded.id, "TDIGI");
    assert_eq!(decoded.message, "CQ JA1ABC PM95");
    assert_eq!(decoded.off_air, Some(false));
    assert_eq!(broadcaster.status().clients, ["TDIGI"]);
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
    outbox: Mutex<Outbox>,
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
        send_datagrams(
            &mut self.planner,
            outgoing,
            &self.outbox,
            |bytes, packet| {
                assert_eq!(packet.target, target());
                let (_, kind, id) = header(bytes);
                if let Some((_, _, result)) = self
                    .fail_once
                    .take_if(|(client, message, _)| id == *client && kind == *message)
                {
                    return result.map(Some);
                }
                self.sent.push(bytes.to_vec());
                Ok(Some(bytes.len()))
            },
        );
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
        let stats = &self.outbox.lock().unwrap().status;
        (stats.sent, stats.errors, stats.dropped)
    }
}

#[test]
fn failed_retune_status_drops_only_its_decode_and_retries_before_the_next() {
    let mut sender = TestSender::enabled();
    sender.send(|p| p.slice("a", 21_074_000, Mode::Ft8));
    sender.send(|p| p.slice("b", 7_074_000, Mode::Ft8));
    let initial = sender.sent.len();
    assert_status(sender.sent.last().unwrap(), "TDIGI-2", 7_074_000);
    sender.outbox.get_mut().unwrap().status.last_send_utc = Some(123);
    sender.fail_next("TDIGI-2", encode::STATUS);
    sender.send(|p| p.decode(&decode("b", 14_074_000, Mode::Ft8, "CQ LOST")));
    assert_eq!(sender.counts(), (initial as u64, 1, 1));
    assert_eq!(
        sender.outbox.lock().unwrap().status.last_send_utc,
        Some(123)
    );

    sender.send(|p| p.decode(&decode("a", 21_074_000, Mode::Ft8, "CQ OTHER")));
    sender.send(|p| p.decode(&decode("b", 14_074_000, Mode::Ft8, "CQ NEXT")));
    sender.send(|p| p.decode(&decode("b", 14_074_000, Mode::Ft8, "CQ AGAIN")));
    let received = &sender.sent[initial..];
    assert_eq!(received.len(), 4);
    let other = parse_decode(&received[0]).unwrap().unwrap();
    assert_eq!(
        (other.id.as_str(), other.message.as_str()),
        ("TDIGI", "CQ OTHER")
    );
    assert_status(&received[1], "TDIGI-2", 14_074_000);
    for (bytes, text) in received[2..].iter().zip(["CQ NEXT", "CQ AGAIN"]) {
        let decoded = parse_decode(bytes).unwrap().unwrap();
        assert_eq!(
            (decoded.id.as_str(), decoded.message.as_str()),
            ("TDIGI-2", text)
        );
    }
    assert_eq!(sender.counts(), (sender.sent.len() as u64, 1, 1));
    assert_eq!(
        sender.outbox.lock().unwrap().status.last_error.as_deref(),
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
        sender.outbox.lock().unwrap().status.last_error,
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
    assert_status(&sender.sent[initial + 2], "TDIGI-2", 14_074_000);
    assert_status(&sender.sent[initial + 4], "TDIGI", 7_074_000);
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
    let max_name = encode::MAX_DATAGRAM - send_twice(0).sent[1].len();
    let fits = send_twice(max_name);
    assert_eq!(fits.sent[1].len(), encode::MAX_DATAGRAM);
    assert_status(&fits.sent[1], "TDIGI", 14_074_000);
    assert_eq!(
        fits.kinds(),
        pairs(&[("TDIGI", 0), ("TDIGI", 1), ("TDIGI", 2), ("TDIGI", 2)])
    );
    assert_eq!(fits.counts(), (4, 0, 0));

    let oversized = send_twice(max_name + 1);
    assert_eq!(oversized.kinds(), pairs(&[("TDIGI", 0)]));
    assert_eq!(oversized.counts(), (1, 2, 2));
    assert_eq!(
        oversized.outbox.lock().unwrap().status.last_error,
        Some(encode::EncodeError::TooLarge(encode::MAX_DATAGRAM + 1).to_string())
    );
}

#[test]
fn failed_secondary_status_allows_logging_and_close_before_id_reuse() {
    let mut sender = TestSender::enabled();
    sender.send(|p| p.slice("a", 7_074_000, Mode::Ft8));
    let initial = sender.sent.len();
    sender.fail_next("TDIGI-2", encode::STATUS);
    sender.send(|p| p.decode(&decode("b", 14_074_000, Mode::Ft8, "CQ LOST")));
    sender.send(|p| p.logged(&qso()));
    sender.send(Planner::end_session);
    sender.send(|p| p.slice("c", 21_074_000, Mode::Ft8));
    sender.send(|p| p.decode(&decode("d", 14_080_000, Mode::Ft4, "CQ NEXT")));
    assert_eq!(
        &sender.kinds()[initial..],
        pairs(&[
            ("TDIGI-2", 0),
            ("TDIGI-2", 5),
            ("TDIGI-2", 12),
            ("TDIGI", 6),
            ("TDIGI-2", 6),
            ("TDIGI", 0),
            ("TDIGI", 1),
            ("TDIGI-2", 0),
            ("TDIGI-2", 1),
            ("TDIGI-2", 2),
        ])
    );
    assert_status(&sender.sent[initial + 8], "TDIGI-2", 14_080_000);
    assert_eq!(sender.counts(), (initial as u64 + 10, 1, 1));
}

#[test]
fn enabling_during_live_capture_keeps_decodes_on_air() {
    let listener = UdpSocket::bind("127.0.0.1:0").unwrap();
    listener
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let broadcaster = Broadcaster::default();
    broadcaster.begin_session(true);
    broadcaster.configure(Some(config(listener.local_addr().unwrap())));
    broadcaster.on_event(&SessionEvent::Decode(ReceiveRecord::Digital(decode(
        "ft8",
        14_074_000,
        Mode::Ft8,
        "CQ JA1ABC PM95",
    ))));
    assert_eq!(header(&receive(&listener)).1, 0);
    assert_eq!(header(&receive(&listener)).1, 1);
    let decoded = parse_decode(&receive(&listener)).unwrap().unwrap();
    assert_eq!(decoded.off_air, Some(false));
    assert_eq!(decoded.message, "CQ JA1ABC PM95");
}

#[test]
fn full_queue_respects_the_new_listener_and_rejects_a_logged_contact() {
    let listener = UdpSocket::bind("127.0.0.1:0").unwrap();
    listener
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let old = UdpSocket::bind("127.0.0.1:0").unwrap();
    let broadcaster = Broadcaster::default();
    // Hold the worker until both the data queue and its wakeup are full.
    let (tx, rx) = mpsc::sync_channel(1);
    hold_worker(&broadcaster, tx);
    broadcaster.configure(Some(config(old.local_addr().unwrap())));
    broadcaster.begin_session(true);
    let event = |message| {
        SessionEvent::Decode(ReceiveRecord::Digital(decode(
            "ft8",
            14_074_000,
            Mode::Ft8,
            message,
        )))
    };
    let stale = event("CQ OLD");
    for _ in 0..QUEUE {
        broadcaster.on_event(&stale);
    }
    assert!(broadcaster.log_qso(qso()).is_err());
    broadcaster.configure(Some(config(listener.local_addr().unwrap())));
    broadcaster.on_event(&event("CQ NEW"));
    assert_eq!(broadcaster.status().dropped, QUEUE as u64 + 1);

    let outbox = broadcaster.outbox.clone();
    drop(broadcaster);
    run(Planner::default(), rx, outbox, HEARTBEAT_INTERVAL);
    assert_eq!(header(&receive(&listener)).1, 0);
    assert_eq!(header(&receive(&listener)).1, 1);
    let row = parse_decode(&receive(&listener)).unwrap().unwrap();
    assert_eq!(row.message, "CQ NEW");
    assert_eq!(row.off_air, Some(false));
    assert_eq!(header(&receive(&listener)).1, 6);
    old.set_nonblocking(true).unwrap();
    assert_eq!(
        old.recv(&mut [0; 64]).unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
}

#[test]
fn full_queue_keeps_the_logged_band_then_retires_both_receivers_on_retune() {
    let listener = local_receiver();
    let broadcaster = Broadcaster::default();
    let (tx, rx) = mpsc::sync_channel(1);
    hold_worker(&broadcaster, tx);
    broadcaster.configure(Some(config(listener.local_addr().unwrap())));
    broadcaster.begin_session(true);
    let forty = slice_event("forty", 7_074_000, Mode::Ft8);
    for _ in 0..QUEUE - 4 {
        broadcaster.on_event(&forty);
    }
    broadcaster.on_event(&slice_event("twenty", 14_074_000, Mode::Ft8));
    broadcaster.log_qso(qso()).unwrap();
    broadcaster.on_event(&retuned());
    assert_eq!(broadcaster.log_qso(qso()), Err(QUEUE_FULL));

    let outbox = broadcaster.outbox.clone();
    drop(broadcaster);
    run(Planner::default(), rx, outbox, HEARTBEAT_INTERVAL);

    assert_heartbeat(&receive(&listener), "TDIGI");
    assert_status(&receive(&listener), "TDIGI", 7_074_000);
    assert_heartbeat(&receive(&listener), "TDIGI-2");
    assert_status(&receive(&listener), "TDIGI-2", 14_074_000);
    for kind in [5, 12] {
        assert_eq!(header(&receive(&listener)), (2, kind, "TDIGI-2".into()));
    }
    for id in ["TDIGI", "TDIGI-2"] {
        assert_eq!(header(&receive(&listener)), (2, 6, id.into()));
    }
    assert_heartbeat(&receive(&listener), "TDIGI");
    assert_eq!(header(&receive(&listener)), (2, 6, "TDIGI".into()));
}

#[test]
fn changing_listeners_twice_counts_an_unsent_decode_only_once() {
    let mut other = config(target());
    other.client_id = "other".into();
    for clear in [Command::End, Command::Configure(None)] {
        let mut pending = Outbox::default();
        for command in [
            Command::Configure(Some(config(target()))),
            Command::Begin(true),
            Command::Decode(Box::new(decode("ft8", 14_074_000, Mode::Ft8, "CQ OLD"))),
            Command::Configure(Some(other.clone())),
            clear,
            Command::Configure(Some(config(target()))),
        ] {
            pending.push(command).unwrap();
        }
        assert_eq!(pending.status.dropped, 1);
    }
}

#[test]
fn listener_changes_keep_only_current_slice_state_before_the_worker_starts() {
    for change in ["address", "id", "decode", "restart", "disable"] {
        let old = UdpSocket::bind("127.0.0.1:0").unwrap();
        let next = UdpSocket::bind("127.0.0.1:0").unwrap();
        let original = config(old.local_addr().unwrap());
        let mut moved = config(next.local_addr().unwrap());
        let listener = if change == "id" {
            moved.target = original.target;
            moved.client_id = "new".into();
            &old
        } else {
            &next
        };
        let mut pending = Outbox::default();
        for command in [
            Command::Configure(Some(original)),
            Command::Begin(true),
            if change == "decode" {
                Command::Decode(Box::new(decode("ft8", 14_074_000, Mode::Ft8, "CQ OLD")))
            } else {
                Command::slice("ft8".into(), 7_074_000, Mode::Ft8)
            },
            Command::slice("ft4".into(), 14_080_000, Mode::Ft4),
            Command::Logged(Box::new(qso())),
        ] {
            pending.push(command).unwrap();
        }
        if change != "decode" {
            pending
                .push(Command::Decode(Box::new(decode(
                    "ft8",
                    7_074_000,
                    Mode::Ft8,
                    "CQ OLD",
                ))))
                .unwrap();
            pending
                .push(Command::slice("ft8".into(), 14_074_000, Mode::Ft8))
                .unwrap();
        }
        if change == "restart" {
            pending.push(Command::End).unwrap();
            pending.push(Command::Begin(false)).unwrap();
        } else if change == "disable" {
            pending.push(Command::Configure(None)).unwrap();
        }
        let base = moved.client_id.clone();
        pending.push(Command::Configure(Some(moved))).unwrap();
        pending
            .push(Command::Decode(Box::new(decode(
                "ft4",
                14_080_000,
                Mode::Ft4,
                "CQ W1AW FN31",
            ))))
            .unwrap();
        let (tx, rx) = mpsc::sync_channel(1);
        drop(tx);
        run(
            Planner::default(),
            rx,
            Arc::new(Mutex::new(pending)),
            HEARTBEAT_INTERVAL,
        );

        let expected = if matches!(change, "address" | "id" | "decode") {
            vec![
                (base.clone(), 14_074_000),
                (format!("{base}-2"), 14_080_000),
            ]
        } else {
            vec![(base, 14_080_000)]
        };
        // A successful UDP send can precede loopback delivery. Each client
        // ends its stream with Close when the worker shuts down.
        listener
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut statuses = Vec::new();
        let mut decodes = Vec::new();
        let mut active: std::collections::HashSet<_> =
            expected.iter().map(|(client, _)| client.as_str()).collect();
        while !active.is_empty() {
            let bytes = receive(listener);
            let (_, kind, id) = header(&bytes);
            assert!(
                active.contains(id.as_str()),
                "unexpected or closed client {id} on {change}"
            );
            match kind {
                encode::HEARTBEAT => {}
                encode::CLOSE => {
                    active.remove(id.as_str());
                }
                encode::STATUS => {
                    let start = 16 + id.len();
                    let dial = u64::from_be_bytes(bytes[start..start + 8].try_into().unwrap());
                    statuses.push((id, dial));
                }
                encode::DECODE => {
                    let row = parse_decode(&bytes).unwrap().unwrap();
                    assert_eq!(row.message, "CQ W1AW FN31");
                    assert_eq!(row.off_air, Some(change == "restart"));
                    decodes.push((id, statuses.clone()));
                }
                other => panic!("unexpected message {other} on {change}"),
            }
        }
        assert_eq!(
            decodes,
            [(expected.last().unwrap().0.clone(), expected)],
            "{change}"
        );
        if change != "id" {
            old.set_nonblocking(true).unwrap();
            assert_eq!(
                old.recv(&mut [0; 64]).unwrap_err().kind(),
                std::io::ErrorKind::WouldBlock
            );
        }
    }
}

fn active_planner(station: Config) -> Planner {
    let mut planner = Planner::default();
    planner.configure(Some(station));
    planner.begin_session(true);
    planner.slice("ft8", 14_074_000, Mode::Ft8);
    planner.slice("ft4", 14_080_000, Mode::Ft4);
    // The worker already announced both receivers before the queue stalled.
    for id in planner.clients() {
        planner.heartbeat_result(&id, true);
    }
    planner
}

fn queued_changes_before_decode(
    edit: impl FnOnce(&Config, &Config, &mut Outbox),
    interval: Duration,
) -> UdpSocket {
    let listen = || UdpSocket::bind("127.0.0.1:0").unwrap();
    let first = listen();
    let other = listen();
    let original = config(first.local_addr().unwrap());
    let moved = config(other.local_addr().unwrap());
    let mut pending = Outbox::default();
    pending
        .push(Command::Configure(Some(original.clone())))
        .unwrap();
    pending.pop();
    let planner = active_planner(original.clone());

    edit(&original, &moved, &mut pending);
    let listener = if pending.config.as_ref().unwrap().target == original.target {
        first
    } else {
        other
    };
    pending
        .push(Command::Decode(Box::new(decode(
            "ft4",
            14_080_000,
            Mode::Ft4,
            "CQ JA1ABC PM95",
        ))))
        .unwrap();
    let (tx, rx) = mpsc::sync_channel(1);
    drop(tx);
    run(planner, rx, Arc::new(Mutex::new(pending)), interval);
    listener
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    listener
}

fn check_two_receivers_before_decode(listener: &UdpSocket, expected: &[u8], ft8_dial: u64) {
    for id in ["TDIGI", "TDIGI-2"] {
        assert_eq!(header(&receive(listener)), (2, 0, id.into()));
    }
    for (id, hz) in [("TDIGI", ft8_dial), ("TDIGI-2", 14_080_000)] {
        let status = receive(listener);
        assert_eq!(header(&status), (2, 1, id.into()));
        let start = 16 + id.len();
        assert_eq!(&status[start..start + 8], &hz.to_be_bytes());
        assert!(
            status
                .windows(expected.len())
                .any(|bytes| bytes == expected)
        );
    }
    let row = parse_decode(&receive(listener)).unwrap().unwrap();
    assert_eq!(row.id, "TDIGI-2");
    assert_eq!(row.message, "CQ JA1ABC PM95");
    assert_eq!(row.off_air, Some(false));
    for id in ["TDIGI", "TDIGI-2"] {
        assert_eq!(header(&receive(listener)), (2, 6, id.into()));
    }
}

#[test]
fn station_changes_follow_decodes_accepted_with_the_previous_call() {
    let listener = queued_changes_before_decode(
        |old, _, pending| {
            pending
                .push(Command::Decode(Box::new(decode(
                    "ft4",
                    14_080_000,
                    Mode::Ft4,
                    "CQ W1AW FN31",
                ))))
                .unwrap();
            for call in ["N0CALL", "K1ABC"] {
                let mut updated = old.clone();
                updated.de_call = call.into();
                pending.push(Command::Configure(Some(updated))).unwrap();
            }
        },
        HEARTBEAT_INTERVAL,
    );
    let first = receive(&listener);
    assert_eq!(header(&first), (2, 2, "TDIGI-2".into()));
    let first = parse_decode(&first).unwrap().unwrap();
    assert_eq!(
        (first.id.as_str(), first.message.as_str()),
        ("TDIGI-2", "CQ W1AW FN31")
    );
    check_two_receivers_before_decode(&listener, b"K1ABC", 14_074_000);
}

#[test]
fn grid_then_destination_edit_moves_both_receivers() {
    let listener = queued_changes_before_decode(
        |old, new, pending| {
            for config in [old, new] {
                let mut updated = config.clone();
                updated.de_grid = "PM95".into();
                pending.push(Command::Configure(Some(updated))).unwrap();
            }
        },
        HEARTBEAT_INTERVAL,
    );
    check_two_receivers_before_decode(&listener, b"PM95", 14_074_000);
}

#[test]
fn first_status_at_a_new_listener_includes_pending_dial_and_station_edits() {
    let listener = queued_changes_before_decode(
        |_, new, pending| {
            pending
                .push(Command::slice("ft8".into(), 7_074_000, Mode::Ft8))
                .unwrap();
            pending.push(Command::Configure(Some(new.clone()))).unwrap();
            let mut edited = new.clone();
            edited.de_call = "W1AW".into();
            pending.push(Command::Configure(Some(edited))).unwrap();
        },
        HEARTBEAT_INTERVAL,
    );
    check_two_receivers_before_decode(&listener, b"W1AW", 7_074_000);
}

#[test]
fn switching_back_repeats_status_before_the_next_decode() {
    let listener = queued_changes_before_decode(
        |old, new, pending| {
            pending.push(Command::Configure(Some(new.clone()))).unwrap();
            pending.push(Command::Configure(Some(old.clone()))).unwrap();
        },
        HEARTBEAT_INTERVAL,
    );
    check_two_receivers_before_decode(&listener, b"OJ11", 14_074_000);
}

#[test]
fn overdue_heartbeat_reaches_quiet_receiver_without_starving_the_queue() {
    let listener = queued_changes_before_decode(|_, _, _| {}, Duration::ZERO);
    check_two_receivers_before_decode(&listener, b"OJ11", 14_074_000);
}

#[test]
fn reverting_a_queued_edit_leaves_room_for_the_last_contact() {
    let mut station = config(target());
    let mut pending = Outbox {
        config: Some(station.clone()),
        ..Outbox::default()
    };
    for _ in 0..QUEUE - 3 {
        pending
            .push(Command::slice("ft8".into(), 14_074_000, Mode::Ft8))
            .unwrap();
    }
    station.de_call = "K1OLD".into();
    let mut draft = station.clone();
    draft.de_call = "K1NEW".into();
    for change in [
        Command::Configure(Some(station.clone())),
        Command::Begin(true),
        Command::Configure(Some(draft)),
        Command::Configure(Some(station)),
    ] {
        pending.push(change).unwrap();
    }
    pending.push(Command::Logged(Box::new(qso()))).unwrap();
    assert_eq!(pending.status.dropped, 0);
    assert_eq!(
        pending.push(Command::Logged(Box::new(qso()))),
        Err(QUEUE_FULL)
    );
}

#[test]
fn delayed_station_edits_do_not_relabel_receivers_across_sessions() {
    for boundary in [Command::End, Command::Begin(false), Command::Begin(true)] {
        let listener = UdpSocket::bind("127.0.0.1:0").unwrap();
        listener
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut station = config(listener.local_addr().unwrap());
        let planner = active_planner(station.clone());
        let mut pending = Outbox {
            config: Some(station.clone()),
            ..Outbox::default()
        };

        station.de_call = "K1OLD".into();
        pending
            .push(Command::Configure(Some(station.clone())))
            .unwrap();
        let ended = matches!(boundary, Command::End);
        pending.push(boundary).unwrap();
        station.de_call = "K1NEW".into();
        station.multicast_ttl = 7;
        for _ in 0..2 * QUEUE {
            station.tx_df += 1;
            pending
                .push(Command::Configure(Some(station.clone())))
                .unwrap();
        }
        if !ended {
            pending
                .push(Command::slice("new".into(), 7_074_000, Mode::Ft8))
                .unwrap();
        }

        // A delayed worker sees the whole burst before sending its first packet.
        let (tx, rx) = mpsc::sync_channel(1);
        drop(tx);
        run(
            planner,
            rx,
            Arc::new(Mutex::new(pending)),
            HEARTBEAT_INTERVAL,
        );

        let mut expected = vec![
            ("TDIGI", 1, "K1OLD"),
            ("TDIGI-2", 1, "K1OLD"),
            ("TDIGI", 6, ""),
            ("TDIGI-2", 6, ""),
        ];
        if !ended {
            expected.push(("TDIGI", 1, "K1NEW"));
        }
        expected.push(("TDIGI", 6, ""));
        for (id, kind, call) in expected {
            let packet = loop {
                let packet = receive(&listener);
                if header(&packet).1 != 0 {
                    break packet;
                }
            };
            assert_eq!(header(&packet), (2, kind, id.into()));
            if kind == 1 {
                assert!(
                    packet.windows(call.len()).any(|w| w == call.as_bytes()),
                    "{id} expected {call}"
                );
            }
        }
    }
}

#[test]
fn station_edit_before_end_keeps_the_queued_contacts_slice_id() {
    let listener = UdpSocket::bind("127.0.0.1:0").unwrap();
    listener
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let mut station = config(listener.local_addr().unwrap());
    let mut pending = Outbox::default();
    pending
        .push(Command::Configure(Some(station.clone())))
        .unwrap();
    pending.pop();
    let planner = active_planner(station.clone());

    let mut ft4 = qso();
    ft4.mode = Mode::Ft4;
    pending.push(Command::Logged(Box::new(ft4))).unwrap();
    station.de_grid = "PM95".into();
    pending.push(Command::Configure(Some(station))).unwrap();
    pending.push(Command::End).unwrap();

    let (tx, rx) = mpsc::sync_channel(1);
    drop(tx);
    run(
        planner,
        rx,
        Arc::new(Mutex::new(pending)),
        HEARTBEAT_INTERVAL,
    );
    loop {
        let (_, kind, id) = header(&receive(&listener));
        if kind == 5 {
            assert_eq!(id, "TDIGI-2");
            assert_eq!(header(&receive(&listener)), (2, 12, id));
            break;
        }
        assert!(matches!(kind, 0 | 1), "unexpected datagram {kind}");
    }
}

#[test]
fn cancelled_initial_heartbeat_cannot_create_a_client_that_needs_closing() {
    let listener = local_receiver();
    let station = config(listener.local_addr().unwrap());
    let mut planner = active_planner(station.clone());
    let mut pending = Outbox {
        config: Some(station),
        ..Outbox::default()
    };
    let generation = pending.listener_generation;
    let batch = planner.decode(&decode("third", 7_074_000, Mode::Ft8, "CQ OLD"));
    pending.push(Command::Configure(None)).unwrap();
    let outbox = Mutex::new(pending);
    send_all(&mut None, batch, &mut planner, generation, &outbox);
    let stats = outbox.into_inner().unwrap().status;
    assert_eq!((stats.sent, stats.errors, stats.dropped), (0, 0, 3));
    assert_eq!(
        kinds(&planner.configure(None)),
        pairs(&[("TDIGI", 6), ("TDIGI-2", 6)])
    );
}

#[test]
fn disabling_discards_an_unsent_decode_but_still_closes_the_previous_client() {
    let listener = UdpSocket::bind("127.0.0.1:0").unwrap();
    listener
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let enabled = config(listener.local_addr().unwrap());
    let mut pending = Outbox::default();
    pending
        .push(Command::Configure(Some(enabled.clone())))
        .unwrap();
    pending.pop();
    let generation = pending.listener_generation;
    let mut planner = Planner::default();
    planner.configure(Some(enabled.clone()));
    planner.heartbeat_result("TDIGI", true);
    planner.begin_session(true);
    let batch = planner.decode(&decode("ft8", 14_074_000, Mode::Ft8, "CQ OLD"));
    let mut socket = None;
    // These datagrams were already planned when the operator disabled output.
    pending.push(Command::Configure(None)).unwrap();
    pending.push(Command::Configure(Some(enabled))).unwrap();
    let outbox = Mutex::new(pending);
    send_all(&mut socket, batch, &mut planner, generation, &outbox);
    while let Some(Command::Configure(config)) = {
        let mut state = outbox.lock().unwrap();
        state.pop()
    } {
        let generation = outbox.lock().unwrap().listener_generation;
        let batch = planner.configure(config);
        send_all(&mut socket, batch, &mut planner, generation, &outbox);
    }
    assert_eq!(header(&receive(&listener)).1, 6);
    assert_eq!(header(&receive(&listener)).1, 0);
    assert_eq!(outbox.lock().unwrap().status.dropped, 2);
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
    broadcaster.on_event(&slice_event("ft8", 14_074_000, Mode::Ft8));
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

    assert_heartbeat(&receive(&listener), "TDIGI");
    assert_status(&receive(&listener), "TDIGI", 14_074_000);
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

fn assert_heartbeat(bytes: &[u8], id: &str) {
    assert_eq!(header(bytes), (2, 0, id.into()));
    let mut payload = 3u32.to_be_bytes().to_vec();
    for field in [
        env!("CARGO_PKG_VERSION"),
        option_env!("TDIGI_REVISION").unwrap_or(""),
    ] {
        payload.extend((field.len() as u32).to_be_bytes());
        payload.extend(field.as_bytes());
    }
    assert_eq!(&bytes[16 + id.len()..], payload.as_slice());
}

fn assert_status(bytes: &[u8], id: &str, dial_hz: u64) {
    assert_eq!(header(bytes), (2, 1, id.into()));
    let payload = &bytes[16 + id.len()..];
    assert_eq!(&payload[..8], &dial_hz.to_be_bytes());
}

fn send_with_heartbeat_error(
    mut packets: Vec<Outgoing>,
    planner: &mut Planner,
    fail: Option<&str>,
    counts: (u64, u64, u64),
) {
    if let Some(id) = fail {
        let beat = packets
            .iter_mut()
            .find_map(|packet| match &mut packet.message {
                Message::Heartbeat(beat) if packet.id == id => Some(beat),
                _ => None,
            })
            .expect("initial or periodic Heartbeat");
        beat.revision = "x".repeat(encode::MAX_DATAGRAM);
    }
    let outbox = Mutex::new(Outbox::default());
    send_all(&mut None, packets, planner, 0, &outbox);
    let stats = outbox.into_inner().unwrap().status;
    assert_eq!((stats.sent, stats.errors, stats.dropped), counts);
}

fn local_receiver() -> UdpSocket {
    let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
    socket
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    socket
}

#[test]
fn failed_initial_heartbeat_is_retried_before_a_logged_contact() {
    let listener = local_receiver();
    let mut p = Planner::default();
    let initial = p.configure(Some(config(listener.local_addr().unwrap())));
    send_with_heartbeat_error(initial, &mut p, Some("TDIGI"), (0, 1, 0));
    send_with_heartbeat_error(p.logged(&qso()), &mut p, Some("TDIGI"), (0, 1, 2));
    send_with_heartbeat_error(p.logged(&qso()), &mut p, None, (3, 0, 0));
    assert_heartbeat(&receive(&listener), "TDIGI");
    assert_eq!(header(&receive(&listener)).1, 5);
    assert_eq!(header(&receive(&listener)).1, 12);
}

#[test]
fn failed_initial_heartbeat_blocks_only_its_own_packets_until_retry() {
    let listener = local_receiver();
    let mut p = Planner::default();
    let initial = p.configure(Some(config(listener.local_addr().unwrap())));
    send_with_heartbeat_error(initial, &mut p, None, (1, 0, 0));
    send_with_heartbeat_error(p.slice("a", 14_074_000, Mode::Ft8), &mut p, None, (1, 0, 0));
    assert_heartbeat(&receive(&listener), "TDIGI");
    assert_status(&receive(&listener), "TDIGI", 14_074_000);

    let next = decode("b", 14_080_000, Mode::Ft4, "CQ K1ABC FN42");
    let fault = Some("TDIGI-2");
    send_with_heartbeat_error(p.decode(&next), &mut p, fault, (0, 1, 2));
    send_with_heartbeat_error(p.heartbeat(), &mut p, fault, (2, 1, 1));
    assert_heartbeat(&receive(&listener), "TDIGI");
    assert_status(&receive(&listener), "TDIGI", 14_074_000);
    send_with_heartbeat_error(p.decode(&next), &mut p, None, (3, 0, 0));
    assert_heartbeat(&receive(&listener), "TDIGI-2");
    assert_status(&receive(&listener), "TDIGI-2", 14_080_000);
    assert_eq!(
        parse_decode(&receive(&listener)).unwrap().unwrap().id,
        "TDIGI-2"
    );

    // A failed refresh cannot undo the first successful Heartbeat.
    send_with_heartbeat_error(p.heartbeat(), &mut p, fault, (3, 1, 0));
    assert_heartbeat(&receive(&listener), "TDIGI");
    assert_status(&receive(&listener), "TDIGI", 14_074_000);
    assert_status(&receive(&listener), "TDIGI-2", 14_080_000);
    send_with_heartbeat_error(p.decode(&next), &mut p, None, (1, 0, 0));
    assert_eq!(
        parse_decode(&receive(&listener)).unwrap().unwrap().id,
        "TDIGI-2"
    );

    let other = local_receiver();
    let moved = p.configure(Some(config(other.local_addr().unwrap())));
    send_with_heartbeat_error(moved, &mut p, Some("TDIGI"), (4, 1, 1));
    assert_eq!(header(&receive(&listener)).1, 6);
    assert_eq!(header(&receive(&listener)).1, 6);
    assert_heartbeat(&receive(&other), "TDIGI-2");
    assert_status(&receive(&other), "TDIGI-2", 14_080_000);
    assert_eq!(kinds(&p.configure(None)), pairs(&[("TDIGI-2", 6)]));
}

#[test]
fn loopback_initial_heartbeat_precedes_status_and_decode_for_each_id() {
    let listener = UdpSocket::bind("127.0.0.1:0").unwrap();
    listener
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let broadcaster = Broadcaster::with_interval(Duration::from_secs(60));
    broadcaster.configure(Some(config(listener.local_addr().unwrap())));
    let ft4_slice = slice_event("ft4", 14_080_000, Mode::Ft4);
    let ft4_decode = SessionEvent::Decode(ReceiveRecord::Digital(decode(
        "ft4",
        14_080_000,
        Mode::Ft4,
        "CQ W1AW FN31",
    )));
    assert_heartbeat(&receive(&listener), "TDIGI");
    for slice_first in [true, false] {
        broadcaster.begin_session(true);
        broadcaster.on_event(&SessionEvent::Decode(ReceiveRecord::Digital(decode(
            "ft8",
            14_074_000,
            Mode::Ft8,
            "CQ JA1ABC PM95",
        ))));
        if slice_first {
            broadcaster.on_event(&ft4_slice);
        }
        broadcaster.on_event(&ft4_decode);
        broadcaster.on_event(&ft4_slice);
        broadcaster.on_event(&ft4_decode);
        broadcaster.end_session();

        assert_status(&receive(&listener), "TDIGI", 14_074_000);
        assert_eq!(header(&receive(&listener)), (2, 2, "TDIGI".into()));
        assert_heartbeat(&receive(&listener), "TDIGI-2");
        assert_status(&receive(&listener), "TDIGI-2", 14_080_000);
        for _ in 0..2 {
            let decoded = parse_decode(&receive(&listener)).unwrap().unwrap();
            assert_eq!(decoded.id, "TDIGI-2");
            assert_eq!(decoded.mode, Mode::Ft4);
            assert_eq!(decoded.message, "CQ W1AW FN31");
        }
        assert_eq!(header(&receive(&listener)), (2, 6, "TDIGI".into()));
        assert_eq!(header(&receive(&listener)), (2, 6, "TDIGI-2".into()));
        assert_heartbeat(&receive(&listener), "TDIGI");
    }
    broadcaster.configure(None);
    assert_eq!(header(&receive(&listener)), (2, 6, "TDIGI".into()));
}

fn hold_worker(broadcaster: &Broadcaster, sender: SyncSender<()>) {
    *broadcaster.worker.lock().unwrap() = Some(Worker {
        sender,
        finished: mpsc::channel().1,
    });
}

#[test]
fn retune_before_worker_start_does_not_mark_live_decodes_off_air() {
    let listener = local_receiver();
    let broadcaster = Broadcaster::default();
    let (tx, rx) = mpsc::sync_channel(1);
    hold_worker(&broadcaster, tx);
    broadcaster.configure(Some(config(listener.local_addr().unwrap())));
    broadcaster.begin_session(true);
    broadcaster.on_event(&retuned());
    broadcaster.on_event(&SessionEvent::Decode(ReceiveRecord::Digital(decode(
        "ft8",
        7_074_000,
        Mode::Ft8,
        "CQ JA1ABC PM95",
    ))));
    let outbox = broadcaster.outbox.clone();
    drop(broadcaster);
    run(Planner::default(), rx, outbox, HEARTBEAT_INTERVAL);
    assert_heartbeat(&receive(&listener), "TDIGI");
    assert_status(&receive(&listener), "TDIGI", 7_074_000);
    let sent = parse_decode(&receive(&listener)).unwrap().unwrap();
    assert_eq!(sent.off_air, Some(false));
    assert_eq!(header(&receive(&listener)), (2, 6, "TDIGI".into()));
}

#[test]
fn decode_wire_preserves_resolved_and_unknown_hash_brackets() {
    let mut planner = Planner::default();
    planner.configure(Some(config(target())));
    planner.begin_session(true);
    for text in ["<PA9XYZ> <G4ABC> 580256 KP40HU", "<...> <PJ4/K1ABC> RR73"] {
        let packets = planner.decode(&decode("ft8", 14_074_000, Mode::Ft8, text));
        let packet = packets.last().unwrap();
        let wire = encode::encode(&packet.id, &packet.message).unwrap();
        assert_eq!(parse_decode(&wire).unwrap().unwrap().message, text);
    }
}
