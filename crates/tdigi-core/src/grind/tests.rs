use super::*;
use time::macros::datetime;

fn stamp(slot: i32) -> OffsetDateTime {
    datetime!(2027-01-01 00:00 UTC) + Duration::seconds(15 * i64::from(slot))
}
fn slice() -> Slice {
    Slice {
        name: "20".into(),
        mode: Mode::Ft8,
        dial_hz: 14_074_000,
    }
}
fn row(slot: i32, text: &str) -> Signal {
    Signal {
        slice: slice(),
        utc: stamp(slot),
        hz: 775,
        snr: -12,
        message: text.into(),
    }
}
fn engine(options: Options) -> Sequencer {
    Sequencer::new(options, "K0EDL", "OJ11", History::default()).unwrap()
}
fn poll(seq: &mut Sequencer, slot: i32, rows: &[Signal]) -> Option<String> {
    seq.scan(stamp(slot), &[slice()], rows).unwrap()
}
fn send(seq: &mut Sequencer, slot: i32, expected: &str) -> Option<LoggedQso> {
    assert_eq!(seq.proposal().unwrap().message, expected);
    assert_eq!(
        seq.proposal()
            .unwrap()
            .next(stamp(slot) - Duration::seconds(1))
            .unwrap(),
        stamp(slot)
    );
    seq.sent(stamp(slot), 775).unwrap()
}

#[test]
fn chaser_waits_ten_periods_before_arm_without_penalty_in_both_workflows() {
    for auto_reply in [true, false] {
        let mut seq = engine(Options {
            auto_reply,
            ..Options::default()
        });
        for i in 0..10 {
            let slot = i * 2;
            assert_eq!(
                poll(&mut seq, slot + 1, &[row(slot, "K0EDL K1ABC FN42")]),
                None
            );
            assert!(seq.history.cooldown.is_empty());
            assert_eq!(seq.stats.attempts, 0);
            assert!(seq.proposal().unwrap().odd);
        }
        assert!(send(&mut seq, 19, "K1ABC K0EDL -12").is_none());
        poll(&mut seq, 21, &[row(20, "K0EDL K1ABC R-08")]);
        let log = send(&mut seq, 21, "K1ABC K0EDL RR73").unwrap();
        assert_eq!(
            (log.report_sent.as_str(), log.report_received.as_str()),
            ("-12", "-08")
        );
        for i in 0..5 {
            let slot = 22 + i * 2;
            poll(&mut seq, slot + 1, &[row(slot, "K0EDL K1ABC R-08")]);
            assert!(seq.proposal().is_none());
        }
        assert_eq!(seq.stats.qsos, 1);
        assert_eq!(seq.stats.attempts, 1);
        assert!(seq.history.cooldown.is_empty());
    }
}

#[test]
fn waiting_chaser_gets_next_turn_and_does_not_inherit_retries() {
    for auto_reply in [true, false] {
        let mut seq = engine(Options {
            auto_reply,
            ..Options::default()
        });
        poll(&mut seq, 1, &[row(0, "K0EDL K1ABC FN42")]);
        send(&mut seq, 1, "K1ABC K0EDL -12");
        let chaser = row(2, "K0EDL VK3ABC QF22");
        poll(&mut seq, 3, &[chaser.clone(), row(2, "K0EDL K1ABC R-07")]);
        assert!(send(&mut seq, 3, "K1ABC K0EDL RR73").is_some());
        poll(&mut seq, 4, &[chaser]);
        send(&mut seq, 5, "VK3ABC K0EDL -12");
        assert!(seq.history.cooldown.is_empty());
        poll(&mut seq, 7, &[row(6, "K0EDL VK3ABC R-05")]);
        assert!(send(&mut seq, 7, "VK3ABC K0EDL RR73").is_some());
        assert_eq!(seq.stats.qsos, 2);
    }
}

#[test]
fn no_copy_charges_only_confirmed_addressed_pairs_and_honors_override() {
    for auto_reply in [true, false] {
        for silence in [true, false] {
            let mut seq = engine(Options {
                auto_reply,
                ..Options::default()
            });
            poll(&mut seq, 1, &[row(0, "K0EDL W9XYZ EN52")]);
            for i in 0..3 {
                let slot = 1 + 10 * i;
                assert!(send(&mut seq, slot, "W9XYZ K0EDL -12").is_none());
                let rows = if silence {
                    vec![]
                } else {
                    vec![row(slot + 1, "K0EDL W9XYZ EN52")]
                };
                let note = poll(&mut seq, slot + 2, &rows);
                if i < 2 {
                    assert_eq!(note, None);
                    for j in 3..10 {
                        assert_eq!(poll(&mut seq, slot + j, &rows), None);
                    }
                } else {
                    assert_eq!(note.unwrap(), "W9XYZ · Gave up: not copying us");
                }
            }
            assert_eq!((seq.stats.attempts, seq.stats.qsos), (1, 0));
            assert_eq!(seq.history.cooldown.len(), 1);
            let rows = [row(24, "K0EDL W9XYZ EN52")];
            poll(&mut seq, 25, &rows);
            assert!(seq.proposal().is_none());
            seq.history.retry("W9XYZ", "20m", Mode::Ft8);
            poll(&mut seq, 25, &rows);
            assert!(seq.proposal().is_some());
        }
    }
}

#[test]
fn repeated_reports_after_roger_report_and_another_partner_end_without_logging() {
    for other in [true, false] {
        let mut seq = engine(Options {
            repeats: 2,
            slots: 12,
            ..Options::default()
        });
        poll(&mut seq, 2, &[row(1, "CQ JA2XYZ PM85")]);
        send(&mut seq, 2, "JA2XYZ K0EDL OJ11");
        poll(&mut seq, 4, &[row(3, "K0EDL JA2XYZ -03")]);
        send(&mut seq, 4, "JA2XYZ K0EDL R-12");
        if other {
            assert!(
                poll(&mut seq, 6, &[row(5, "K1ABC JA2XYZ -03")])
                    .unwrap()
                    .contains("another")
            );
        } else {
            assert!(poll(&mut seq, 6, &[row(5, "K0EDL JA2XYZ -03")]).is_none());
            send(&mut seq, 6, "JA2XYZ K0EDL R-12");
            assert!(
                poll(&mut seq, 8, &[row(7, "K0EDL JA2XYZ -04")])
                    .unwrap()
                    .contains("Gave up")
            );
        }
        assert!(seq.proposal().is_none());
        assert_eq!(seq.stats.qsos, 0);
    }
}

#[test]
fn timeout_matches_call_band_and_mode_then_expires() {
    let mut seq = engine(Options {
        slots: 2,
        cooldown_minutes: 1,
        ..Options::default()
    });
    poll(&mut seq, 1, &[row(0, "CQ W9XYZ EN52")]);
    send(&mut seq, 1, "W9XYZ K0EDL OJ11");
    poll(&mut seq, 3, &[]);
    seq.history.retry("W9XYZ", "40m", Mode::Ft8);
    seq.history.retry("W9XYZ", "20m", Mode::Ft4);
    poll(&mut seq, 5, &[row(4, "CQ W9XYZ EN52")]);
    assert!(seq.proposal().is_none());
    poll(&mut seq, 7, &[row(6, "CQ W9XYZ EN52")]);
    assert!(seq.proposal().is_some());
}

#[test]
fn both_periods_answer_opposite_even_with_manual_cq_and_skip_busy_ineligible_and_stale() {
    for mode in [Mode::Ft8, Mode::Ft4] {
        for parity in [true, false] {
            let mut seq = engine(Options {
                idle_cq: true,
                cq_odd: Some(parity),
                ..Options::default()
            });
            let slice = Slice { mode, ..slice() };
            let slices = std::slice::from_ref(&slice);
            let now = stamp(0) + slice.period() * i32::from(parity);
            seq.scan(now, slices, &[]).unwrap();
            assert_eq!(seq.proposal().unwrap().odd, parity);
            assert!(seq.sent(now, 1500).unwrap().is_none());
            assert_eq!(seq.stats.attempts, 0);
            let heard = now + slice.period() * 2;
            let signal = |text: &str| Signal {
                slice: slice.clone(),
                utc: heard,
                ..row(0, text)
            };
            let rows = [
                signal("CQ K1ABC FN42"),
                signal("JA2XYZ K1ABC +03"),
                signal("CQ VK3ABC QF22"),
                Signal {
                    slice: Slice {
                        name: "disabled".into(),
                        ..slice.clone()
                    },
                    snr: 32,
                    ..signal("CQ G1AAA IO91")
                },
                Signal {
                    utc: stamp(-5),
                    snr: 30,
                    ..signal("CQ G1BBB IO91")
                },
            ];
            seq.scan(heard + slice.period(), slices, &rows).unwrap();
            let plan = seq.proposal().unwrap();
            assert_eq!(plan.odd, !parity);
            assert_eq!(plan.message, "VK3ABC K0EDL OJ11");
        }
    }
}

#[test]
fn many_contacts_rank_new_entities_grids_then_snr_log_once_and_stop_at_cap() {
    let mut seq = engine(Options {
        max_qsos: 60,
        ..Options::default()
    });
    let mut at = 0;
    for i in 0..60 {
        let call = format!("K{}A{}", i % 10, (b'A' + i / 10) as char);
        let chosen = match i {
            1 => "JA2XYZ",
            2 => "N4AAA",
            _ => call.as_str(),
        };
        let mut rows = vec![row(at, &format!("CQ {call} FN42"))];
        if i == 1 {
            rows.push(Signal {
                snr: -25,
                ..row(at, "CQ JA2XYZ PM85")
            });
        }
        if i == 2 {
            rows.push(Signal {
                snr: -24,
                ..row(at, "CQ N4AAA EN52")
            });
        }
        rows.push(Signal {
            snr: -29,
            ..row(at, "CQ W2ZZZ FN42")
        });
        if i > 0 {
            rows.push(Signal {
                snr: 30,
                ..row(at, "CQ K0AA FN42")
            });
        }
        poll(&mut seq, at + 1, &rows);
        send(&mut seq, at + 1, &format!("{chosen} K0EDL OJ11"));
        poll(
            &mut seq,
            at + 3,
            &[row(at + 2, &format!("K0EDL {chosen} +02"))],
        );
        let sent = report(
            rows.iter()
                .find(|r| r.message.contains(chosen))
                .unwrap()
                .snr,
        );
        send(&mut seq, at + 3, &format!("{chosen} K0EDL R{sent}"));
        poll(
            &mut seq,
            at + 5,
            &[row(at + 4, &format!("K0EDL {chosen} RR73"))],
        );
        let log = send(&mut seq, at + 5, &format!("{chosen} K0EDL 73")).unwrap();
        assert_eq!(log.dx_call, chosen);
        assert_eq!(log.report_received, "+02");
        let contacts = adif::parse(&log.adif("test"), &seq.countries).unwrap();
        assert_eq!(contacts[0].call, chosen);
        at += 6;
    }
    poll(&mut seq, at + 1, &[row(at, "CQ VK3ABC QF22")]);
    assert!(seq.proposal().is_none());
    let stats = seq.stats(stamp(at) - stamp(0));
    assert_eq!(
        (
            stats.attempts,
            stats.qsos,
            stats.per_hour,
            stats.success_percent
        ),
        (60, 60, 40.0, 100.0)
    );
}

#[test]
fn same_station_eligible_on_a_different_band_or_mode() {
    let mut seq = engine(Options::default());
    seq.history.import(&Qso {
        call: "K1ABC".into(),
        date: "20270101".into(),
        time: "000000".into(),
        band: "20M".into(),
        mode: "FT8".into(),
        dxcc: Some(291),
        confirmed: false,
        state: None,
        cq_zone: None,
        grid: Some("FN42".into()),
    });
    let other = Slice {
        name: "40".into(),
        mode: Mode::Ft4,
        dial_hz: 7_047_500,
    };
    let rows = [
        row(0, "CQ K1ABC FN42"),
        Signal {
            slice: other.clone(),
            snr: -22,
            ..row(0, "CQ K1ABC FN42")
        },
    ];
    seq.scan(stamp(1), &[slice(), other.clone()], &rows)
        .unwrap();
    assert_eq!(seq.proposal().unwrap().slice, other);
}

#[test]
fn incomplete_exchange_and_bare_73_are_never_logged() {
    let mut seq = engine(Options {
        slots: 2,
        ..Options::default()
    });
    poll(&mut seq, 1, &[row(0, "CQ K1ABC FN42")]);
    send(&mut seq, 1, "K1ABC K0EDL OJ11");
    poll(&mut seq, 3, &[row(2, "K0EDL K1ABC 73")]);
    assert!(seq.proposal().is_none());
    assert_eq!(seq.stats.qsos, 0);
    assert!(seq.sent(stamp(3), 1500).is_err());
}

#[test]
fn newest_observation_supersedes_a_stronger_call_in_the_other_period() {
    let mut seq = engine(Options::default());
    let early = Signal {
        snr: 15,
        ..row(0, "CQ K1ABC FN42")
    };
    let later = row(1, "CQ K1ABC FN42");
    poll(&mut seq, 2, &[later.clone(), early]);
    assert!(!seq.proposal().unwrap().odd);
    poll(&mut seq, 3, &[row(2, "CQ K1ABC FN42"), later]);
    assert!(seq.proposal().unwrap().odd);
    assert_eq!(seq.stats.attempts, 0);
}

#[test]
fn live_scan_waits_for_decoder_after_the_last_rx_sample() {
    let mut seq = engine(Options {
        slots: 2,
        ..Options::default()
    });
    poll(&mut seq, 1, &[row(0, "CQ K1ABC FN42")]);
    send(&mut seq, 1, "K1ABC K0EDL OJ11");
    let at = stamp(3);
    assert_eq!(seq.scan_live(at, &[slice()], &[]).unwrap(), None);
    assert!(seq.proposal().is_none());
    seq.scan_live(
        at + Duration::seconds(2),
        &[slice()],
        &[row(2, "K0EDL K1ABC -09")],
    )
    .unwrap();
    send(&mut seq, 5, "K1ABC K0EDL R-12");
    assert_eq!(
        seq.scan_live(stamp(7) + Duration::seconds(3), &[slice()], &[])
            .unwrap()
            .unwrap(),
        "K1ABC · Gave up: not copying us"
    );
}

#[test]
fn local_log_excludes_worked_calls_and_tracks_edits_without_creating_a_field_database() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("contacts.sqlite3");
    let countries = CountryFile::bundled();
    let choose = || -> Result<bool> {
        let mut history = History::default();
        history.read_contacts(&path, &countries)?;
        let mut seq = Sequencer::new(Options::default(), "K0EDL", "OJ11", history)?;
        poll(&mut seq, 1, &[row(0, "CQ K1ABC FN42")]);
        Ok(seq.proposal().is_some())
    };
    assert!(choose().unwrap());
    assert!(!path.exists());
    let db = rusqlite::Connection::open(&path).unwrap();
    assert!(choose().is_err());
    db.execute_batch("PRAGMA journal_mode=WAL; CREATE TABLE contacts(fields TEXT);")
        .unwrap();
    let contact = serde_json::json!({"CALL":"K1ABC","BAND":"20M","MODE":"FT8",
        "QSO_DATE":"20261231","TIME_ON":"235930","GRIDSQUARE":"FN42"});
    db.execute("INSERT INTO contacts VALUES (?1)", [contact.to_string()])
        .unwrap();
    assert!(!choose().unwrap());
    db.execute(
        "UPDATE contacts SET fields=json_set(fields,'$.MODE','MFSK','$.SUBMODE','FT4')",
        [],
    )
    .unwrap();
    assert!(choose().unwrap());
}
