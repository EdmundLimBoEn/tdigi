use std::path::Path;
use tdigi_core::{
    Decode, Result, adif,
    awards::{AwardIndex, AwardStatus, AwardStore, VuccIndex, VuccStatus},
    decoder::Mode,
    dxcc::CountryFile,
    reporter::ParsedMessage,
};

pub(super) struct Awards {
    dxcc: AwardIndex,
    vucc: VuccIndex,
}

pub(super) fn load(path: &Path, countries: &CountryFile) -> Result<Awards> {
    let contacts = adif::parse_file(path, countries)?;
    if contacts.is_empty() {
        return Err("No contacts found. Check the ADIF file.".into());
    }
    let mut store = AwardStore::default();
    store.merge(contacts)?;
    let mut vucc = VuccIndex::default();
    for qso in store.qsos() {
        vucc.record(qso);
    }
    Ok(Awards {
        dxcc: store.index(),
        vucc,
    })
}

fn band(dial_hz: i64, df_hz: i64) -> Option<&'static str> {
    let hz = dial_hz.checked_add(df_hz)?;
    adif::band_from_hz(hz.try_into().ok()?)
}

#[derive(serde::Serialize)]
pub(super) struct Status {
    award: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    vucc: Option<&'static str>,
}

impl std::fmt::Display for Status {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(out, " award={}", self.award)?;
        if let Some(vucc) = self.vucc {
            write!(out, " vucc={vucc}")?;
        }
        Ok(())
    }
}

impl Awards {
    pub(super) fn status(&self, countries: &CountryFile, decode: &Decode) -> Status {
        let Some(band) = band(decode.dial_hz, decode.rf_offset_hz()) else {
            return Status {
                award: "unknown",
                vucc: None,
            };
        };
        let parsed = ParsedMessage::from_decode(decode);
        let sender = parsed.as_ref().map(|message| message.sender.as_str());
        let station = match decode.mode {
            Mode::Ft8 => sender.map(|call| (call, "FT8")),
            Mode::Ft4 => sender.map(|call| (call, "FT4")),
            mode if mode.js8_speed().is_some() => sender.map(|call| (call, "JS8")),
            _ => None,
        };
        let award = station.and_then(|(call, mode)| {
            let code = countries.lookup(call)?.dxcc_code?;
            Some(label(self.dxcc.status(code, band, mode)))
        });
        let grid = parsed.as_ref().and_then(|message| message.grid.as_deref());
        let vucc = self.vucc.status(band, grid).map(|status| match status {
            VuccStatus::New => "new",
            VuccStatus::Unconfirmed => "unconfirmed",
            VuccStatus::Confirmed => "confirmed",
            VuccStatus::Unknown => "unknown",
        });
        Status {
            award: award.unwrap_or("unknown"),
            vucc,
        }
    }
}

fn label(status: AwardStatus) -> &'static str {
    // As in ui/highlights.js, entity confirmation takes priority over a new pair.
    if !status.entity_worked {
        "new_entity"
    } else if !status.band_worked {
        "new_band"
    } else if !status.mode_worked {
        "new_mode"
    } else if !status.entity_confirmed {
        "unconfirmed"
    } else if !status.band_mode_worked {
        "new_band_mode"
    } else if !status.band_mode_confirmed {
        "unconfirmed"
    } else {
        "confirmed"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adif_band_edges_include_df_and_vhf() {
        for (low, high, name) in [
            (3_500_000, 4_000_000, "80m"),
            (5_060_000, 5_450_000, "60m"),
            (7_000_000, 7_300_000, "40m"),
            (144_000_000, 148_000_000, "2m"),
        ] {
            assert_eq!(band(low - 1200, 1199), None);
            assert_eq!(band(low - 1200, 1200), Some(name));
            assert_eq!(band(high - 1200, 1200), Some(name));
            assert_eq!(band(high - 1200, 1201), None);
        }
        assert_eq!(band(49_999_000, 999), None);
        assert_eq!(band(49_999_000, 1000), Some("6m"));
        assert_eq!(band(53_999_000, 1000), Some("6m"));
        assert_eq!(band(54_001_000, -1000), Some("6m"));
        assert_eq!(band(i64::MIN, -1), None);
        assert_eq!(band(i64::MAX, 1), None);
    }

    #[test]
    fn ft8_text_alone_cannot_identify_a_js8_sender() {
        let countries = CountryFile::bundled();
        let log = "<CALL:4>W1AW<QSO_DATE:8>20261209<TIME_ON:4>1200<BAND:2>6m\
                   <MODE:4>MFSK<SUBMODE:3>JS8<QSL_RCVD:1>Y<GRIDSQUARE:4>FN42<EOR>";
        let file = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(file.path(), log).unwrap();
        let awards = load(file.path(), &countries).unwrap();
        let suffix = |decode: &Decode| awards.status(&countries, decode).to_string();
        let mut decode = tdigi_core::decoder::parse_jt9(
            "120000 -12 -0.2 1200 ~  CQ K1ABC FN42\n<DecodeFinished> 0 1 0",
            time::macros::datetime!(2026-12-04 12:00 UTC),
            "test",
            50_100_000,
        )
        .unwrap()
        .remove(0);
        assert_eq!(suffix(&decode), " award=new_mode vucc=confirmed");
        decode.dial_hz = 54_001_200;
        decode.lower_sideband = true;
        assert_eq!(suffix(&decode), " award=new_mode vucc=confirmed");
        for mode in [Mode::Js8, Mode::Js8Fast, Mode::Js8Turbo, Mode::Js8Slow] {
            decode.mode = mode;
            assert_eq!(suffix(&decode), " award=unknown vucc=unknown");
        }
    }
}
