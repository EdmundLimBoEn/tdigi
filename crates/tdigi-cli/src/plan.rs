use std::io::{self, Write};
use tdigi_core::{
    Result,
    config::{Config, Slice, Source},
    decoder::Depth,
    source::multi_kiwi::MultiKiwiSource,
};

pub(super) fn print(config: &Config) -> Result<()> {
    if matches!(
        &config.source,
        Source::Ic7760 {
            secondary: Some(_),
            ..
        }
    ) {
        return Err("The CLI cannot preview IC-7760 Dual Watch. Select one receiver.".into());
    }
    let mut out = io::stdout().lock();
    let (rate, center) = config.source.rate_and_center();
    if matches!(config.source, Source::RtlTcp { .. }) {
        let rtl = config.source.rtl_config()?;
        writeln!(
            out,
            "rtl_tcp tune={} Hz bias_tee={}",
            rtl.tuner_hz()?,
            rtl.bias_tee
        )?;
        if rtl.bias_tee {
            writeln!(
                out,
                "Live reception will request DC power on the antenna input. This preview sends no commands."
            )?;
        }
    }
    if matches!(&config.source, Source::WebSdr { extra_slices, .. } if !extra_slices.is_empty()) {
        let kiwi = MultiKiwiSource::from_runtime(config)?;
        for (index, plan) in kiwi.plans().iter().enumerate() {
            // Extra Kiwi receivers are planned at 12 kHz until they negotiate a rate.
            let rate = if index == 0 { rate } else { 12_000 };
            receiver(&mut out, config, rate, plan.receiver.dial_hz, &plan.slices)?;
        }
    } else {
        receiver(&mut out, config, rate, center, &config.slices)?;
    }
    out.flush()?;
    Ok(())
}

fn receiver(
    out: &mut impl Write,
    config: &Config,
    rate: u32,
    center: i64,
    slices: &[Slice],
) -> io::Result<()> {
    // With CAT the configured center is only a placeholder for validation.
    use tdigi_core::radio::registry::usb_audio;
    let tracked = match &config.source {
        Source::Driver { driver, .. } if driver == "ic7760-iq" => Some("ic7760-main"),
        Source::Driver { driver, .. } if driver == "tci" => Some("tci"),
        source if usb_audio::native_model(source).is_some() => Some("native"),
        source => usb_audio::cat_name(source),
    };
    if tracked == Some("ic7760-main") {
        writeln!(out, "rate={rate} Hz center=ic7760-main")?;
    } else if let Some(cat) = tracked {
        writeln!(out, "rate={rate} Hz center={cat} sideband={cat}")?;
    } else if matches!(config.source, Source::WebSdr { .. } | Source::Soapy { .. }) {
        writeln!(out, "planned_rate={rate} Hz center={center} Hz")?;
    } else {
        writeln!(out, "rate={rate} Hz center={center} Hz")?;
    }
    for slice in slices {
        write!(out, "  {:?} {}", slice.name, slice.mode)?;
        if let Some(profile) = slice.mode.profile() {
            write!(out, " ({profile})")?;
        }
        write!(out, " offset={:+} Hz", slice.offset_hz)?;
        if tracked.is_some() {
            write!(out, " dial=unknown")?;
        } else {
            write!(out, " dial={} Hz", center + slice.offset_hz)?;
        }
        if slice.decoder == "vail" {
            write!(out, " decoder=vail")?;
        }
        if slice.mode.is_jt9() {
            let label = match config.depth {
                Depth::Fast => "fast",
                Depth::Normal => "normal",
                Depth::Deep => "deep",
            };
            write!(out, " depth={label}")?;
        }
        writeln!(out)?;
    }
    Ok(())
}
