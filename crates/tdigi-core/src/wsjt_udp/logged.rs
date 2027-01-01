//! One logged contact, rendered as WSJT-X QSO Logged (type 5) and as the
//! single-record ADIF text carried by Logged ADIF (type 12).

use super::encode::{Message, QsoLogged};
use crate::{adif, decoder::Mode};
use time::{OffsetDateTime, UtcOffset, macros::format_description};

const MAX_TEXT: usize = 256;

#[derive(Clone, Debug, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LoggedQso {
    pub dx_call: String,
    #[serde(default)]
    pub dx_grid: String,
    pub mode: Mode,
    pub tx_frequency_hz: u64,
    #[serde(default)]
    pub report_sent: String,
    #[serde(default)]
    pub report_received: String,
    #[serde(default)]
    pub tx_power: String,
    #[serde(default)]
    pub comments: String,
    #[serde(default)]
    pub name: String,
    #[serde(with = "rfc3339")]
    pub time_on: OffsetDateTime,
    #[serde(with = "rfc3339")]
    pub time_off: OffsetDateTime,
    #[serde(default)]
    pub operator_call: String,
    #[serde(default)]
    pub my_call: String,
    #[serde(default)]
    pub my_grid: String,
    #[serde(default)]
    pub exchange_sent: String,
    #[serde(default)]
    pub exchange_received: String,
    #[serde(default)]
    pub propagation_mode: String,
    #[serde(default)]
    pub qsl_sent: String,
    #[serde(default)]
    pub qsl_received: String,
}

mod rfc3339 {
    use serde::{Deserialize, Deserializer, Serializer, de::Error};
    use time::{OffsetDateTime, format_description::well_known::Rfc3339};

    pub fn serialize<S: Serializer>(value: &OffsetDateTime, out: S) -> Result<S::Ok, S::Error> {
        out.serialize_str(&value.format(&Rfc3339).map_err(serde::ser::Error::custom)?)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(input: D) -> Result<OffsetDateTime, D::Error> {
        let text = String::deserialize(input)?;
        OffsetDateTime::parse(&text, &Rfc3339).map_err(D::Error::custom)
    }
}

/// (WSJT-X/ADIF MODE, ADIF SUBMODE) for a TDIGI mode.
pub fn adif_mode(mode: Mode) -> (&'static str, Option<&'static str>) {
    match mode {
        Mode::Ft8 => ("FT8", None),
        Mode::Ft4 => ("MFSK", Some("FT4")),
        Mode::Cw => ("CW", None),
        Mode::Rtty => ("RTTY", None),
        Mode::Psk31 => ("PSK", Some("PSK31")),
        Mode::Olivia => ("OLIVIA", Some("OLIVIA 8/500")),
        Mode::Olivia16 => ("OLIVIA", Some("OLIVIA 16/500")),
        Mode::Js8 | Mode::Js8Fast | Mode::Js8Turbo | Mode::Js8Slow => ("MFSK", Some("JS8")),
    }
}

/// Mode name as WSJT-X writes it in Status and QSO Logged.
pub fn wsjtx_mode(mode: Mode) -> &'static str {
    match adif_mode(mode) {
        ("OLIVIA", _) => "OLIVIA",
        (_, Some(sub)) => sub,
        (main, None) => main,
    }
}

impl LoggedQso {
    fn utc_times(&self) -> Option<(OffsetDateTime, OffsetDateTime)> {
        let utc = |time: OffsetDateTime| {
            time.checked_to_offset(UtcOffset::UTC)
                .filter(|value| (1930..=9999).contains(&value.year()))
        };
        Some((utc(self.time_on)?, utc(self.time_off)?))
    }

    pub fn validate(&self) -> crate::Result<()> {
        let texts = [
            &self.dx_call,
            &self.dx_grid,
            &self.report_sent,
            &self.report_received,
            &self.tx_power,
            &self.comments,
            &self.name,
            &self.operator_call,
            &self.my_call,
            &self.my_grid,
            &self.exchange_sent,
            &self.exchange_received,
            &self.propagation_mode,
        ];
        if texts
            .iter()
            .any(|text| text.len() > MAX_TEXT || text.chars().any(char::is_control))
        {
            return Err("Logged QSO: invalid text field".into());
        }
        if !crate::reporter::valid_call(&self.dx_call) {
            return Err("Logged QSO: invalid DX call".into());
        }
        if !matches!(self.qsl_sent.as_str(), "" | "Y" | "N" | "R" | "Q" | "I")
            || !matches!(self.qsl_received.as_str(), "" | "Y" | "N" | "R" | "I")
        {
            return Err("Logged QSO: invalid QSL status".into());
        }
        for grid in [&self.dx_grid, &self.my_grid] {
            if !grid.is_empty()
                && (grid.trim().is_empty()
                    || grid.trim().len() > 8
                    || crate::awards::grid_prefix(grid.trim()) != grid.trim())
            {
                return Err("Logged QSO: invalid grid".into());
            }
        }
        if self.tx_frequency_hz == 0 {
            return Err("Logged QSO: invalid frequency".into());
        }
        let (on, off) = self
            .utc_times()
            .ok_or("Use UTC dates from 1930 through 9999 for logged contacts.")?;
        if off < on {
            return Err("Logged QSO: time off is before time on".into());
        }
        Ok(())
    }

    pub fn message(&self) -> Message {
        Message::QsoLogged(QsoLogged {
            time_off: self.time_off,
            dx_call: self.dx_call.trim().into(),
            dx_grid: self.dx_grid.trim().into(),
            tx_frequency_hz: self.tx_frequency_hz,
            mode: wsjtx_mode(self.mode).into(),
            report_sent: self.report_sent.clone(),
            report_received: self.report_received.clone(),
            tx_power: self.tx_power.clone(),
            comments: self.comments.clone(),
            name: self.name.clone(),
            time_on: self.time_on,
            operator_call: self.operator_call.trim().into(),
            my_call: self.my_call.trim().into(),
            my_grid: self.my_grid.trim().into(),
            exchange_sent: self.exchange_sent.clone(),
            exchange_received: self.exchange_received.clone(),
            propagation_mode: self.propagation_mode.clone(),
        })
    }

    /// ADIF header plus one record, in WSJT-X's Logged ADIF field order.
    /// Call `validate` before dispatch. An unrepresentable date returns an
    /// empty payload, which the datagram encoder rejects.
    pub fn adif(&self, program_version: &str) -> String {
        let mut out = adif::header("TDIGI", program_version);
        let record = self.record(&self.operator_call);
        if record.is_empty() {
            return record;
        }
        out.push_str(&record);
        out
    }

    pub fn qrz_record(&self) -> crate::Result<String> {
        self.validate()?;
        if self.my_call.trim().is_empty() || adif::band_from_hz(self.tx_frequency_hz).is_none() {
            return Err("Set a station callsign and a valid band for QRZ.".into());
        }
        Ok(self.record(if self.operator_call.trim().is_empty() {
            &self.my_call
        } else {
            &self.operator_call
        }))
    }

    fn record(&self, operator: &str) -> String {
        let date = format_description!("[year][month][day]");
        let clock = format_description!("[hour][minute][second]");
        let Some((on, off)) = self.utc_times() else {
            return String::new();
        };
        let stamp = |value: OffsetDateTime, format| value.format(format).unwrap_or_default();
        let (mode, submode) = adif_mode(self.mode);
        let freq = format!(
            "{}.{:06}",
            self.tx_frequency_hz / 1_000_000,
            self.tx_frequency_hz % 1_000_000
        );
        let band = adif::band_from_hz(self.tx_frequency_hz).unwrap_or("");
        let mut out = String::new();
        for (name, value) in [
            ("call", self.dx_call.trim()),
            ("gridsquare", self.dx_grid.trim()),
            ("mode", mode),
            ("submode", submode.unwrap_or("")),
            ("rst_sent", &self.report_sent),
            ("rst_rcvd", &self.report_received),
            ("qso_date", &stamp(on, date)),
            ("time_on", &stamp(on, clock)),
            ("qso_date_off", &stamp(off, date)),
            ("time_off", &stamp(off, clock)),
            ("band", band),
            ("freq", &freq),
            ("station_callsign", self.my_call.trim()),
            ("my_gridsquare", self.my_grid.trim()),
            ("tx_pwr", &self.tx_power),
            ("comment", &self.comments),
            ("name", &self.name),
            ("operator", operator.trim()),
            ("stx_string", &self.exchange_sent),
            ("srx_string", &self.exchange_received),
            ("prop_mode", &self.propagation_mode),
            ("qsl_sent", &self.qsl_sent),
            ("qsl_rcvd", &self.qsl_received),
        ] {
            adif::write_field(&mut out, name, value);
        }
        out.push_str("<eor>");
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{dxcc::CountryFile, wsjt_udp::encode::encode};
    use time::macros::datetime;

    fn qso(mode: Mode) -> LoggedQso {
        LoggedQso {
            dx_call: "JA1ABC".into(),
            dx_grid: "PM95".into(),
            mode,
            tx_frequency_hz: 14_075_512,
            report_sent: "-08".into(),
            report_received: "-12".into(),
            tx_power: "100".into(),
            comments: "Zoë".into(),
            name: "".into(),
            time_on: datetime!(2026-12-13 12:00:00 +08:00),
            time_off: datetime!(2026-12-13 04:01:30 UTC),
            operator_call: "".into(),
            my_call: "K0EDL".into(),
            my_grid: "OJ11xi".into(),
            exchange_sent: "".into(),
            exchange_received: "".into(),
            propagation_mode: "".into(),
            qsl_sent: String::new(),
            qsl_received: String::new(),
        }
    }

    #[test]
    fn utc_bounds_are_checked_before_dispatching_a_logged_contact() {
        let mut data = serde_json::to_value(qso(Mode::Ft8)).unwrap();
        data["timeOff"] = "9999-12-31T23:59:59-08:00".into();
        let contact: LoggedQso = serde_json::from_value(data).unwrap();
        assert!(contact.validate().is_err());
        assert!(encode("TDIGI", &contact.message()).is_err());
    }

    #[test]
    fn utc_bounds_cannot_produce_a_partial_adif_record() {
        let mut contact = qso(Mode::Ft8);
        contact.time_off = datetime!(9999-12-31 23:59:59 -08:00);
        let adif = contact.adif("0.1.0");
        assert!(encode("TDIGI", &Message::LoggedAdif(adif)).is_err());
    }

    #[test]
    fn logged_dates_use_the_utc_year_at_both_adif_boundaries() {
        let mut contact = qso(Mode::Ft8);
        contact.time_on = datetime!(1930-01-01 00:30 +01:00);
        assert!(contact.validate().is_err());
        contact.time_on = datetime!(1929-12-31 23:30 -01:00);
        contact.time_off = datetime!(9999-12-31 23:59:59 UTC);
        contact.validate().unwrap();
        let adif = contact.adif("0.1.0");
        assert!(adif.contains("<qso_date:8>19300101 <time_on:6>003000"));
        assert!(adif.contains("<qso_date_off:8>99991231 <time_off:6>235959"));
        assert!(encode("TDIGI", &contact.message()).is_ok());
    }

    #[test]
    fn qrz_records_are_exact() {
        for (mode, tags) in [
            (Mode::Ft8, "<mode:3>FT8"),
            (Mode::Ft4, "<mode:4>MFSK <submode:3>FT4"),
        ] {
            assert_eq!(
                qso(mode).qrz_record().unwrap(),
                format!(
                    "<call:6>JA1ABC <gridsquare:4>PM95 {tags} <rst_sent:3>-08 <rst_rcvd:3>-12 \
                 <qso_date:8>20261213 <time_on:6>040000 <qso_date_off:8>20261213 <time_off:6>040130 \
                 <band:3>20m <freq:9>14.075512 <station_callsign:5>K0EDL <my_gridsquare:6>OJ11xi \
                 <tx_pwr:3>100 <comment:4>Zoë <operator:5>K0EDL <eor>"
                )
            );
        }
    }

    #[test]
    fn adif_record_is_exact_and_skips_empty_fields() {
        let text = qso(Mode::Ft8).adif("0.1.0");
        assert_eq!(
            text,
            "\n<adif_ver:5>3.1.8\n<programid:5>TDIGI\n<programversion:5>0.1.0\n<EOH>\n\
             <call:6>JA1ABC <gridsquare:4>PM95 <mode:3>FT8 <rst_sent:3>-08 <rst_rcvd:3>-12 \
             <qso_date:8>20261213 <time_on:6>040000 <qso_date_off:8>20261213 <time_off:6>040130 \
             <band:3>20m <freq:9>14.075512 <station_callsign:5>K0EDL <my_gridsquare:6>OJ11xi \
             <tx_pwr:3>100 <comment:4>Zoë <eor>"
        );
    }

    #[test]
    fn logged_adif_keeps_bands_outside_the_receive_presets() {
        let countries = CountryFile::bundled();
        let mut log = crate::awards::AwardStore::default();
        let mut contact = qso(Mode::Ft8);
        for (hz, band) in [
            (135_700, "2190m"),
            (474_200, "630m"),
            (502_000, "560m"),
            (40_680_000, "8m"),
            (54_000_000, "6m"),
            (54_000_001, "5m"),
            (70_154_000, "4m"),
            (222_100_000, "1.25m"),
            (432_174_000, "70cm"),
            (1_296_174_000, "23cm"),
            (24_100_000_000, "1.25cm"),
            (122_500_000_000, "2.5mm"),
            (300_000_000_000, "submm"),
        ] {
            contact.tx_frequency_hz = hz;
            let text = contact.adif("0.1.0");
            assert!(
                text.contains(&format!("<band:{}>{band} ", band.len())),
                "{text}"
            );
            let rows = adif::parse(&text, &countries).unwrap();
            assert_eq!(log.merge(rows).unwrap(), 1, "{band}");
            assert!(
                log.index().status(339, band, "FT8").band_mode_worked,
                "{band}"
            );
        }
        for hz in [
            135_699,
            504_001,
            69_900_001,
            71_000_001,
            225_000_001,
            419_999_999,
            450_000_001,
            7_500_000_000_001,
        ] {
            contact.tx_frequency_hz = hz;
            let text = contact.adif("0.1.0");
            assert!(!text.contains("<band:"), "{text}");
            assert!(text.contains("<freq:"), "{text}");
        }
    }

    #[test]
    fn adif_round_trips_through_the_importer() {
        let countries = CountryFile::bundled();
        for (mode, expected) in [(Mode::Ft8, "FT8"), (Mode::Ft4, "FT4")] {
            let rows = adif::parse_records(&qso(mode).adif("0.1.0"), &countries).unwrap();
            assert_eq!(rows.len(), 1);
            let row = &rows[0].qso;
            assert_eq!(row.call, "JA1ABC");
            assert_eq!(row.date, "20261213");
            assert_eq!(row.time, "040000");
            assert_eq!(row.band, "20m");
            assert_eq!(row.mode, expected);
            assert_eq!(row.grid.as_deref(), Some("PM95"));
            assert_eq!(row.dxcc, Some(339));
        }
    }

    #[test]
    fn olivia_profiles_survive_logged_adif_without_changing_the_type5_mode() {
        let countries = CountryFile::bundled();
        let mut store = crate::awards::AwardStore::default();
        for (mode, tag) in [
            (Mode::Olivia, "<mode:6>OLIVIA <submode:12>OLIVIA 8/500 "),
            (Mode::Olivia16, "<mode:6>OLIVIA <submode:13>OLIVIA 16/500 "),
        ] {
            let contact = qso(mode);
            let logged = encode("TDIGI", &contact.message()).unwrap();
            let mut expected = 14_075_512u64.to_be_bytes().to_vec();
            expected.extend(b"\0\0\0\x06OLIVIA");
            assert!(logged.windows(expected.len()).any(|w| w == expected));

            let text = contact.adif("0.1.0");
            assert!(text.contains(tag), "{text}");
            let packet = encode("TDIGI", &Message::LoggedAdif(text)).unwrap();
            // Magic, schema, message type, five-byte client ID and text length.
            let payload = std::str::from_utf8(&packet[25..]).unwrap();
            store
                .merge(adif::parse(payload, &countries).unwrap())
                .unwrap();
        }
        assert_eq!(store.qsos().count(), 2);
        for mode in ["OLIVIA 8/500", "OLIVIA 16/500", "Olivia"] {
            assert!(store.index().status(339, "20m", mode).band_mode_worked);
        }
    }

    #[test]
    fn type5_uses_wsjtx_mode_names() {
        let bytes = encode("TDIGI", &qso(Mode::Ft4).message()).unwrap();
        let mode_at = bytes
            .windows(7)
            .position(|w| w == [0, 0, 0, 3, b'F', b'T', b'4'])
            .expect("FT4 mode field");
        // Mode follows the 8-byte TX frequency, which follows DX call and grid.
        assert_eq!(&bytes[mode_at - 8..mode_at], &14_075_512u64.to_be_bytes());
    }

    #[test]
    fn logged_packets_trim_pasted_calls_and_grids_but_keep_free_text() {
        let contact = LoggedQso {
            dx_call: " JA1ABC ".into(),
            dx_grid: "  fN31 ".into(),
            my_call: "K0EDL ".into(),
            operator_call: " K0EDL/P".into(),
            comments: " CQ ".into(),
            my_grid: " PM95xI\u{2003}".into(),
            ..qso(Mode::Ft8)
        };
        contact.validate().unwrap();

        let bytes = encode("TDIGI", &contact.message()).unwrap();
        let dx = b"\0\0\0\x06JA1ABC\0\0\0\x04fN31";
        let station = b"\0\0\0\x07K0EDL/P\0\0\0\x05K0EDL\0\0\0\x06PM95xI";
        assert!(bytes.windows(dx.len()).any(|w| w == dx));
        assert!(bytes.windows(station.len()).any(|w| w == station));

        let bytes = encode("TDIGI", &Message::LoggedAdif(contact.adif("0.1.0"))).unwrap();
        let mut input = crate::wsjt_udp::Cursor { rest: &bytes };
        input.take(8).unwrap(); // magic and schema
        assert_eq!(input.u32().unwrap(), 12);
        assert_eq!(input.required_string("id").unwrap(), "TDIGI");
        assert_eq!(input.u32().unwrap() as usize, input.rest.len());
        let record = std::str::from_utf8(input.rest).unwrap();
        assert!(record.contains("<call:6>JA1ABC <gridsquare:4>fN31 <mode:"));
        assert!(record.contains("<station_callsign:5>K0EDL <my_gridsquare:6>PM95xI <tx_pwr:"));
        assert!(record.contains("<comment:4> CQ  <operator:7>K0EDL/P "));
        assert_eq!(contact.dx_call, " JA1ABC ");
        assert_eq!(contact.dx_grid, "  fN31 ");
        assert_eq!(contact.my_grid, " PM95xI\u{2003}");
    }

    #[test]
    fn logged_grids_allow_empty_but_reject_blank_or_invalid_values() {
        let mut contact = qso(Mode::Ft8);
        contact.dx_grid.clear();
        contact.my_grid.clear();
        contact.validate().unwrap();
        let bytes = encode("TDIGI", &contact.message()).unwrap();
        assert!(bytes.windows(10).any(|w| w == b"JA1ABC\0\0\0\0"));
        assert!(bytes.windows(9).any(|w| w == b"K0EDL\0\0\0\0"));
        assert!(!contact.adif("0.1.0").contains("gridsquare:"));

        for bad in ["   ", " ZZ99 ", "FN31\t", "\nPM95"] {
            contact.dx_grid = bad.into();
            assert!(contact.validate().is_err());
            contact.dx_grid.clear();
            contact.my_grid = bad.into();
            assert!(contact.validate().is_err());
            contact.my_grid.clear();
        }
    }

    #[test]
    fn validation_rejects_bad_contacts() {
        assert!(qso(Mode::Ft8).validate().is_ok());
        let bad = [
            LoggedQso {
                dx_call: "".into(),
                ..qso(Mode::Ft8)
            },
            LoggedQso {
                dx_call: "NOTACALL".into(),
                ..qso(Mode::Ft8)
            },
            LoggedQso {
                dx_grid: "ZZ99".into(),
                ..qso(Mode::Ft8)
            },
            LoggedQso {
                comments: "line\nbreak".into(),
                ..qso(Mode::Ft8)
            },
            LoggedQso {
                comments: "x".repeat(257),
                ..qso(Mode::Ft8)
            },
            LoggedQso {
                tx_frequency_hz: 0,
                ..qso(Mode::Ft8)
            },
            LoggedQso {
                time_off: datetime!(2026-12-13 03:59:59 UTC),
                ..qso(Mode::Ft8)
            },
        ];
        for qso in bad {
            assert!(qso.validate().is_err(), "{qso:?}");
        }
    }
}
