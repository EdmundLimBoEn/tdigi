use super::*;
use time::macros::datetime;

fn be32(out: &mut Vec<u8>, value: u32) {
    out.extend(value.to_be_bytes());
}

fn qstr(out: &mut Vec<u8>, text: &str) {
    be32(out, text.len() as u32);
    out.extend(text.as_bytes());
}

fn header(kind: u32, id: &str) -> Vec<u8> {
    let mut out = vec![0xAD, 0xBC, 0xCB, 0xDA, 0, 0, 0, 2];
    be32(&mut out, kind);
    qstr(&mut out, id);
    out
}

#[test]
fn heartbeat_exact_bytes() {
    let bytes = encode(
        "TDIGI",
        &Message::Heartbeat(Heartbeat {
            max_schema: 3,
            version: "0.1.0".into(),
            revision: "abc1234".into(),
        }),
    )
    .unwrap();
    let expected: &[u8] = &[
        0xAD, 0xBC, 0xCB, 0xDA, 0, 0, 0, 2, 0, 0, 0, 0, // magic, schema 2, type 0
        0, 0, 0, 5, b'T', b'D', b'I', b'G', b'I', // id
        0, 0, 0, 3, // max schema
        0, 0, 0, 5, b'0', b'.', b'1', b'.', b'0', // version
        0, 0, 0, 7, b'a', b'b', b'c', b'1', b'2', b'3', b'4', // revision
    ];
    assert_eq!(bytes, expected);
}

#[test]
fn close_is_header_only() {
    assert_eq!(
        encode("TDIGI-2", &Message::Close).unwrap(),
        header(6, "TDIGI-2")
    );
}

fn sample_status() -> Status {
    Status {
        dial_hz: 14_074_000,
        mode: "FT8".into(),
        dx_call: "".into(),
        report: "-10".into(),
        tx_mode: "FT8".into(),
        tx_enabled: false,
        transmitting: false,
        decoding: true,
        rx_df: 1500,
        tx_df: 1200,
        de_call: "K0EDL".into(),
        de_grid: "OJ11".into(),
        dx_grid: "".into(),
        tx_watchdog: false,
        sub_mode: "".into(),
        fast_mode: false,
        special_op_mode: 0,
        frequency_tolerance: None,
        tr_period: Some(15),
        config_name: "TDIGI".into(),
        tx_message: "CQ K0EDL OJ11".into(),
    }
}

#[test]
fn status_exact_bytes_in_field_order() {
    let mut expected = header(1, "TDIGI");
    expected.extend(14_074_000u64.to_be_bytes());
    qstr(&mut expected, "FT8");
    be32(&mut expected, 0); // empty DX call
    qstr(&mut expected, "-10");
    qstr(&mut expected, "FT8");
    expected.extend([0, 0, 1]); // tx enabled, transmitting, decoding
    be32(&mut expected, 1500);
    be32(&mut expected, 1200);
    qstr(&mut expected, "K0EDL");
    qstr(&mut expected, "OJ11");
    be32(&mut expected, 0); // DX grid
    expected.push(0); // watchdog
    be32(&mut expected, 0); // sub-mode
    expected.push(0); // fast mode
    expected.push(0); // special operating activity
    expected.extend([0xFF; 4]); // tolerance not applicable
    be32(&mut expected, 15);
    qstr(&mut expected, "TDIGI");
    qstr(&mut expected, "CQ K0EDL OJ11");
    let bytes = encode("TDIGI", &Message::Status(sample_status())).unwrap();
    assert_eq!(bytes, expected);
    // Fixed-size fields sit at known offsets: dial frequency immediately after the id.
    assert_eq!(&bytes[21..29], &[0, 0, 0, 0, 0, 0xD6, 0xC0, 0x90]);
}

fn sample_decode() -> Decode {
    Decode {
        new: true,
        time_ms: 45_015_000,
        snr_db: -17,
        dt_s: 0.3,
        df_hz: 1234,
        mode: "~".into(),
        message: "CQ JA1ABC PM95".into(),
        low_confidence: false,
        off_air: false,
    }
}

// Schema 2 Decode verified against Qt 6.4.2 QDataStream (Qt_5_2).
fn decode_packet(dt: [u8; 8]) -> Vec<u8> {
    let mut expected = header(2, "TDIGI");
    expected.push(1);
    expected.extend([0x02, 0xAE, 0xDF, 0xD8]); // 12:30:15.000
    expected.extend([0xFF, 0xFF, 0xFF, 0xEF]); // -17
    expected.extend(dt);
    be32(&mut expected, 1234);
    qstr(&mut expected, "~");
    qstr(&mut expected, "CQ JA1ABC PM95");
    expected.extend([0, 0]);
    expected
}

#[test]
fn decode_exact_bytes() {
    let expected = decode_packet([0x3F, 0xD3, 0x33, 0x33, 0x33, 0x33, 0x33, 0x33]); // 0.3 as double
    assert_eq!(
        encode("TDIGI", &Message::Decode(sample_decode())).unwrap(),
        expected
    );
}

// First positive double read as infinity by Qt 6.4.2 QDataStream >> float.
// The preceding double still rounds to f32::MAX.
const QT_FLOAT_OVERFLOW: f64 = f64::from_bits(0x47ef_ffff_f000_0000);

fn decode_dt_cases() -> impl Iterator<Item = f64> {
    let limits = [
        1e99,
        0.3,
        f64::from_bits(1),
        f64::from(f32::MAX),
        QT_FLOAT_OVERFLOW.next_down(),
        QT_FLOAT_OVERFLOW,
        f64::MAX,
        f64::NAN,
    ];
    // Exercise every binary64 exponent, including zero and infinity, with both signs.
    let exponents = (0..=2047).map(|e| f64::from_bits(e << 52));
    limits.into_iter().chain(exponents).flat_map(|d| [d, -d])
}

#[test]
fn decode_dt_encode_checks_float_range_without_rounding() {
    for dt_s in decode_dt_cases() {
        let message = Message::Decode(Decode {
            dt_s,
            ..sample_decode()
        });
        let encoded = encode("TDIGI", &message);
        if dt_s.abs() < QT_FLOAT_OVERFLOW {
            let expected = decode_packet(dt_s.to_be_bytes());
            assert_eq!(encoded.unwrap(), expected, "{dt_s:e}");
        } else {
            assert_eq!(encoded, Err(EncodeError::InvalidField("dt")), "{dt_s:e}");
        }
    }
}

#[test]
fn decode_dt_parse_checks_float_range_without_rounding() {
    use crate::wsjt_udp::{ParseError, parse_decode};

    for dt_s in decode_dt_cases() {
        let mut packet = decode_packet(dt_s.to_be_bytes());
        for schema in [2_u32, 3] {
            packet[4..8].copy_from_slice(&schema.to_be_bytes());
            let parsed = parse_decode(&packet);
            if dt_s.abs() < QT_FLOAT_OVERFLOW {
                let dt = parsed.unwrap().unwrap().dt_s;
                assert_eq!(dt.to_bits(), dt_s.to_bits(), "schema {schema}, {dt_s:e}");
            } else {
                assert_eq!(
                    parsed,
                    Err(ParseError::InvalidField("dt")),
                    "schema {schema}, {dt_s:e}"
                );
            }
        }
    }
}

#[test]
fn decode_round_trips_through_the_independent_parser() {
    for (mode, parsed_mode) in [
        ("~", crate::decoder::Mode::Ft8),
        ("+", crate::decoder::Mode::Ft4),
    ] {
        for (low, off) in [(false, false), (true, false), (false, true), (true, true)] {
            let decode = Decode {
                mode: mode.into(),
                low_confidence: low,
                off_air: off,
                time_ms: 86_399_999,
                snr_db: 12,
                dt_s: -1.5,
                ..sample_decode()
            };
            let bytes = encode("tdigi slice 2", &Message::Decode(decode)).unwrap();
            let parsed = super::super::parse_decode(&bytes).unwrap().unwrap();
            assert_eq!(parsed.schema, 2);
            assert_eq!(parsed.id, "tdigi slice 2");
            assert!(parsed.new);
            assert_eq!(parsed.time_ms, 86_399_999);
            assert_eq!(parsed.snr_db, 12);
            assert_eq!(parsed.dt_s, -1.5);
            assert_eq!(parsed.df_hz, 1234);
            assert_eq!(parsed.mode, parsed_mode);
            assert_eq!(parsed.message, "CQ JA1ABC PM95");
            assert_eq!(parsed.low_confidence, Some(low));
            assert_eq!(parsed.off_air, Some(off));
        }
    }
}

#[test]
fn ft4_decode_matches_qt_for_every_slot_in_a_utc_day() {
    use crate::{decoder::Mode, wsjt_udp::parse_decode};

    // Qt 6.4.2 QDataStream (Qt_5_2 and Qt_5_4), with float(-0.2) streamed as a double.
    let mut qt = [
        0xAD, 0xBC, 0xCB, 0xDA, 0, 0, 0, 2, 0, 0, 0, 2, // magic, schema, Decode
        0, 0, 0, 6, 0xF0, 0x9F, 0x93, 0xBB, b'-', b'2', 1, // id, new
        0, 0, 0x1D, 0x4C, 0xFF, 0xFF, 0xFF, 0xEF, // 00:00:07.500, -17
        0xBF, 0xC9, 0x99, 0x99, 0xA0, 0, 0, 0, // delta time
        0, 0, 4, 0xD2, 0, 0, 0, 1, b'+', // 1234 Hz, FT4
        0, 0, 0, 13, b'C', b'Q', b' ', b'K', b'1', b'A', b'B', b'C', b' ', b'F', b'N', b'4', b'2',
        0, 0, // low confidence, off air
    ];
    let mut instant = datetime!(2026-12-13 08:00 +08:00);
    let period = time::Duration::nanoseconds(Mode::Ft4.period_nanos().try_into().unwrap());
    for slot in 0..11_520_u32 {
        let time_ms = slot * 7_500;
        let low = slot & 2 != 0;
        let off = slot & 4 != 0;
        qt[23..27].copy_from_slice(&time_ms.to_be_bytes());
        qt[65..].copy_from_slice(&[u8::from(low), u8::from(off)]);

        let decode = Decode {
            time_ms: ms_since_midnight(instant),
            dt_s: f64::from(-0.2_f32),
            mode: decode_symbol(Mode::Ft4).unwrap().into(),
            message: "CQ K1ABC FN42".into(),
            low_confidence: low,
            off_air: off,
            ..sample_decode()
        };
        let bytes = encode("📻-2", &Message::Decode(decode)).unwrap();
        assert_eq!(bytes, qt, "slot {slot}");
        for schema in [2_u32, 3] {
            let mut packet = qt;
            packet[4..8].copy_from_slice(&schema.to_be_bytes());
            let parsed = parse_decode(&packet).unwrap().unwrap();
            assert_eq!(parsed.schema, schema);
            assert_eq!(parsed.id, "📻-2");
            assert!(parsed.new);
            assert_eq!(parsed.snr_db, -17);
            assert_eq!(parsed.dt_s, f64::from(-0.2_f32));
            assert_eq!(parsed.df_hz, 1234);
            assert_eq!(parsed.message, "CQ K1ABC FN42");
            assert_eq!(parsed.mode, Mode::Ft4);
            assert_eq!(parsed.time_ms, time_ms, "slot {slot}, schema {schema}");
            assert_eq!(parsed.low_confidence, Some(low));
            assert_eq!(parsed.off_air, Some(off));
        }
        instant += period;
    }
    assert_eq!(ms_since_midnight(instant), 0);
}

#[test]
fn decode_rejects_values_wsjtx_cannot_represent() {
    for decode in [
        Decode {
            time_ms: 86_400_000,
            ..sample_decode()
        },
        Decode {
            dt_s: f64::NAN,
            ..sample_decode()
        },
        Decode {
            dt_s: f64::INFINITY,
            ..sample_decode()
        },
    ] {
        assert!(encode("TDIGI", &Message::Decode(decode)).is_err());
    }
    assert!(encode("", &Message::Close).is_err());
}

#[test]
fn decode_rejects_empty_and_control_text_in_each_field() {
    use crate::wsjt_udp::{ParseError, parse_decode};

    let check = |bad: &str| {
        for (field, id, mode, message) in [
            ("id", bad, "~", "CQ"),
            ("mode", "TDIGI", bad, "CQ"),
            ("message", "TDIGI", "~", bad),
        ] {
            let decode = Decode {
                mode: mode.into(),
                message: message.into(),
                ..sample_decode()
            };
            assert_eq!(
                encode(id, &Message::Decode(decode)),
                Err(EncodeError::InvalidField(field)),
                "{field} = {bad:?}"
            );

            let mut packet = header(2, id);
            packet.extend([0; 21]); // new, time, SNR, DT, DF
            qstr(&mut packet, mode);
            qstr(&mut packet, message);
            for schema in [2_u32, 3] {
                packet[4..8].copy_from_slice(&schema.to_be_bytes());
                assert_eq!(
                    parse_decode(&packet),
                    Err(ParseError::InvalidField(field)),
                    "schema {schema}, {field} = {bad:?}"
                );
            }
        }
    };
    check("");
    for control in ('\0'..='\x1f').chain('\x7f'..='\u{9f}') {
        check(&format!("A{control}B"));
    }
}

#[test]
fn decode_round_trips_unicode_text() {
    let decode = Decode {
        message: "CQ José 東京 73".into(),
        ..sample_decode()
    };
    let bytes = encode("📻-2", &Message::Decode(decode)).unwrap();
    let parsed = crate::wsjt_udp::parse_decode(&bytes).unwrap().unwrap();
    assert_eq!(parsed.id, "📻-2");
    assert_eq!(parsed.message, "CQ José 東京 73");
}

#[test]
fn decode_encodes_non_ft_mode_symbols() {
    let decode = Decode {
        mode: "#".into(),
        ..sample_decode()
    };
    assert!(encode("TDIGI", &Message::Decode(decode)).is_ok());
}

fn datetime_bytes(value: OffsetDateTime) -> Vec<u8> {
    let mut out = Writer::default();
    out.qdatetime_utc(value).unwrap();
    out.into_bytes()
}

#[test]
fn utc_bounds_fail_without_writing_a_partial_datetime() {
    let mut out = Writer::default();
    out.u8(42);
    let time = datetime!(9999-12-31 23:59:59.999_999 -08:00);
    assert!(out.qdatetime_utc(time).is_err());
    assert_eq!(out.into_bytes(), [42]);
}

#[test]
fn utc_bounds_still_have_a_time_of_day() {
    assert_eq!(
        ms_since_midnight(datetime!(9999-12-31 23:59:59.999_999 -08:00)),
        28_799_999
    );
    assert_eq!(
        ms_since_midnight(datetime!(1969-12-31 23:59:59.999_999 UTC)),
        86_399_999
    );
}

#[test]
fn qdatetime_julian_day_edges() {
    // Julian day numbers are independent constants, not derived from the encoder.
    let cases: &[(OffsetDateTime, [u8; 13])] = &[
        (
            datetime!(1970-01-01 00:00:00 UTC),
            [0, 0, 0, 0, 0, 0x25, 0x3D, 0x8C, 0, 0, 0, 0, 1], // JD 2440588
        ),
        (
            datetime!(2000-01-01 12:00:00 UTC),
            [0, 0, 0, 0, 0, 0x25, 0x68, 0x59, 0x02, 0x93, 0x2E, 0x00, 1], // JD 2451545
        ),
        (
            datetime!(2024-02-29 23:59:59.999_999 UTC),
            [0, 0, 0, 0, 0, 0x25, 0x8A, 0xD2, 0x05, 0x26, 0x5B, 0xFF, 1], // JD 2460370
        ),
        (
            datetime!(1858-11-17 00:00:00 UTC),
            [0, 0, 0, 0, 0, 0x24, 0x9F, 0x01, 0, 0, 0, 0, 1], // MJD 0 = JD 2400001
        ),
    ];
    for (value, expected) in cases {
        assert_eq!(datetime_bytes(*value), expected, "{value}");
    }
    // A local time is converted to UTC, including across the date boundary.
    let local = datetime!(2026-12-13 07:30:00 +08:00);
    let mut expected = 2_461_387i64.to_be_bytes().to_vec();
    expected.extend(84_600_000u32.to_be_bytes());
    expected.push(1);
    assert_eq!(datetime_bytes(local), expected);
}

fn sample_qso() -> QsoLogged {
    QsoLogged {
        time_off: datetime!(2026-12-13 04:01:30 UTC),
        dx_call: "JA1ABC".into(),
        dx_grid: "PM95".into(),
        tx_frequency_hz: 14_075_500,
        mode: "FT8".into(),
        report_sent: "-08".into(),
        report_received: "-12".into(),
        tx_power: "100".into(),
        comments: "Zoë via TDIGI".into(),
        name: "".into(),
        time_on: datetime!(2026-12-13 04:00:00 UTC),
        operator_call: "".into(),
        my_call: "K0EDL".into(),
        my_grid: "OJ11xi".into(),
        exchange_sent: "".into(),
        exchange_received: "".into(),
        propagation_mode: "".into(),
    }
}

#[test]
fn qso_logged_exact_bytes() {
    let mut expected = header(5, "TDIGI");
    expected.extend(2_461_388i64.to_be_bytes());
    expected.extend(14_490_000u32.to_be_bytes());
    expected.push(1);
    qstr(&mut expected, "JA1ABC");
    qstr(&mut expected, "PM95");
    expected.extend(14_075_500u64.to_be_bytes());
    qstr(&mut expected, "FT8");
    qstr(&mut expected, "-08");
    qstr(&mut expected, "-12");
    qstr(&mut expected, "100");
    be32(&mut expected, 14); // "Zoë via TDIGI" is 13 characters, 14 UTF-8 bytes
    expected.extend("Zo\u{eb} via TDIGI".as_bytes());
    be32(&mut expected, 0);
    expected.extend(2_461_388i64.to_be_bytes());
    expected.extend(14_400_000u32.to_be_bytes());
    expected.push(1);
    be32(&mut expected, 0);
    qstr(&mut expected, "K0EDL");
    qstr(&mut expected, "OJ11xi");
    for _ in 0..3 {
        be32(&mut expected, 0);
    }
    assert_eq!(
        encode("TDIGI", &Message::QsoLogged(sample_qso())).unwrap(),
        expected
    );
    let missing = QsoLogged {
        dx_call: "".into(),
        ..sample_qso()
    };
    assert!(encode("TDIGI", &Message::QsoLogged(missing)).is_err());
}

#[test]
fn logged_adif_exact_bytes_and_size_limit() {
    let adif = "<programid:5>TDIGI\r\n<EOH>\n<call:6>JA1ABC <eor>";
    let mut expected = header(12, "TDIGI");
    qstr(&mut expected, adif);
    assert_eq!(
        encode("TDIGI", &Message::LoggedAdif(adif.into())).unwrap(),
        expected
    );
    assert!(encode("TDIGI", &Message::LoggedAdif(String::new())).is_err());
    let huge = "x".repeat(MAX_DATAGRAM);
    assert!(matches!(
        encode("TDIGI", &Message::LoggedAdif(huge)),
        Err(EncodeError::TooLarge(_))
    ));
}

#[test]
fn qbytearray_null_empty_and_utf8() {
    let mut out = Writer::default();
    out.utf8(None).unwrap();
    out.utf8(Some("")).unwrap();
    out.utf8(Some("日本")).unwrap();
    assert_eq!(
        out.into_bytes(),
        [
            0xFF, 0xFF, 0xFF, 0xFF, 0, 0, 0, 0, 0, 0, 0, 6, 0xE6, 0x97, 0xA5, 0xE6, 0x9C, 0xAC
        ]
    );
}

#[test]
fn mode_names_match_wsjtx() {
    use crate::decoder::Mode;
    assert_eq!(decode_symbol(Mode::Ft8), Some("~"));
    assert_eq!(decode_symbol(Mode::Ft4), Some("+"));
    assert_eq!(decode_symbol(Mode::Js8), None);
    assert_eq!(status_mode(Mode::Ft4), Some("FT4"));
    assert_eq!(status_mode(Mode::Cw), None);
}

#[test]
fn ms_since_midnight_truncates_submillisecond() {
    assert_eq!(
        ms_since_midnight(datetime!(2026-12-13 00:00:00.000_999 UTC)),
        0
    );
    assert_eq!(
        ms_since_midnight(datetime!(2026-12-13 23:59:59.999_999 UTC)),
        86_399_999
    );
    assert_eq!(ms_since_midnight(datetime!(2026-12-13 01:00:00 +01:00)), 0);
}
