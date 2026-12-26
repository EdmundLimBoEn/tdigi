//! Reader and minimal writer for ADI records. Lengths are bytes, including in
//! unknown fields.
use crate::{awards::Qso, dxcc::CountryFile};
use std::collections::HashMap;

const MAX_BYTES: usize = 64 * 1024 * 1024;

#[derive(Clone, Debug)]
pub struct AdifRecord {
    pub qso: Qso,
    pub qrz_log_id: Option<u64>,
    pub swl: bool,
}

impl AdifRecord {
    /// Listening reports can have their own confirmations, but don't count as contacts.
    pub fn into_contact(self) -> Option<Qso> {
        (!self.swl).then_some(self.qso)
    }
}

/// Parse a complete ADI file before making any changes to the award store.
/// Only two-way contacts count towards awards.
pub fn parse(input: &str, countries: &CountryFile) -> crate::Result<Vec<Qso>> {
    Ok(parse_records(input, countries)?
        .into_iter()
        .filter_map(AdifRecord::into_contact)
        .collect())
}

/// Keep every record, including SWL reports, in order for QRZ log ID reconciliation.
pub fn parse_records(input: &str, countries: &CountryFile) -> crate::Result<Vec<AdifRecord>> {
    if input.len() > MAX_BYTES {
        return Err("ADIF file too large".into());
    }
    let mut remaining = input;
    let mut fields = HashMap::new();
    let mut records = Vec::new();
    while let Some(start) = remaining.find('<') {
        remaining = &remaining[start + 1..];
        let end = remaining.find('>').ok_or("unterminated ADIF tag")?;
        let tag = &remaining[..end];
        remaining = &remaining[end + 1..];
        if tag.eq_ignore_ascii_case("EOH") {
            if fields.contains_key("SWL") {
                return Err("invalid ADIF field".into());
            }
            fields.clear();
            continue;
        }
        if tag.eq_ignore_ascii_case("EOR") {
            let mut qso = to_qso(&fields, countries)?;
            let swl = fields
                .get("SWL")
                .is_some_and(|v| v.eq_ignore_ascii_case("Y"));
            if swl {
                // Filtering bypasses the store's validation. A malformed report
                // must still abort a full QRZ replacement or local import.
                qso.normalize()?;
            }
            records.push(AdifRecord {
                qso,
                swl,
                qrz_log_id: fields
                    .get("APP_QRZLOG_LOGID")
                    .filter(|s| !s.is_empty())
                    .map(|s| s.parse())
                    .transpose()?,
            });
            fields.clear();
            continue;
        }
        let mut parts = tag.split(':');
        let name = parts.next().unwrap_or("").trim().to_ascii_uppercase();
        let length = parts.next().ok_or("invalid ADIF field")?.parse::<usize>()?;
        if name.is_empty()
            || !name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
            || parts.clone().count() > 1
            || length > remaining.len()
            || !remaining.is_char_boundary(length)
        {
            return Err("invalid ADIF field".into());
        }
        let (value, rest) = remaining.split_at(length);
        if name == "SWL"
            && (fields.contains_key(&name) || !matches!(value, "" | "Y" | "y" | "N" | "n"))
        {
            return Err("invalid ADIF field".into());
        }
        remaining = rest;
        fields.insert(name, value.trim().to_string());
    }
    if !fields.is_empty() {
        return Err("incomplete ADIF record".into());
    }
    Ok(records)
}

fn to_qso(fields: &HashMap<String, String>, countries: &CountryFile) -> crate::Result<Qso> {
    let required = |name: &str| {
        fields
            .get(name)
            .filter(|v| !v.is_empty())
            .cloned()
            .ok_or("missing ADIF QSO field")
    };
    let call = required("CALL")?;
    let dxcc = match fields.get("DXCC").filter(|s| !s.is_empty()) {
        Some(code) => Some(code.parse::<u16>()?),
        None => countries.lookup(&call).and_then(|entity| entity.dxcc_code),
    };
    let mode = fields
        .get("SUBMODE")
        .filter(|v| !v.is_empty())
        .cloned()
        .unwrap_or(required("MODE")?);
    let band = match fields.get("BAND").filter(|v| !v.is_empty()) {
        Some(band) => band.clone(),
        None => band_from_frequency(&required("FREQ")?)
            .ok_or("unknown ADIF frequency band")?
            .to_string(),
    };
    let confirmed = ["QSL_RCVD", "LOTW_QSL_RCVD", "DCL_QSL_RCVD"]
        .iter()
        .any(|key| {
            fields
                .get(*key)
                .is_some_and(|v| v.eq_ignore_ascii_case("Y"))
        });
    Ok(Qso {
        call,
        date: required("QSO_DATE")?,
        time: required("TIME_ON")?,
        band,
        mode,
        dxcc,
        confirmed,
        state: fields.get("STATE").cloned(),
        cq_zone: fields
            .get("CQZ")
            .filter(|s| !s.is_empty())
            .map(|s| s.parse())
            .transpose()?,
        grid: fields.get("GRIDSQUARE").cloned(),
    })
}

/// ADI header as WSJT-X writes it before a Logged ADIF record.
pub fn header(program_id: &str, program_version: &str) -> String {
    let mut out = String::from("\n<adif_ver:5>3.1.0\n");
    write_tag(&mut out, "programid", program_id);
    out.push('\n');
    write_tag(&mut out, "programversion", program_version);
    out.push_str("\n<EOH>\n");
    out
}

fn write_tag(out: &mut String, name: &str, value: &str) {
    out.push_str(&format!("<{name}:{}>{value}", value.len()));
}

/// Append one field followed by a space; empty values are omitted.
pub fn write_field(out: &mut String, name: &str, value: &str) {
    if !value.is_empty() {
        write_tag(out, name, value);
        out.push(' ');
    }
}

/// Lower-case ADIF band for a frequency in hertz.
pub fn band_from_hz(hz: u64) -> Option<&'static str> {
    BANDS
        .iter()
        .find(|(_, low, high)| (*low..=*high).contains(&hz))
        .map(|(band, _, _)| *band)
}

const BANDS: &[(&str, u64, u64)] = &[
    ("160m", 1_800_000, 2_000_000),
    ("80m", 3_500_000, 4_000_000),
    ("60m", 5_060_000, 5_450_000),
    ("40m", 7_000_000, 7_300_000),
    ("30m", 10_100_000, 10_150_000),
    ("20m", 14_000_000, 14_350_000),
    ("17m", 18_068_000, 18_168_000),
    ("15m", 21_000_000, 21_450_000),
    ("12m", 24_890_000, 24_990_000),
    ("10m", 28_000_000, 29_700_000),
    ("6m", 50_000_000, 54_000_000),
    ("2m", 144_000_000, 148_000_000),
];

fn band_from_frequency(value: &str) -> Option<&'static str> {
    let mhz = value.parse::<f64>().ok()?;
    [
        ("160M", 1.8, 2.0),
        ("80M", 3.5, 4.0),
        ("60M", 5.0, 5.5),
        ("40M", 7.0, 7.3),
        ("30M", 10.1, 10.15),
        ("20M", 14.0, 14.35),
        ("17M", 18.068, 18.168),
        ("15M", 21.0, 21.45),
        ("12M", 24.89, 24.99),
        ("10M", 28.0, 29.7),
        ("6M", 50.0, 54.0),
        ("2M", 144.0, 148.0),
    ]
    .into_iter()
    .find_map(|(band, low, high)| (mhz >= low && mhz <= high).then_some(band))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::awards::AwardStore;

    #[test]
    fn import_respects_lengths_submode_and_explicit_entity() {
        let countries = CountryFile::bundled();
        let input = "header <ADIF_VER:5>3.1.5<EOH><CALL:6>9V1ABC<QSO_DATE:8>20261209<TIME_ON:4>1234<FREQ:6>14.074<MODE:4>MFSK<SUBMODE:3>FT8<DXCC:3>291<LOTW_QSL_RCVD:1>Y<COMMENT:5><EOR><EOR>";
        let contacts = parse(input, &countries).unwrap();
        let mut store = AwardStore::default();
        store.merge(contacts).unwrap();
        assert!(store.status(291, "20M", "FT8").band_mode_confirmed);
        assert!(!store.status(381, "20M", "FT8").entity_worked);
    }

    #[test]
    fn rejects_incomplete_and_length_corrupted_records() {
        let countries = CountryFile::bundled();
        for input in [
            "<CALL:8>K1ABC",
            "<CALL:2>K1",
            "<CALL:x>K1<EOR>",
            "<CALL:1>é<EOR>",
        ] {
            assert!(parse(input, &countries).is_err(), "{input}");
        }
    }

    #[test]
    fn qrz_log_id_is_preserved_for_confirmation_matching() {
        let countries = CountryFile::bundled();
        let input = "<CALL:4>W1AW<QSO_DATE:8>20261209<TIME_ON:4>1234<BAND:3>20m<MODE:3>FT8<APP_QRZLOG_LOGID:9>123456789<STATE:2>CT<CQZ:1>5<GRIDSQUARE:4>FN31<EOR>";
        let rows = parse_records(input, &countries).unwrap();
        assert_eq!(rows[0].qrz_log_id, Some(123456789));
        assert_eq!(rows[0].qso.dxcc, Some(291));
        assert_eq!(rows[0].qso.state.as_deref(), Some("CT"));
        assert_eq!(rows[0].qso.cq_zone, Some(5));
        assert_eq!(rows[0].qso.grid.as_deref(), Some("FN31"));
    }

    #[test]
    fn damaged_adi_input_does_not_panic() {
        let countries = CountryFile::bundled();
        let sample = b"<CALL:4>W1AW<QSO_DATE:8>20261209<TIME_ON:4>1234<BAND:3>20m<MODE:3>FT8<EOR>";
        let mut seed = 0x5eed_u32;
        for _ in 0..2000 {
            let mut bytes = sample.to_vec();
            for _ in 0..3 {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                let index = seed as usize % bytes.len();
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                bytes[index] = (seed >> 24) as u8;
            }
            let _ = parse(&String::from_utf8_lossy(&bytes), &countries);
        }
    }

    #[test]
    fn swl_reports_cannot_create_awards_or_confirm_a_matching_contact() {
        let countries = CountryFile::bundled();
        let key =
            "<CALL:4>W1AW<QSO_DATE:8>20261225<TIME_ON:6>000000<BAND:2>6m<MODE:3>FT8<DXCC:3>291";
        let report = format!("{key}<GRIDSQUARE:4>FN31<SWL:1:B>Y<QSL_RCVD:1>Y<EOR>");
        let mut store = AwardStore::default();
        store.merge(parse(&report, &countries).unwrap()).unwrap();
        assert!(!store.index().status(291, "6M", "FT8").entity_worked);

        let contact = format!("{key}<EOR>");
        store.merge(parse(&contact, &countries).unwrap()).unwrap();
        let mixed = format!("{report}{key}<swl:1>y<LOTW_QSL_RCVD:1>Y<EOR>{contact}");
        let records = parse_records(&mixed, &countries).unwrap();
        assert_eq!(
            records.iter().map(|r| r.swl).collect::<Vec<_>>(),
            [true, true, false]
        );
        assert!(records[0].qso.confirmed && records[1].qso.confirmed);
        let contacts = parse(&mixed, &countries).unwrap();
        assert_eq!(store.merge(contacts).unwrap(), 1);
        let status = store.index().status(291, "6M", "FT8");
        assert!(status.band_mode_worked && !status.entity_confirmed);
        assert_eq!(store.qsos().next().unwrap().grid, None);

        let confirmed = format!("{key}<SWL:1>n<DCL_QSL_RCVD:1>Y<EOR>");
        store.merge(parse(&confirmed, &countries).unwrap()).unwrap();
        assert_eq!(store.qsos().count(), 1);
        assert!(store.index().status(291, "6M", "FT8").band_mode_confirmed);
    }

    #[test]
    fn swl_field_obeys_record_boundaries_and_boolean_syntax() {
        let countries = CountryFile::bundled();
        let contact = "<CALL:4>W1AW<QSO_DATE:8>20261209<TIME_ON:4>1234<BAND:3>20m<MODE:3>FT8";
        let malformed = contact.replace("20261209", "abcdefgh");
        assert!(
            parse(
                &format!("{contact}<EOR>{malformed}<SWL:1>Y<EOR>"),
                &countries
            )
            .is_err()
        );
        let misplaced = format!("<SWL:1>Y<EOH>{contact}<EOR>");
        assert!(parse(&misplaced, &countries).is_err());
        for field in ["<SWL:0>", "<SWL:1>N", "<COMMENT:8><SWL:1>Y"] {
            let text = format!("{contact}<SWL:1>Y<EOR>{contact}{field}<EOR>");
            assert_eq!(parse(&text, &countries).unwrap().len(), 1, "{field}");
        }
        for field in [
            "<SWL:1>1",
            "<SWL:2> N",
            "<SWL:1>Y<swl:1>n",
            "<SWL:1>N<SWL:0>",
        ] {
            let text = format!("{contact}<EOR>{contact}{field}<EOR>");
            assert!(parse(&text, &countries).is_err(), "{field}");
        }
    }
}
