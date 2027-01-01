//! Read and write ADI. Lengths are bytes except for a Log4OM file import quirk.
use crate::{awards::Qso, dxcc::CountryFile};
use std::collections::HashMap;

pub(crate) const MAX_BYTES: usize = 64 * 1024 * 1024;

#[derive(Clone, Debug)]
pub struct AdifRecord {
    pub qso: Qso,
    pub qrz_log_id: Option<u64>,
    pub swl: bool,
    pub(crate) range: std::ops::Range<usize>,
}

impl AdifRecord {
    /// Listening reports can have their own confirmations, but don't count as contacts.
    pub fn into_contact(self) -> Option<Qso> {
        (!self.swl).then_some(self.qso)
    }
}

/// Both the file reader and the QRZ page splitter must reject an EOH
/// that would discard part of a contact. Contact fields may precede CALL.
#[derive(Default)]
pub struct HeaderState {
    closed: bool,
}

impl HeaderState {
    pub fn observe_field(&mut self, name: &str) {
        // QRZ puts its log ID, first confirmation date and current status
        // on contacts. Unknown header extensions remain valid.
        const CONTACT_FIELDS: &[&str] = &[
            "CALL",
            "SWL",
            "QSO_DATE",
            "TIME_ON",
            "QSO_DATE_OFF",
            "TIME_OFF",
            "STATION_CALLSIGN",
            "OPERATOR",
            "MY_GRIDSQUARE",
            "COMMENT",
            "RST_SENT",
            "RST_RCVD",
            "QSL_SENT",
            "BAND",
            "FREQ",
            "MODE",
            "SUBMODE",
            "DXCC",
            "QSL_RCVD",
            "LOTW_QSL_RCVD",
            "DCL_QSL_RCVD",
            "STATE",
            "CQZ",
            "GRIDSQUARE",
            "APP_QRZLOG_LOGID",
            "APP_QRZLOG_STATUS",
            "APP_QRZLOG_QSLDATE",
        ];
        if !self.closed
            && CONTACT_FIELDS
                .iter()
                .any(|key| name.eq_ignore_ascii_case(key))
        {
            self.closed = true;
        }
    }

    pub fn end_header(&mut self) -> crate::Result<()> {
        if self.closed {
            return Err("Unexpected ADIF header ending. Check the record boundaries.".into());
        }
        self.closed = true;
        Ok(())
    }
}

/// Read an ADI file using the same byte limit as in-memory imports.
pub fn parse_file(path: &std::path::Path, countries: &CountryFile) -> crate::Result<Vec<Qso>> {
    parse(&read_file(path)?, countries)
}

pub fn read_file(path: &std::path::Path) -> crate::Result<String> {
    use std::io::Read;

    const INVALID_FILE: &str = "Expected a regular file up to 64 MiB.";
    let (file, metadata) = match crate::regular_file::open(path, "file") {
        Err(e) if e.kind() == std::io::ErrorKind::InvalidInput => return Err(INVALID_FILE.into()),
        other => other?,
    };
    if metadata.len() > MAX_BYTES as u64 {
        return Err(INVALID_FILE.into());
    }
    // Read one extra byte so parse can reject a log that grew after the check.
    let mut input = String::new();
    file.take(MAX_BYTES as u64 + 1).read_to_string(&mut input)?;
    Ok(input)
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
    let mut records = Vec::new();
    scan(input, false, |fields, range| {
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
            range,
            qso,
            swl,
            qrz_log_id: fields
                .get("APP_QRZLOG_LOGID")
                .filter(|s| !s.is_empty())
                .map(|s| s.parse())
                .transpose()?,
        });
        Ok(())
    })?;
    Ok(records)
}

pub(crate) fn scan(
    input: &str,
    local_import: bool,
    mut visit: impl FnMut(HashMap<String, String>, std::ops::Range<usize>) -> crate::Result<()>,
) -> crate::Result<()> {
    let mut character_lengths = false;
    if input.len() > MAX_BYTES {
        return Err("ADIF file too large".into());
    }
    let mut remaining = input;
    let mut record_start = 0;
    let mut fields = HashMap::<String, String>::new();

    let mut header = HeaderState::default();
    while let Some(start) = remaining.find('<') {
        remaining = &remaining[start + 1..];
        let end = remaining.find('>').ok_or("unterminated ADIF tag")?;
        let tag = &remaining[..end];
        remaining = &remaining[end + 1..];
        if tag.eq_ignore_ascii_case("EOH") {
            header.end_header()?;
            // Log4OM 2 emits UTF-8 data with character counts even in ADI.
            // Do not change the byte boundaries used by QRZ reconciliation.
            character_lengths = local_import
                && fields
                    .get("PROGRAMID")
                    .is_some_and(|id| id.eq_ignore_ascii_case("LOG4OM2"));
            record_start = input.len() - remaining.len();
            fields.clear();
            continue;
        }
        if tag.eq_ignore_ascii_case("EOR") {
            let end = input.len() - remaining.len();
            visit(std::mem::take(&mut fields), record_start..end)?;
            record_start = end;
            continue;
        }
        let mut parts = tag.split(':');
        let raw_name = parts.next().unwrap_or("");
        let name = raw_name.trim().to_ascii_uppercase();
        let digits = parts.next().ok_or("invalid ADIF field")?;
        if !digits.bytes().all(|c| c.is_ascii_digit()) {
            return Err("invalid ADIF length".into());
        }
        let mut length = digits.parse::<usize>()?;
        if character_lengths
            && length <= remaining.len()
            && !remaining.as_bytes()[..length].is_ascii()
        {
            let mut chars = remaining.chars();
            chars.nth(length - 1).ok_or("invalid ADIF length")?;
            length = remaining.len() - chars.as_str().len();
        }
        let field_type = parts.next();
        if name.is_empty()
            || !valid_field_name(raw_name, &name)
            || parts.next().is_some()
            || length > remaining.len()
            || !remaining.is_char_boundary(length)
        {
            return Err("invalid ADIF field".into());
        }
        let (value, rest) = remaining.split_at(length);
        if !valid_line_breaks(value, field_type)
            || (name == "SWL" && !matches!(value, "" | "Y" | "y" | "N" | "n"))
        {
            return Err("invalid ADIF field".into());
        }
        remaining = rest;
        header.observe_field(&name);
        // A missing EOR can otherwise attach the previous contact's QSL to a new call.
        let value = if local_import { value } else { value.trim() };
        if fields.insert(name, value.to_string()).is_some() {
            return Err("Repeated ADIF field. Check for a missing record separator.".into());
        }
    }
    if !fields.is_empty() {
        return Err("incomplete ADIF record".into());
    }
    Ok(())
}

// ADIF 3.1.8 III.B.10, https://www.adif.org/318/ADIF_318.htm#Mode_Enumeration
pub(crate) fn standard_mode(mode: &str) -> bool {
    matches!(
        mode,
        "AM" | "ARDOP"
            | "ATV"
            | "CHIP"
            | "CLO"
            | "CONTESTI"
            | "CW"
            | "DIGITALVOICE"
            | "DOMINO"
            | "DYNAMIC"
            | "FAX"
            | "FM"
            | "FSK"
            | "FSK441"
            | "FT8"
            | "HELL"
            | "ISCAT"
            | "JT4"
            | "JT44"
            | "JT65"
            | "JT6M"
            | "JT9"
            | "MFSK"
            | "MSK144"
            | "MT63"
            | "MTONE"
            | "OFDM"
            | "OLIVIA"
            | "OPERA"
            | "PAC"
            | "PAX"
            | "PKT"
            | "PSK"
            | "PSK2K"
            | "Q15"
            | "QRA64"
            | "ROS"
            | "RTTY"
            | "RTTYM"
            | "SSB"
            | "SSTV"
            | "T10"
            | "THOR"
            | "THRB"
            | "TOR"
            | "V4"
            | "VOI"
            | "WINMOR"
            | "WSPR"
    )
}

pub(crate) fn submode_parent(mode: &str) -> Option<&'static str> {
    match mode {
        "CHIP64" | "CHIP128" => Some("CHIP"),
        "PCW" => Some("CW"),
        "C4FM" | "DMR" | "DSTAR" | "FREEDV" | "M17" => Some("DIGITALVOICE"),
        "DOM-M" | "DOM4" | "DOM5" | "DOM8" | "DOM11" | "DOM16" | "DOM22" | "DOM44" | "DOM88"
        | "DOMINOEX" | "DOMINOF" => Some("DOMINO"),
        "FREEDATA" | "VARA HF" | "VARA SATELLITE" | "VARA FM 1200" | "VARA FM 9600" => {
            Some("DYNAMIC")
        }
        "SCAMP_FAST" | "SCAMP_SLOW" | "SCAMP_VSLOW" => Some("FSK"),
        "FMHELL" | "FSKH105" | "FSKH245" | "FSKHELL" | "HELL80" | "HELLX5" | "HELLX9" | "HFSK"
        | "PSKHELL" | "SLOWHELL" => Some("HELL"),
        "ISCAT-A" | "ISCAT-B" => Some("ISCAT"),
        "JT4A" | "JT4B" | "JT4C" | "JT4D" | "JT4E" | "JT4F" | "JT4G" => Some("JT4"),
        "JT65A" | "JT65B" | "JT65B2" | "JT65C" | "JT65C2" => Some("JT65"),
        "JT9-1" | "JT9-2" | "JT9-5" | "JT9-10" | "JT9-30" | "JT9A" | "JT9B" | "JT9C" | "JT9D"
        | "JT9E" | "JT9E FAST" | "JT9F" | "JT9F FAST" | "JT9G" | "JT9G FAST" | "JT9H"
        | "JT9H FAST" => Some("JT9"),
        "FSQCALL" | "FST4" | "FST4W" | "FT2" | "FT4" | "JS8" | "JTMS" | "JTTY" | "MFSK4"
        | "MFSK8" | "MFSK11" | "MFSK16" | "MFSK22" | "MFSK31" | "MFSK32" | "MFSK64" | "MFSK64L"
        | "MFSK128" | "MFSK128L" | "Q65" => Some("MFSK"),
        "SCAMP_OO" | "SCAMP_OO_SLW" => Some("MTONE"),
        "RIBBIT_PIX" | "RIBBIT_SMS" => Some("OFDM"),
        "OLIVIA 4/125" | "OLIVIA 4/250" | "OLIVIA 8/250" | "OLIVIA 8/500" | "OLIVIA 16/500"
        | "OLIVIA 16/1000" | "OLIVIA 32/1000" => Some("OLIVIA"),
        "OPERA-BEACON" | "OPERA-QSO" => Some("OPERA"),
        "PAC2" | "PAC3" | "PAC4" => Some("PAC"),
        "PAX2" => Some("PAX"),
        "8PSK125" | "8PSK125F" | "8PSK125FL" | "8PSK250" | "8PSK250F" | "8PSK250FL" | "8PSK500"
        | "8PSK500F" | "8PSK1000" | "8PSK1000F" | "8PSK1200F" | "FSK31" | "PSK10" | "PSK31"
        | "PSK63" | "PSK63F" | "PSK63RC4" | "PSK63RC5" | "PSK63RC10" | "PSK63RC20"
        | "PSK63RC32" | "PSK125" | "PSK125C12" | "PSK125R" | "PSK125RC10" | "PSK125RC12"
        | "PSK125RC16" | "PSK125RC4" | "PSK125RC5" | "PSK250" | "PSK250C6" | "PSK250R"
        | "PSK250RC2" | "PSK250RC3" | "PSK250RC5" | "PSK250RC6" | "PSK250RC7" | "PSK500"
        | "PSK500C2" | "PSK500C4" | "PSK500R" | "PSK500RC2" | "PSK500RC3" | "PSK500RC4"
        | "PSK800C2" | "PSK800RC2" | "PSK1000" | "PSK1000C2" | "PSK1000R" | "PSK1000RC2"
        | "PSKAM10" | "PSKAM31" | "PSKAM50" | "PSKFEC31" | "QPSK31" | "QPSK63" | "QPSK125"
        | "QPSK250" | "QPSK500" | "SIM31" => Some("PSK"),
        "QRA64A" | "QRA64B" | "QRA64C" | "QRA64D" | "QRA64E" => Some("QRA64"),
        "ROS-EME" | "ROS-HF" | "ROS-MF" => Some("ROS"),
        "ASCI" => Some("RTTY"),
        "LSB" | "USB" => Some("SSB"),
        "THOR-M" | "THOR4" | "THOR5" | "THOR8" | "THOR11" | "THOR16" | "THOR22" | "THOR25X4"
        | "THOR50X1" | "THOR50X2" | "THOR100" => Some("THOR"),
        "THRBX" | "THRBX1" | "THRBX2" | "THRBX4" | "THROB1" | "THROB2" | "THROB4" => Some("THRB"),
        "AMTORFEC" | "GTOR" | "NAVTEX" | "SITORB" => Some("TOR"),
        _ => None,
    }
}

// Award lookups also use the parent of modes with non-token separators.
pub(crate) fn extended_submode_parent(mode: &str) -> Option<&'static str> {
    submode_parent(mode).filter(|_| mode.contains([' ', '_']))
}

fn valid_field_name(raw: &str, name: &str) -> bool {
    // Keep accepting whitespace around ordinary tags.
    if !name.starts_with("APP_") && name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_') {
        return true;
    }
    // ADIF IV.A.4–5 allow spaces and punctuation inside custom field names.
    raw.trim() == raw
        && raw.bytes().all(|c| {
            matches!(c, b' '..=b'~') && !matches!(c, b',' | b':' | b'<' | b'>' | b'{' | b'}')
        })
}

fn valid_line_breaks(value: &str, field_type: Option<&str>) -> bool {
    // Even multiline fields can omit their type indicator.
    let multiline = matches!(field_type, None | Some("M" | "m"));
    // A lone newline after CRLF conversion can leave a stale byte length
    // that consumes the '<' of the following field.
    let mut bytes = value.bytes();
    while let Some(byte) = bytes.next() {
        if byte == b'\n' || (byte == b'\r' && (!multiline || bytes.next() != Some(b'\n'))) {
            return false;
        }
    }
    true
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
    let main = required("MODE")?;
    let submode = fields.get("SUBMODE").filter(|v| !v.is_empty());
    let mode = submode.unwrap_or(&main);
    // Check the new spellings before the award key drops the parent mode.
    if mode.len() <= 32
        && mode.contains([' ', '_'])
        && let Some(parent) = extended_submode_parent(&mode.to_ascii_uppercase())
        && !parent.eq_ignore_ascii_case(&main)
    {
        return Err("ADIF submode does not match the contact mode".into());
    }
    let band = match fields.get("BAND").filter(|v| !v.is_empty()) {
        Some(band) => band.clone(),
        None => band_from_frequency(&required("FREQ")?)
            .ok_or("unknown ADIF frequency band")?
            .to_ascii_uppercase(),
    };
    // ADIF III.B.15 retains V (verified) for imports from older logs.
    let confirmed = ["QSL_RCVD", "LOTW_QSL_RCVD", "DCL_QSL_RCVD"]
        .iter()
        .any(|key| {
            fields
                .get(*key)
                .is_some_and(|v| v.eq_ignore_ascii_case("Y") || v.eq_ignore_ascii_case("V"))
        });
    let qso = Qso {
        call,
        date: required("QSO_DATE")?,
        time: required("TIME_ON")?,
        band,
        mode: submode.cloned().unwrap_or(main),
        dxcc,
        // APP_QRZLOG_QSLDATE records the first confirmation date. The status
        // field tells us whether the QRZ contact is currently confirmed.
        confirmed: confirmed
            || fields
                .get("APP_QRZLOG_STATUS")
                .is_some_and(|status| status.eq_ignore_ascii_case("C")),
        state: fields.get("STATE").cloned(),
        cq_zone: fields
            .get("CQZ")
            .filter(|s| !s.is_empty())
            .map(|s| s.parse())
            .transpose()?,
        grid: fields.get("GRIDSQUARE").cloned(),
    };
    qso.validate_timestamp()?;
    Ok(qso)
}

/// ADI header as WSJT-X writes it before a Logged ADIF record.
pub fn header(program_id: &str, program_version: &str) -> String {
    let mut out = String::from("\n<adif_ver:5>3.1.8\n");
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

pub fn is_standard_band(name: &str) -> bool {
    BANDS
        .iter()
        .any(|(band, _, _)| name.eq_ignore_ascii_case(band))
}

/// Lower-case ADIF band for a frequency in hertz.
pub fn band_from_hz(hz: u64) -> Option<&'static str> {
    BANDS
        .iter()
        .find(|(_, low, high)| (*low..=*high).contains(&hz))
        .map(|(band, _, _)| *band)
}

// ADIF 3.1.8, III.B.4.
// https://www.adif.org/318/ADIF_318.htm#Band_Enumeration
const BANDS: &[(&str, u64, u64)] = &[
    ("2190m", 135_700, 137_800),
    ("630m", 472_000, 479_000),
    ("560m", 501_000, 504_000),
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
    ("8m", 40_000_000, 45_000_000),
    ("6m", 50_000_000, 54_000_000),
    ("5m", 54_000_001, 69_900_000),
    ("4m", 70_000_000, 71_000_000),
    ("2m", 144_000_000, 148_000_000),
    ("1.25m", 222_000_000, 225_000_000),
    ("70cm", 420_000_000, 450_000_000),
    ("33cm", 902_000_000, 928_000_000),
    ("23cm", 1_240_000_000, 1_300_000_000),
    ("13cm", 2_300_000_000, 2_450_000_000),
    ("9cm", 3_300_000_000, 3_500_000_000),
    ("6cm", 5_650_000_000, 5_925_000_000),
    ("3cm", 10_000_000_000, 10_500_000_000),
    ("1.25cm", 24_000_000_000, 24_250_000_000),
    ("6mm", 47_000_000_000, 47_200_000_000),
    ("4mm", 75_500_000_000, 81_000_000_000),
    ("2.5mm", 119_980_000_000, 123_000_000_000),
    ("2mm", 134_000_000_000, 149_000_000_000),
    ("1mm", 241_000_000_000, 250_000_000_000),
    ("submm", 300_000_000_000, 7_500_000_000_000),
];

pub(crate) fn band_from_frequency(value: &str) -> Option<&'static str> {
    let mhz = value.parse::<f64>().ok()?;
    BANDS.iter().find_map(|&(band, low, high)| {
        let range = low as f64 / 1_000_000.0..=high as f64 / 1_000_000.0;
        range.contains(&mhz).then_some(band)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::awards::AwardStore;

    #[test]
    fn frequency_only_import_uses_adif_band_edges() {
        let countries = CountryFile::bundled();
        let import = |mhz: &str| {
            let input = format!(
                "<CALL:4>W1AW<QSO_DATE:8>20261209<TIME_ON:4>1234<FREQ:8>{mhz}<MODE:3>FT8<EOR>"
            );
            parse(&input, &countries)
        };
        for mhz in ["5.059999", "5.450001"] {
            assert!(
                import(mhz).is_err(),
                "use the shared ADIF limits: {mhz} MHz is outside 60m"
            );
        }
        for mhz in ["5.060000", "5.450000"] {
            assert_eq!(import(mhz).unwrap()[0].band, "60M");
        }
    }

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

    const W1AW_FT8: &str = "<CALL:4>W1AW<QSO_DATE:8>20261209<TIME_ON:4>1234<BAND:3>20m<MODE:3>FT8";

    #[test]
    fn qrz_confirmation_upgrades_one_imported_contact() {
        let countries = CountryFile::bundled();
        let mut store = AwardStore::default();
        for (status, confirmed) in [("N", false), ("C", true)] {
            let input = format!("{W1AW_FT8}<QSL_RCVD:1>N<APP_QRZLOG_STATUS:1>{status}<EOR>");
            store.merge(parse(&input, &countries).unwrap()).unwrap();
            let award = store.status(291, "20M", "FT8");
            assert!(award.band_mode_worked);
            assert_eq!(award.band_mode_confirmed, confirmed);
            assert_eq!(store.qsos().count(), 1);
        }
    }

    #[test]
    fn qrz_status_and_standard_qsl_can_each_confirm_a_contact() {
        let countries = CountryFile::bundled();
        let metadata = "<APP_QRZLOG_LOGID:2>42<APP_QRZLOG_QSLDATE:8>20261210";
        for (fields, confirmed) in [
            ("", false),
            ("<APP_QRZLOG_STATUS:1>A", false),
            ("<APP_QRZLOG_STATUS:1>N", false),
            ("<APP_QRZLOG_STATUS:1>2", false),
            ("<APP_QRZLOG_STATUS:1>S", false),
            ("<APP_QRZLOG_STATUS:1>R", false),
            ("<APP_QRZLOG_STATUS:0>", false),
            ("<APP_QRZLOG_STATUS:1>Y", false),
            ("<APP_QRZLOG_STATUS:2>CC", false),
            ("<app_qrzlog_status:1>c", true),
            ("<APP_QRZLOG_STATUS:1>N<QSL_RCVD:1>Y", true),
            ("<APP_QRZLOG_STATUS:1>N<LOTW_QSL_RCVD:1>Y", true),
            ("<APP_QRZLOG_STATUS:1>N<DCL_QSL_RCVD:1>Y", true),
        ] {
            let input = format!("{W1AW_FT8}{metadata}{fields}<EOR>");
            let rows = parse_records(&input, &countries).unwrap();
            assert_eq!(rows[0].qrz_log_id, Some(42));
            assert_eq!(rows[0].qso.confirmed, confirmed, "{fields}");
        }
    }

    #[test]
    fn separated_submodes_must_match_the_declared_mode() {
        let countries = CountryFile::bundled();
        let prefix = "<CALL:4>W1AW<QSO_DATE:8>20261209<TIME_ON:4>1234<BAND:3>20m";
        let valid = format!("{prefix}<MODE:6>olivia<SUBMODE:12>Olivia 8/500<EOR>");
        assert_eq!(parse(&valid, &countries).unwrap()[0].mode, "Olivia 8/500");
        for invalid in [
            "<MODE:3>FT8<SUBMODE:12>OLIVIA 8/500",
            "<MODE:12>OLIVIA 8/500",
            "<MODE:3>FSK<SUBMODE:8>SCAMP_OO",
            "<MODE:4>MFSK<SUBMODE:10>RIBBIT_PIX",
            "<MODE:3>FSK<SUBMODE:10>RIBBIT_SMS",
            "<MODE:3>JT9<SUBMODE:7>VARA HF",
        ] {
            let input = format!("{valid}{prefix}{invalid}<QSL_RCVD:1>Y<EOR>");
            assert!(parse_records(&input, &countries).is_err(), "{invalid}");
        }
    }

    #[test]
    fn multiline_values_cannot_consume_the_next_contact_field() {
        let countries = CountryFile::bundled();
        let contact = "<CALL:4>W1AW<QSO_DATE:8>20261209<TIME_ON:4>1234<BAND:3>20m<MODE:3>FT8";
        for tag in [
            "APP_LOG_RX-NOTE:4:M",
            "APP_LOG_RX-NOTE:4",
            "APP_LOG_RXNOTE:4",
            "My Notes:4:m",
            "RXNOTE:4:M",
            "RXNOTE:4",
            "NOTES:4",
        ] {
            let input = format!(
                "Log <USERDEF1:6:M>RXNOTE<EOH>{contact}<{tag}>A\r\nB<DXCC:3>381<QSL_RCVD:1>Y<EOR>"
            );
            let entries = parse(&input, &countries).unwrap();
            assert_eq!(entries.len(), 1);
            assert_eq!(entries[0].dxcc, Some(381));
            assert!(entries[0].confirmed);
            // Converting the file to Unix newlines leaves the length at four.
            for shortened in ["\n", "\r"] {
                let result = parse(&input.replace("\r\n", shortened), &countries);
                assert!(result.is_err(), "{tag}: {result:?}");
            }
        }
    }

    #[test]
    fn a_single_line_custom_value_cannot_hide_an_award_field() {
        let countries = CountryFile::bundled();
        let contact = "<CALL:4>W1AW<QSO_DATE:8>20261209<TIME_ON:4>1234<BAND:3>20m<MODE:3>FT8";
        let tail = "<APP_QRZLOG_LOGID:3>123<EOR>";
        for kind in ["S", "s", "I", "N", "B"] {
            let damaged = format!("{contact}<APP_LOG_RX-NOTE:16:{kind}>ABC\r\n<DXCC:3>381{tail}");
            let result = parse_records(&damaged, &countries);
            assert!(result.is_err(), "{kind}: {result:?}");
        }
        // The same bytes can legally contain a literal tag in a multiline value.
        for kind in [":M", ":m", ""] {
            let valid =
                format!("{contact}<APP_LOG_RX-NOTE:16{kind}>ABC\r\n<DXCC:3>381<DXCC:3>339{tail}");
            let rows = parse_records(&valid, &countries).unwrap();
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0].qso.dxcc, Some(339));
            assert_eq!(rows[0].qrz_log_id, Some(123));
        }
    }

    #[test]
    fn custom_fields_with_punctuation_do_not_break_record_boundaries() {
        let countries = CountryFile::bundled();
        let contact = "<QSO_DATE:8>20261209<TIME_ON:4>1234<BAND:3>20m<MODE:3>FT8";
        let input = format!(
            "Log <USERDEF1:9:S>My RX 2.0<EOH>\
             <CALL:4>W1AW<APP_MONOLOG_RX-NOTE:5:S><EOR>{contact}<EOR>\
             <CALL:6>9V1ABC<My RX 2.0:5:S><EOH>{contact}<APP_QRZLOG_LOGID:3>123<EOR>"
        );
        let rows = parse_records(&input, &countries).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].qso.call, "W1AW");
        assert_eq!(rows[0].qrz_log_id, None);
        assert_eq!(rows[1].qso.call, "9V1ABC");
        assert_eq!(rows[1].qrz_log_id, Some(123));

        for invalid in ["RX,NOTE", "RX{NOTE}", "RX<NOTE", "RX\nNOTE", "RX\0NOTE"] {
            assert!(parse(&input.replace("RX-NOTE", invalid), &countries).is_err());
        }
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
    fn imported_utc_must_exist_and_keep_its_reported_precision() {
        let countries = CountryFile::bundled();
        let record = |date: &str, clock: &str| {
            format!(
                "<CALL:4>W1AW<QSO_DATE:{}>{date}<TIME_ON:{}>{clock}<BAND:3>20M<MODE:3>FT8<EOR>",
                date.len(),
                clock.len()
            )
        };
        let valid = record("20000229", "235959") + &record("19300101", "0000");
        let contacts = parse(&valid, &countries).unwrap();
        assert_eq!(contacts.len(), 2);
        assert_eq!(contacts[0].date, "20000229");
        assert_eq!(contacts[0].time, "235959");
        assert_eq!(contacts[1].time, "0000");
        for date in [
            "19291231",
            "20230001",
            "20230229",
            "21000229",
            "20260431",
            "20261301",
            "20261200",
            "2026121",
            "202612010",
            "2026-101",
        ] {
            assert!(
                parse_records(&(valid.clone() + &record(date, "1234")), &countries).is_err(),
                "{date}"
            );
        }
        for clock in [
            "0", "120", "12000", "2400", "1260", "235960", "1200000", "12:3",
        ] {
            assert!(
                parse(&record("20261201", clock), &countries).is_err(),
                "{clock}"
            );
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
    fn a_missing_record_boundary_cannot_transfer_a_confirmation() {
        let countries = CountryFile::bundled();
        let second = "<call:6>9V1ABC<QSO_DATE:8>20261209<TIME_ON:4>1235<BAND:3>20m<MODE:3>FT8<EOR>";
        for confirmation in [
            "<QSL_RCVD:1>Y",
            "<LOTW_QSL_RCVD:1>V",
            "<DCL_QSL_RCVD:1>Y",
            "<app_qrzlog_status:1>c",
        ] {
            let first = format!("{W1AW_FT8}{confirmation}");
            let valid = format!("{first}<eOr>{second}");
            let mut store = AwardStore::default();
            store.merge(parse(&valid, &countries).unwrap()).unwrap();
            assert!(store.status(291, "20M", "FT8").band_mode_confirmed);
            let second_status = store.status(381, "20M", "FT8");
            assert!(second_status.band_mode_worked && !second_status.band_mode_confirmed);
            for boundary in ["", "\n", "<COMMENT:5><EOR>", "<eOh>"] {
                for header in ["", "Log <EOH>"] {
                    let damaged = format!("{header}{first}{boundary}{second}");
                    assert!(parse_records(&damaged, &countries).is_err(), "{damaged}");
                }
            }
        }
    }

    #[test]
    fn each_field_belongs_to_one_header_or_record() {
        let countries = CountryFile::bundled();
        let body = W1AW_FT8;
        let repeated_header = format!("Log <PROGRAMID:1>A<programid:1>B<EOH>{body}<EOR>");
        assert!(parse(&repeated_header, &countries).is_err());
        for field in ["STATE", "APP_QRZLOG_LOGID", "APP_QRZLOG_STATUS", "X_CUSTOM"] {
            let first = format!("<{field}:1>1");
            let second = format!("<{}:1>2", field.to_lowercase());
            let valid = format!("{body}{first}<EOR>{body}{second}<EOR>");
            assert_eq!(parse(&valid, &countries).unwrap().len(), 2);
            let field_twice = format!("{body}{first}{second}<EOR>");
            assert!(parse(&field_twice, &countries).is_err(), "{field_twice}");
        }
        assert!(parse(&format!("{body}<EOR>{body}<EOH>"), &countries).is_err());
    }

    #[test]
    fn a_header_cannot_erase_contact_details_before_the_callsign() {
        let countries = CountryFile::bundled();
        let qso = format!("{W1AW_FT8}<EOR>");
        let lead = "<dxcc:3>381<Qsl_Rcvd:1>Y";
        let valid = format!("Log <X_CUSTOM:1>A<PROGRAMID:5><EOH><EOH>{lead}{qso}");
        let contacts = parse(&valid, &countries).unwrap();
        assert_eq!(contacts[0].dxcc, Some(381));
        assert!(contacts[0].confirmed);

        for field in [
            lead,
            "<DXCC:1>0",
            "<QSL_RCVD:1>Y",
            "<LoTw_Qsl_Rcvd:1>Y",
            "<DCL_QSL_RCVD:1>V",
            "<app_qrzlog_status:1>C",
            "<App_Qrzlog_QslDate:8>20261211",
            "<state:2>CT",
            "<SUBMODE:3>FT4",
            "Log <EOH>",
        ] {
            let broken = format!("{field}<eOh>{qso}");
            assert!(parse_records(&broken, &countries).is_err(), "{broken}");
        }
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
    fn verified_cards_upgrade_worked_contacts_on_import() {
        let countries = CountryFile::bundled();
        let contact = "<CALL:4>W1AW<QSO_DATE:8>20261209<TIME_ON:4>1234<BAND:3>20m<MODE:3>FT8";
        for confirmation in [
            "<QSL_RCVD:1:E>V",
            "<QSL_RCVD:1>N<lotw_qsl_rcvd:1>v",
            "<DCL_QSL_RCVD:1>V",
        ] {
            let mut store = AwardStore::default();
            let pending = format!("{contact}<QSL_RCVD:1>R<LOTW_QSL_RCVD:1>I<EOR>");
            store.merge(parse(&pending, &countries).unwrap()).unwrap();
            let status = store.status(291, "20M", "FT8");
            assert!(status.band_mode_worked && !status.entity_confirmed);

            let verified = format!("{contact}{confirmation}<EOR>");
            store.merge(parse(&verified, &countries).unwrap()).unwrap();
            assert!(
                store.status(291, "20M", "FT8").band_mode_confirmed,
                "{confirmation}"
            );
            assert!(!store.status(291, "20M", "FT4").band_mode_confirmed);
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
