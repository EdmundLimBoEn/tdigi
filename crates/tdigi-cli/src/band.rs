use std::io::{self, Write};
use tdigi_core::{
    Result,
    bands::{self, BandPreset},
    config::{Config, Source},
    settings::Settings,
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
        // The Kiwi plan fits a narrower set of modes and chooses its own center.
        Source::WebSdr { .. } => {}
    }
    // Exclude disabled dials before checking whether the plan fits the input.
    for row in settings.effective_rows(settings.station.iaru_region, band.meters) {
        if disabled.iter().any(|mode| mode.matches(row.mode)) {
            settings.decode.hidden_modes.push(row.mode);
        }
    }
    settings.set_band(source, band.meters)?;
    settings.runtime()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ModeArg;
    use tdigi_core::decoder::Mode;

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
