//! Test receiver registered through the generic driver configuration.
use super::{Driver, Manifest, SampleRates, VendorDriver};
use crate::{
    Cancel, Result,
    config::Source,
    radio::loopback::LoopbackRadio,
    source::{IqSource, REPLAY_CLOCK_ERROR, SourceInfo, replay_clock, validate_rate},
};
use num_complex::Complex32;
use serde::Deserialize;
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

pub(super) const DRIVER: Driver = Driver {
    manifest: Manifest {
        id: "loopback",
        label: "Loopback receiver",
        enabled: true,
        visible: cfg!(feature = "radio-template"),
        live: false,
        generic_settings: true,
        rx_iq: true,
        rx_audio: false,
        cat: false,
        ptt_kinds: &[],
        tx_audio: false,
        tx_iq: false,
        sample_rates: SampleRates::DspGrid,
        vendor_driver: VendorDriver::No,
    },
    open,
    validate: Some(validate),
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Settings {
    samples: u32,
    i: f32,
    q: f32,
    start_utc: String,
}

fn settings(source: &Source) -> Result<(SourceInfo, Settings)> {
    let Source::Driver {
        driver,
        rate,
        freq_hz,
        settings,
    } = source
    else {
        return Err(super::INVALID_DRIVER.into());
    };
    if driver != DRIVER.manifest.id {
        return Err(super::INVALID_DRIVER.into());
    }
    validate_rate(*rate)?;
    let settings: Settings =
        serde_json::from_value(settings.0.clone()).map_err(|_| super::INVALID_DRIVER)?;
    if *freq_hz <= 0
        || settings.samples > 1_000_000
        || !settings.i.is_finite()
        || !settings.q.is_finite()
    {
        return Err(super::INVALID_DRIVER.into());
    }
    let info = SourceInfo {
        rate_hz: *rate,
        rf_center_hz: *freq_hz,
        start_utc: OffsetDateTime::parse(&settings.start_utc, &Rfc3339)
            .map_err(|_| super::INVALID_DRIVER)?,
    };
    let (info, clock_limit) = replay_clock(info)?;
    if u64::from(settings.samples) > clock_limit {
        return Err(REPLAY_CLOCK_ERROR.into());
    }
    Ok((info, settings))
}

fn validate(source: &Source) -> Result<()> {
    settings(source).map(|_| ())
}

fn open(source: Source, cancel: &Cancel) -> Result<Box<dyn IqSource>> {
    if cancel.is_cancelled() {
        return Err(crate::Cancelled.into());
    }
    let (info, settings) = settings(&source)?;
    Ok(Box::new(LoopbackRadio::new(
        info,
        vec![Complex32::new(settings.i, settings.q); settings.samples as usize],
    )?))
}
