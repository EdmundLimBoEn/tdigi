use std::{fs::File, io::Read, path::Path};
use tdigi_core::{
    Decode, Result, adif,
    awards::{AwardIndex, AwardStore},
    bands,
    decoder::Mode,
    dxcc::CountryFile,
    reporter::{parse_message, valid_call},
};

pub(super) fn load(path: &Path, countries: &CountryFile) -> Result<AwardIndex> {
    const LIMIT: u64 = 64 * 1024 * 1024;
    const INVALID_FILE: &str = "Expected a regular file up to 64 MiB.";
    if !path.metadata()?.is_file() {
        return Err(INVALID_FILE.into());
    }
    let file = File::open(path)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() || metadata.len() > LIMIT {
        return Err(INVALID_FILE.into());
    }
    // Let the parser reject the extra byte if the file grew after the size check.
    let mut input = String::new();
    file.take(LIMIT + 1).read_to_string(&mut input)?;
    let contacts = adif::parse(&input, countries)?;
    drop(input);
    if contacts.is_empty() {
        return Err("No contacts found. Check the ADIF file.".into());
    }
    let mut store = AwardStore::default();
    store.merge(contacts)?;
    Ok(store.index())
}

fn band(dial_hz: i64, df_hz: u32) -> Option<&'static str> {
    let hz = dial_hz.checked_add(i64::from(df_hz))?;
    let band = adif::band_from_hz(hz.try_into().ok()?)?;
    // Desktop HF presets are narrower than the ADIF limits on 80, 60 and 40 m.
    (matches!(band, "6m" | "2m")
        || bands::PRESETS
            .iter()
            .any(|b| (b.low_hz..=b.high_hz).contains(&hz)))
    .then_some(band)
}

pub(super) fn label(
    index: &AwardIndex,
    countries: &CountryFile,
    decode: &Decode,
) -> Option<&'static str> {
    // JS8 free text can resemble an FT8 exchange without identifying its sender.
    let parsed;
    let (sender, mode) = match decode.mode {
        Mode::Ft8 | Mode::Ft4 => {
            parsed = parse_message(&decode.message)?;
            (
                parsed.sender.as_str(),
                if decode.mode == Mode::Ft8 {
                    "FT8"
                } else {
                    "FT4"
                },
            )
        }
        mode if mode.js8_speed().is_some() => {
            let meta = decode.js8.as_ref()?;
            let sender = meta.sender.as_deref()?;
            if !meta.complete || decode.low_confidence || !valid_call(sender) {
                return None;
            }
            (sender, "JS8")
        }
        _ => return None,
    };
    let code = countries.lookup(sender)?.dxcc_code?;
    let band = band(decode.dial_hz, decode.df_hz)?;
    let status = index.status(code, band, mode);
    // As in ui/highlights.js, entity confirmation takes priority over a new pair.
    Some(if !status.entity_worked {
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
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_band_edges_include_df_and_vhf() {
        for (low, high, name) in [
            (3_500_000, 3_900_000, "80m"),
            (5_351_500, 5_366_500, "60m"),
            (7_000_000, 7_200_000, "40m"),
            (50_000_000, 54_000_000, "6m"),
            (144_000_000, 148_000_000, "2m"),
        ] {
            assert_eq!(band(low - 1200, 1199), None);
            assert_eq!(band(low - 1200, 1200), Some(name));
            assert_eq!(band(high - 1200, 1200), Some(name));
            assert_eq!(band(high - 1200, 1201), None);
        }
        assert_eq!(band(i64::MAX, 1), None);
    }

    #[test]
    fn ft8_text_alone_cannot_identify_a_js8_sender() {
        let countries = CountryFile::bundled();
        let mut store = AwardStore::default();
        let log = "<CALL:4>W1AW<QSO_DATE:8>20261209<TIME_ON:4>1200<BAND:2>6m\
                   <MODE:4>MFSK<SUBMODE:3>JS8<QSL_RCVD:1>Y<EOR>";
        store.merge(adif::parse(log, &countries).unwrap()).unwrap();
        let index = store.index();
        let mut decode = tdigi_core::decoder::parse_jt9(
            "120000 -12 -0.2 1200 ~  CQ K1ABC FN42\n<DecodeFinished> 0 1 0",
            time::macros::datetime!(2026-12-04 12:00 UTC),
            "test",
            50_100_000,
        )
        .unwrap()
        .remove(0);
        assert_eq!(label(&index, &countries, &decode), Some("new_mode"));
        for mode in [Mode::Js8, Mode::Js8Fast, Mode::Js8Turbo, Mode::Js8Slow] {
            decode.mode = mode;
            assert_eq!(label(&index, &countries, &decode), None);
        }
    }
}
