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
        let kiwi = MultiKiwiSource::from_config(&config.source, &config.slices)?;
        for (index, plan) in kiwi.plans().iter().enumerate() {
            // Extra Kiwi receivers are planned at 12 kHz until they negotiate a rate.
            let rate = if index == 0 { rate } else { 12_000 };
            receiver(
                &mut out,
                rate,
                plan.receiver.dial_hz,
                &plan.slices,
                config.depth,
            )?;
        }
    } else {
        receiver(&mut out, rate, center, &config.slices, config.depth)?;
    }
    out.flush()?;
    Ok(())
}

fn receiver(
    out: &mut impl Write,
    rate: u32,
    center: i64,
    slices: &[Slice],
    depth: Depth,
) -> io::Result<()> {
    writeln!(out, "rate={rate} Hz center={center} Hz")?;
    for slice in slices {
        write!(out, "  {:?} {}", slice.name, slice.mode)?;
        if let Some(profile) = slice.mode.profile() {
            write!(out, " ({profile})")?;
        }
        let dial = center + slice.offset_hz;
        write!(out, " offset={:+} Hz dial={dial} Hz", slice.offset_hz)?;
        if slice.mode.is_jt9() {
            let label = match depth {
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
