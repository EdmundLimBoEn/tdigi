//! SoapySDR receive driver registration and source factory.
use super::{Driver, Manifest, SampleRates, VendorDriver};
use crate::{Cancel, Result, config::Source, source::IqSource};

pub const MANIFEST: Manifest = Manifest {
    id: "soapy",
    label: "Local SDR (SoapySDR)",
    enabled: cfg!(feature = "soapy"),
    visible: true,
    live: true,
    generic_settings: false,
    rx_iq: true,
    rx_audio: false,
    cat: false,
    ptt_kinds: &[],
    tx_audio: false,
    tx_iq: false,
    sample_rates: SampleRates::DeviceDependent,
    vendor_driver: VendorDriver::DeviceDependent,
};

pub(super) const DRIVER: Driver = Driver {
    manifest: MANIFEST,
    open,
    validate: None,
};

#[cfg(feature = "soapy")]
pub fn open_selected(
    device: &crate::source::soapy::DeviceDescriptor,
    channel: usize,
    rate: u32,
    freq_hz: i64,
    gain: crate::config::SoapyGain,
    cancel: &Cancel,
) -> Result<Box<dyn IqSource>> {
    Ok(Box::new(crate::source::soapy::SoapySource::open(
        device, channel, rate, freq_hz, gain, cancel,
    )?))
}

#[cfg(feature = "soapy")]
fn open(source: Source, cancel: &Cancel) -> Result<Box<dyn IqSource>> {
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
    open_selected(&device, channel, rate, freq_hz, gain, cancel)
}

#[cfg(not(feature = "soapy"))]
fn open(_: Source, _: &Cancel) -> Result<Box<dyn IqSource>> {
    Err(crate::config::NO_SOAPY.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_advertises_only_receive_for_soapy() {
        let manifest = super::super::manifests()
            .find(|entry| entry.id == "soapy")
            .unwrap();
        assert_eq!(manifest.enabled, cfg!(feature = "soapy"));
        assert!(manifest.rx_iq && !manifest.rx_audio && !manifest.cat);
        assert!(!manifest.tx_audio && !manifest.tx_iq && manifest.ptt_kinds.is_empty());
        assert_eq!(manifest.sample_rates, SampleRates::DeviceDependent);
        assert_eq!(manifest.vendor_driver, VendorDriver::DeviceDependent);
    }

    #[cfg(not(feature = "soapy"))]
    #[test]
    fn unavailable_build_rejects_a_soapy_source() {
        let source = Source::Soapy {
            driver: "rtlsdr".into(),
            serial: "serial".into(),
            channel: 0,
            rate: 2_048_000,
            freq_hz: 14_050_000,
            gain: crate::config::SoapyGain::Auto,
        };
        let error = super::super::open(source, &Cancel::new()).err().unwrap();
        assert_eq!(error.to_string(), crate::config::NO_SOAPY);
    }
}
