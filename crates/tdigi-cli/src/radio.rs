use tdigi_core::Result;
#[cfg(feature = "soapy")]
use tdigi_core::source::soapy::{self, NumericRange};

#[derive(clap::Subcommand)]
pub(super) enum Command {
    /// List local receivers without probing them
    Scan,
    /// Inspect one receiver without starting a stream
    Probe {
        /// Driver name from tdigi radio scan
        #[arg(long, value_parser = clap::builder::NonEmptyStringValueParser::new())]
        driver: String,
        /// Required when several receivers use this driver
        #[arg(long, value_parser = clap::builder::NonEmptyStringValueParser::new())]
        serial: Option<String>,
        /// Zero-based RX channel
        #[arg(long, default_value_t = 0)]
        channel: usize,
    },
}

#[cfg(not(feature = "soapy"))]
pub(super) fn run(_: Command) -> Result<()> {
    Err("Build tdigi-cli with --features soapy to scan or inspect local receivers.".into())
}

#[cfg(feature = "soapy")]
pub(super) fn run(command: Command) -> Result<()> {
    use std::io::{self, Write};

    let cancel = tdigi_core::Cancel::new();
    let mut out = io::stdout().lock();
    let identity = |device: &soapy::DeviceDescriptor| {
        format!(
            "driver={:?} serial={:?} label={:?}",
            device.driver,
            device.serial,
            device.receiver_label()
        )
    };
    match command {
        Command::Scan => {
            let devices = soapy::enumerate(&cancel)?;
            if devices.is_empty() {
                if let Some(reason) = soapy::explain_empty_scan() {
                    return Err(reason.into());
                }
                writeln!(out, "No local SoapySDR receivers found.")?;
            }
            for device in devices {
                writeln!(out, "{}", identity(&device))?;
            }
        }
        Command::Probe {
            driver,
            serial,
            channel,
        } => {
            let device = soapy::resolve(&driver, serial.as_deref().unwrap_or_default(), &cancel)?;
            let caps = soapy::probe(&device, channel, &cancel)?;
            writeln!(out, "{}", identity(&device))?;
            writeln!(out, "RX channel: {channel} ({} available)", caps.channels)?;
            writeln!(out, "Sample formats: {}", caps.formats.join(", "))?;
            writeln!(out, "Sample rates (S/s): {}", ranges(&caps.rates))?;
            writeln!(out, "Frequencies (Hz): {}", ranges(&caps.frequencies))?;
            writeln!(
                out,
                "Automatic gain: {}",
                if caps.auto_gain { "yes" } else { "no" }
            )?;
            let gain = caps
                .manual_gain
                .as_ref()
                .map_or_else(|| "unavailable".into(), range);
            writeln!(out, "Manual gain (dB): {gain}")?;
        }
    }
    Ok(())
}

#[cfg(feature = "soapy")]
fn ranges(values: &[NumericRange]) -> String {
    if values.is_empty() {
        return "not reported".into();
    }
    values.iter().map(range).collect::<Vec<_>>().join(", ")
}

#[cfg(feature = "soapy")]
fn range(value: &NumericRange) -> String {
    let NumericRange {
        minimum,
        maximum,
        step,
    } = *value;
    if minimum == maximum {
        minimum.to_string()
    } else if step > 0.0 {
        format!("{minimum} to {maximum} (step {step})")
    } else {
        format!("{minimum} to {maximum}")
    }
}
