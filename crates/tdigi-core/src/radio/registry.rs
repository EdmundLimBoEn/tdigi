//! Built-in receive drivers and their advertised capabilities.
use crate::{
    Cancel, Result,
    config::{Format, Source},
    source::{FileFormat, FileSource, IqSource, RtlSource, SourceInfo},
};
use serde::Serialize;
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum SampleRates {
    /// Supported rates are determined by probing the particular device.
    DeviceDependent,
    /// The driver accepts rates on the core DSP grid, subject to device limits.
    DspGrid,
    RtlTcp,
    Fixed(u32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum VendorDriver {
    No,
    DeviceDependent,
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Manifest {
    pub id: &'static str,
    pub label: &'static str,
    pub enabled: bool,
    pub rx_iq: bool,
    pub rx_audio: bool,
    pub cat: bool,
    pub ptt_kinds: &'static [&'static str],
    pub tx_audio: bool,
    pub tx_iq: bool,
    pub sample_rates: SampleRates,
    pub vendor_driver: VendorDriver,
}

struct Driver {
    manifest: Manifest,
    open: fn(Source, &Cancel) -> Result<Box<dyn IqSource>>,
}

const fn receive_manifest(
    id: &'static str,
    label: &'static str,
    enabled: bool,
    sample_rates: SampleRates,
    vendor_driver: VendorDriver,
) -> Manifest {
    Manifest {
        id,
        label,
        enabled,
        rx_iq: true,
        rx_audio: false,
        cat: false,
        ptt_kinds: &[],
        tx_audio: false,
        tx_iq: false,
        sample_rates,
        vendor_driver,
    }
}

const DRIVERS: &[Driver] = &[
    Driver {
        manifest: receive_manifest(
            "file",
            "File / receive YAML",
            true,
            SampleRates::DspGrid,
            VendorDriver::No,
        ),
        open: open_file,
    },
    Driver {
        manifest: receive_manifest(
            "rtlTcp",
            "rtl_tcp server",
            true,
            SampleRates::RtlTcp,
            VendorDriver::No,
        ),
        open: open_rtl,
    },
    Driver {
        manifest: receive_manifest(
            "soapy",
            "Local SDR (SoapySDR)",
            cfg!(feature = "soapy"),
            SampleRates::DeviceDependent,
            VendorDriver::DeviceDependent,
        ),
        open: open_soapy,
    },
    Driver {
        manifest: receive_manifest(
            "webSdr",
            "pending:websdr.option",
            true,
            SampleRates::DeviceDependent,
            VendorDriver::No,
        ),
        open: open_web_sdr,
    },
];

pub fn manifests() -> impl Iterator<Item = &'static Manifest> {
    DRIVERS.iter().map(|driver| &driver.manifest)
}

pub fn enabled_source_types() -> Vec<&'static str> {
    manifests()
        .filter(|manifest| manifest.enabled)
        .map(|manifest| manifest.id)
        .collect()
}

pub fn open(source: Source, cancel: &Cancel) -> Result<Box<dyn IqSource>> {
    let id = match &source {
        Source::File { .. } => "file",
        Source::RtlTcp { .. } => "rtlTcp",
        Source::Soapy { .. } => "soapy",
        Source::WebSdr { .. } => "webSdr",
    };
    let driver = DRIVERS
        .iter()
        .find(|driver| driver.manifest.id == id)
        .ok_or("unknown receive driver")?;
    (driver.open)(source, cancel)
}

fn open_file(source: Source, _: &Cancel) -> Result<Box<dyn IqSource>> {
    let Source::File {
        path,
        format,
        rate,
        freq_hz,
        start_utc,
    } = source
    else {
        return Err("expected file source".into());
    };
    Ok(Box::new(FileSource::open(
        &path,
        match format {
            Format::Cf32le => FileFormat::Cf32le,
            Format::S16le => FileFormat::S16le,
        },
        SourceInfo {
            rate_hz: rate,
            rf_center_hz: freq_hz,
            start_utc: OffsetDateTime::parse(&start_utc, &Rfc3339)?,
        },
    )?))
}

fn open_rtl(source: Source, cancel: &Cancel) -> Result<Box<dyn IqSource>> {
    Ok(Box::new(RtlSource::connect(source.rtl_config()?, cancel)?))
}

#[cfg(feature = "soapy")]
fn open_soapy(source: Source, cancel: &Cancel) -> Result<Box<dyn IqSource>> {
    let Source::Soapy {
        driver,
        serial,
        channel,
        rate,
        freq_hz,
        gain,
    } = source
    else {
        return Err("expected Soapy source".into());
    };
    let device = crate::source::soapy::resolve(&driver, &serial, cancel)?;
    Ok(Box::new(crate::source::soapy::SoapySource::open(
        &device, channel, rate, freq_hz, gain, cancel,
    )?))
}

#[cfg(not(feature = "soapy"))]
fn open_soapy(_: Source, _: &Cancel) -> Result<Box<dyn IqSource>> {
    Err(crate::config::NO_SOAPY.into())
}

fn open_web_sdr(source: Source, cancel: &Cancel) -> Result<Box<dyn IqSource>> {
    Ok(Box::new(crate::source::kiwi::KiwiIqSource::connect(
        source.kiwi_config()?,
        cancel,
    )?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn registry_opens_file_and_preserves_samples_and_metadata() {
        let mut file = tempfile::NamedTempFile::new().unwrap();
        file.write_all(&[0, 64, 0, 192]).unwrap();
        let source = Source::File {
            path: file.path().to_owned(),
            format: Format::S16le,
            rate: 48_000,
            freq_hz: 14_074_000,
            start_utc: "2026-12-04T12:00:00Z".into(),
        };
        let mut source = open(source, &Cancel::new()).unwrap();
        assert_eq!(source.info().rate_hz, 48_000);
        assert_eq!(source.info().rf_center_hz, 14_074_000);
        let block = source.read_block(&Cancel::new()).unwrap().unwrap();
        assert_eq!(block.first_index, 0);
        assert_eq!(block.samples, [num_complex::Complex32::new(0.5, -0.5)]);
        assert!(source.read_block(&Cancel::new()).unwrap().is_none());
    }

    #[test]
    fn manifests_are_unique_and_report_compiled_availability() {
        let entries: Vec<_> = manifests().collect();
        let ids: std::collections::HashSet<_> = entries.iter().map(|m| m.id).collect();
        assert_eq!(ids.len(), entries.len());
        let soapy = entries.iter().find(|m| m.id == "soapy").unwrap();
        assert_eq!(soapy.enabled, cfg!(feature = "soapy"));
        assert_eq!(enabled_source_types().contains(&"soapy"), soapy.enabled);
        assert!(entries.iter().all(|m| m.rx_iq
            && !m.tx_iq
            && !m.tx_audio
            && !m.cat
            && m.ptt_kinds.is_empty()));
    }
}
