use std::path::Path;
use tdigi_core::{
    Decode, Result, adif,
    awards::{AwardIndex, AwardStatus, AwardStore, VuccIndex, VuccStatus},
    decoder::Mode,
    dxcc::CountryFile,
    reporter::{parse_message, valid_call},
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

fn band(dial_hz: i64, df_hz: u32) -> Option<&'static str> {
    let hz = dial_hz.checked_add(i64::from(df_hz))?;
    adif::band_from_hz(hz.try_into().ok()?)
}

// JS8 free text can resemble an FT8 exchange without identifying its sender.
pub(super) fn js8_sender(decode: &Decode) -> Option<&str> {
    let meta = decode.js8.as_ref()?;
    let sender = meta.sender.as_deref()?;
    (meta.complete && !decode.low_confidence && valid_call(sender)).then(|| sender.trim())
}

impl Awards {
    pub(super) fn append(&self, text: &mut String, countries: &CountryFile, decode: &Decode) {
        text.push_str(" award=");
        let Some(band) = band(decode.dial_hz, decode.df_hz) else {
            text.push_str("unknown");
            return;
        };
        let parsed = if decode.mode.is_jt9() {
            parse_message(&decode.message)
        } else {
            None
        };
        let sender = parsed.as_ref().map(|message| message.sender.as_str());
        let station = match decode.mode {
            Mode::Ft8 => sender.map(|call| (call, "FT8")),
            Mode::Ft4 => sender.map(|call| (call, "FT4")),
            mode if mode.js8_speed().is_some() => js8_sender(decode).map(|call| (call, "JS8")),
            _ => None,
        };
        let award = station.and_then(|(call, mode)| {
            let code = countries.lookup(call)?.dxcc_code?;
            Some(label(self.dxcc.status(code, band, mode)))
        });
        text.push_str(award.unwrap_or("unknown"));
        let grid = parsed.as_ref().and_then(|message| message.grid.as_deref());
        if let Some(status) = self.vucc.status(band, grid) {
            text.push_str(" vucc=");
            text.push_str(match status {
                VuccStatus::New => "new",
                VuccStatus::Unconfirmed => "unconfirmed",
                VuccStatus::Confirmed => "confirmed",
                VuccStatus::Unknown => "unknown",
            });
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
        let suffix = |decode: &Decode| {
            let mut text = String::new();
            awards.append(&mut text, &countries, decode);
            text
        };
        let mut decode = tdigi_core::decoder::parse_jt9(
            "120000 -12 -0.2 1200 ~  CQ K1ABC FN42\n<DecodeFinished> 0 1 0",
            time::macros::datetime!(2026-12-04 12:00 UTC),
            "test",
            50_100_000,
        )
        .unwrap()
        .remove(0);
        assert_eq!(suffix(&decode), " award=new_mode vucc=confirmed");
        for mode in [Mode::Js8, Mode::Js8Fast, Mode::Js8Turbo, Mode::Js8Slow] {
            decode.mode = mode;
            assert_eq!(suffix(&decode), " award=unknown vucc=unknown");
        }
    }
}
