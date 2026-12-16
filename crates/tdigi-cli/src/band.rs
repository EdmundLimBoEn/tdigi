use std::io::{self, Write};
use tdigi_core::{
    Result,
    bands::{self, BandPreset},
    config::{Config, Source},
    decoder::Mode,
    settings::{Settings, WorkingFrequency},
};

pub(super) fn preset(value: &str) -> std::result::Result<BandPreset, &'static str> {
    value
        .parse()
        .ok()
        .and_then(bands::preset)
        .ok_or("Unknown band preset")
}

pub(super) fn list() -> Result<()> {
    let settings = Settings::default();
    let mut output = io::stdout().lock();
    writeln!(output, "meters\tcenter_hz\tmode\tdial_hz")?;
    for band in bands::PRESETS {
        for row in settings.effective_rows(settings.station.iaru_region, band.meters) {
            writeln!(
                output,
                "{}\t{}\t{}\t{}",
                band.meters, band.center_hz, row.mode, row.dial_hz
            )?;
        }
    }
    Ok(())
}

pub(super) fn select(
    mut settings: Settings,
    band: BandPreset,
    disabled: &[super::ModeArg],
) -> Result<Config> {
    let mut source = settings.source.take().ok_or("expected a receive source")?;
    let enabled =
        |mode| settings.decode.visible(mode) && !disabled.iter().any(|flag| flag.matches(mode));
    match &mut source {
        Source::File { .. } => return Err("Band presets require a live source".into()),
        Source::Ic7760 { .. } => {
            return Err(
                "Band presets need a tunable IQ source. Tune audio receivers on the radio.".into(),
            );
        }
        Source::RtlTcp { freq_hz, .. }
        | Source::Soapy { freq_hz, .. }
        | Source::Driver { freq_hz, .. } => *freq_hz = band.center_hz,
        Source::WebSdr { extra_slices, .. } => {
            // Each extra's first slice becomes its tuning focus during set_band.
            for extra in extra_slices.iter_mut() {
                extra.slices.retain(|slice| enabled(slice.mode));
            }
            extra_slices.retain(|extra| !extra.slices.is_empty());
        }
    }
    // Filter this session's rows before Kiwi chooses a focus or a wideband
    // source checks whether the selected dials fit its sampling rate.
    let region = settings.station.iaru_region;
    settings.working_frequencies = settings.effective_rows(region, band.meters);
    // Unlike FT8 and FT4, Kiwi can include a fallback JS8 dial even when
    // the profile has no row for it. An explicit disabled row suppresses it.
    if matches!(source, Source::WebSdr { .. })
        && !enabled(Mode::Js8)
        && let Some(dial_hz) = band.js8_hz
        && !settings
            .working_frequencies
            .iter()
            .any(|r| r.mode == Mode::Js8)
    {
        settings.working_frequencies.push(WorkingFrequency {
            region,
            meters: band.meters,
            mode: Mode::Js8,
            dial_hz,
            enabled: false,
        });
    }
    for row in &mut settings.working_frequencies {
        row.enabled &= enabled(row.mode);
    }
    settings.set_band(source, band.meters)?;
    settings.runtime()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ModeArg;

    #[test]
    fn kiwi_fits_the_enabled_dial_instead_of_an_invisible_one() {
        let settings = Settings::parse(
            r#"version: 1
swl: true
source: {type: web_sdr, url: "ws://localhost:8073", rate: 12000, freq_hz: 14074000, opted_in: true}
receive_plan: {kind: explicit, slices: [{name: ft8, mode: FT8, offset_hz: 0, decoder: jt9}]}
"#,
        )
        .unwrap();
        let mut hidden = settings.clone();
        hidden.decode.hidden_modes = vec![Mode::Ft8, Mode::Js8];
        for (settings, flags) in [
            (settings, &[ModeArg::Ft8, ModeArg::Js8call][..]),
            (hidden, &[]),
        ] {
            let plan = select(settings, preset("40").unwrap(), flags).unwrap();
            assert_eq!(plan.source.rate_and_center(), (12_000, 7_049_000));
            assert_eq!(plan.slices.len(), 1);
            assert_eq!(plan.slices[0].mode, Mode::Ft4);
            assert_eq!(plan.slices[0].offset_hz, -1_500);
        }
    }

    #[test]
    fn disabled_kiwi_extras_do_not_block_the_primary_receiver() {
        let settings = Settings::parse(
            r#"version: 1
swl: true
source:
  type: web_sdr
  url: "ws://localhost:8073"
  rate: 12000
  freq_hz: 14074000
  opted_in: true
  extra_slices:
    - url: "ws://127.0.0.1:8074"
      center_hz: 14080000
      slices: [{name: ft4, mode: FT4, decoder: jt9, offset_hz: 0}]
receive_plan: {kind: explicit, slices: [{name: ft8, mode: FT8, offset_hz: 0, decoder: jt9}]}
"#,
        )
        .unwrap();
        let mut hidden = settings.clone();
        hidden.decode.hidden_modes = vec![Mode::Ft4, Mode::Js8];
        for (settings, flags) in [
            (settings, &[ModeArg::Ft4, ModeArg::Js8call][..]),
            (hidden, &[]),
        ] {
            let plan = select(settings, preset("40").unwrap(), flags).unwrap();
            assert_eq!(plan.source.rate_and_center(), (12_000, 7_075_500));
            assert_eq!(plan.slices.len(), 1);
            assert_eq!(plan.slices[0].mode, Mode::Ft8);
            assert_eq!(
                plan.source.rate_and_center().1 + plan.slices[0].offset_hz,
                7_074_000
            );
            let Source::WebSdr { extra_slices, .. } = plan.source else {
                panic!("expected KiwiSDR");
            };
            assert!(extra_slices.is_empty());
        }
    }

    #[test]
    fn disabled_modes_do_not_need_to_fit_the_receiver_bandwidth() {
        let yaml = include_str!("../../../examples/m1-rtl-tcp.yaml").replace("2048000", "240000");
        let settings = Settings::parse(&yaml).unwrap();
        let ten = preset("10").unwrap();
        assert!(select(settings.clone(), ten, &[]).is_err());
        let plan = select(settings, ten, &[ModeArg::Ft4]).unwrap();
        assert_eq!(plan.source.rate_and_center(), (240_000, 28_030_000));
        let dials = plan
            .slices
            .iter()
            .map(|slice| (slice.mode, slice.offset_hz))
            .collect::<Vec<_>>();
        assert_eq!(dials, [(Mode::Ft8, 44_000), (Mode::Cw, 24_300)]);
    }
}
