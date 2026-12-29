use super::*;
use crate::{decoder::parse_jt9, reporter::parse_message};
use time::macros::datetime;

#[test]
fn reference_hashes() {
    // Printed by calling ihashcall(c,10/12/22) with CHARACTER(13) c in the
    // pinned WS 3.2.0 260924 lib/77bit/packjt77.f90, including an 11-byte call.
    for (call, a, b, c) in [
        ("K0EDL", 669, 2679, 2743892),
        ("K1ABC", 712, 2851, 2920267),
        ("PJ4/K1ABC", 346, 1387, 1420834),
        ("PA9XYZ", 542, 2171, 2223199),
        ("G4ABC", 171, 685, 702035),
        ("G4ABC/P", 802, 3211, 3288979),
        ("W1AW/R", 935, 3740, 3830299),
        ("EA8/K1ABC/P", 62, 249, 255384),
    ] {
        assert_eq!(
            keys(call),
            Some([Key::H10(a), Key::H12(b), Key::H22(c)]),
            "{call}"
        );
    }
}

// WSJT-X ft8code "PA9XYZ G4ABC IO91" and "<PA9XYZ> <G4ABC> 580256 KP40HU".
const FULL: &str = "10110111101110101100010101000000010010000110000010110011000011111000010011001";
const EU: &str = "10000111101100101010110110010100110110001000000000101010111011110110111100101";
const UNKNOWN: &str = "<...> <...> 580256 KP40HU";

#[test]
fn learns_only_full_calls_and_resolves_before_delivery() {
    let row = |text: &str, bits: &str| format!("120000 -12 -0.2 2200 ~  {text:<37}    {bits}\n");
    let text = row(UNKNOWN, EU)
        + &row("PA9XYZ G4ABC IO91", FULL)
        + &row(UNKNOWN, EU)
        + "<DecodeFinished> 0 3 0";
    let rows = parse_jt9(&text, datetime!(2026-12-04 12:00 UTC), "rx", 14_074_000).unwrap();
    assert_eq!(rows[0].message, UNKNOWN);
    assert_eq!(rows[2].message, "<PA9XYZ> <G4ABC> 580256 KP40HU");
    let identity = parse_message(&rows[2].message).unwrap();
    assert_eq!(identity.sender, "G4ABC");
    assert_eq!(identity.addressee.as_deref(), Some("PA9XYZ"));
    assert_eq!(identity.grid.as_deref(), Some("KP40hu"));
    assert!(
        parse_jt9(
            &text.replace(EU, &"x".repeat(77)),
            rows[0].slot_utc,
            "rx",
            0
        )
        .is_err()
    );
}

#[test]
fn collisions_and_expiration_survive_restart() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("callsigns");
    let mut t = Table::load(&path, 100);
    t.learn("W9AW", 100);
    t.learn("W134AW", 101);
    assert_eq!(t.lookup(Key::H12(2168)), Some("W134AW"));
    assert_eq!(t.lookup(Key::H22(2220595)), Some("W9AW"));
    t.learn("w9aw", 102);
    t.persist(102).unwrap();
    let mut loaded = Table::load(&path, 103);
    assert_eq!(loaded.lookup(Key::H12(2168)), Some("W9AW"));
    loaded.expire(101 + MAX_AGE);
    assert_eq!(loaded.lookup(Key::H12(2168)), Some("W9AW"));
    loaded.expire(102 + MAX_AGE);
    assert!(loaded.index.is_empty());
    assert!(Table::load(&path, 102 + MAX_AGE).index.is_empty());
}

#[test]
fn mixed_hash_widths_suffixes_and_station() {
    let calls = Callsigns::default();
    calls.set_station(" k0edl ");
    calls.remember_message("<KH1/KH7Z> W1AW -12");
    let mut t = calls.0.lock().unwrap();
    // Independent 77-bit payloads from WSJT-X ft8code.
    for (bits, text, expected) in [
        (
            "00001001101111011110001101010000110000101001001110111000001100100101001001000",
            "K1ABC RR73; W9XYZ <...> -12",
            "K1ABC RR73; W9XYZ <KH1/KH7Z> -12",
        ),
        (
            "10100111011100000000000110100011101000110001000111001010101000000000010110100",
            "<...> PJ4/K1ABC 73",
            "<K0EDL> PJ4/K1ABC 73",
        ),
        (
            "10100111011100000000000110100011101000110001000111001010101000000000011100100",
            "PJ4/K1ABC <...> RR73",
            "PJ4/K1ABC <K0EDL> RR73",
        ),
        (
            "00000011010100101011000010100000010111111111010101101000100111111010100111001",
            "<...> W1AW -12",
            "<PJ4/K1ABC> W1AW -12",
        ),
        (
            "00001011111111101010110100010000000110101001010110000101000111111001110101001",
            "W1AW <...> RR73",
            "W1AW <PJ4/K1ABC> RR73",
        ),
    ] {
        let mut msg = text.to_owned();
        t.process_message(&mut msg, Some(u128::from_str_radix(bits, 2).unwrap()), 100);
        assert_eq!(msg, expected);
        assert!(parse_message(&msg).is_some());
    }
    t.process_message(&mut "CQ W1AW/R FN31".into(), None, 101);
    t.process_message(&mut "CQ G4ABC/P IO91".into(), None, 101);
    assert_eq!(t.lookup(Key::H22(3830299)), Some("W1AW/R"));
    assert_eq!(t.lookup(Key::H12(3211)), Some("G4ABC/P"));
    assert_eq!(t.lookup(Key::H22(702035)), None);
    t.process_message(&mut "CQ G4ABC IO91".into(), Some(0), 102);
    assert_eq!(t.lookup(Key::H22(702035)), None);
}

#[test]
fn packed_call_fields_in_field_day_rtty_and_wspr() {
    let mut t = Table::default();
    t.learn("PJ4/K1ABC", 1);
    // packjt77 NTOKENS plus the reference 22-bit value above. Offsets
    // follow formats 1030, 1040 and 2030 (WSPR type 3), respectively.
    let field = 2_063_592u128 + 1_420_834;
    for (bits, text) in [
        ((field << 21) | (3 << 3), "W1AW <...> 6A WI"),
        ((field << 21) | (4 << 3), "W1AW <...> R 18A EMA"),
        ((1 << 76) | (field << 20) | 3, "TU; W1AW <...> R 579 WI"),
        ((field << 49) | (6 << 3), "<...> KP40 37"),
        ((1_420_834 << 55) | (2 << 27) | (6 << 3), "<...> KP40HU"),
    ] {
        let mut msg = text.to_owned();
        t.process_message(&mut msg, Some(bits), 2);
        assert_eq!(msg, text.replace("<...>", "<PJ4/K1ABC>"));
        assert_eq!(parse_message(&msg).unwrap().sender, "PJ4/K1ABC");
    }
}

#[test]
fn a_hash_only_decode_never_renews_the_cached_entry() {
    let mut table = Table::default();
    table.learn("G4ABC", 1);
    let bits = Some(u128::from_str_radix(EU, 2).unwrap());
    let mut first = UNKNOWN.to_owned();
    table.process_message(&mut first, bits, MAX_AGE);
    assert_eq!(first, "<...> <G4ABC> 580256 KP40HU");
    table.expire(MAX_AGE + 1);
    let mut second = UNKNOWN.to_owned();
    table.process_message(&mut second, bits, MAX_AGE + 1);
    assert_eq!(second, UNKNOWN);
}

#[test]
fn typed_calls_and_exact_country_exceptions() {
    let calls = Callsigns::default();
    calls.remember_message("cq dx w1aw fn31");
    calls.remember_message("K1ABC RR73; W9XYZ <KH1/KH7Z> -12");
    let mut table = calls.0.lock().unwrap();
    table.process_message(&mut "CQ RAEM".into(), None, now());
    // ihashcall values from the same reference probe as reference_hashes.
    assert_eq!(table.lookup(Key::H22(299915)), Some("W1AW"));
    assert_eq!(table.lookup(Key::H10(201)), Some("KH1/KH7Z"));
    assert_eq!(table.lookup(Key::H22(1030328)), Some("RAEM"));
    assert_eq!(parse_message("K1ABC <RAEM> 73").unwrap().sender, "RAEM");
}

#[test]
fn oldest_distinct_call_is_evicted_without_expiring_the_station() {
    let calls = Callsigns::default();
    calls.set_station("K0EDL");
    let mut table = calls.0.lock().unwrap();
    table.learn("K1ABC", 0);
    for i in 0..CAPACITY {
        let call = format!("W{i}XYZ");
        table.learn(&call, 1);
        table.learn(&call, 2);
    }
    assert_eq!(table.entries.len(), CAPACITY);
    assert_eq!(table.lookup(Key::H22(2920267)), None);
    assert_eq!(table.entries.front().unwrap().0, "W0XYZ");
    table.expire(2 + MAX_AGE);
    assert_eq!(table.lookup(Key::H22(2743892)), Some("K0EDL"));
}
