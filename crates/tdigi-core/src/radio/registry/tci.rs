use super::{Driver, Manifest, SampleRates, VendorDriver};
use crate::radio::tci::{Input, Settings};

pub(super) const DRIVER: Driver = Driver {
    manifest: Manifest {
        generic_settings: true,
        rx_audio: true,
        cat: true,
        ptt_kinds: &["cat"],
        tx_audio: true,
        ..super::receive_manifest(
            "tci",
            "TCI (ExpertSDR / Thetis)",
            true,
            true,
            SampleRates::DeviceDependent,
            VendorDriver::No,
        )
    },
    validate: Some(|source| Settings::from_source(source).map(drop)),
    open: |source, cancel| Ok(Box::new(Input::open(&source, cancel)?)),
};
