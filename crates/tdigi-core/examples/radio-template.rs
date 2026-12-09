//! Minimal receive source for contributors. This example does not access hardware.
use num_complex::Complex32;
use tdigi_core::{
    Cancel, Result,
    radio::registry::{Manifest, SampleRates, VendorDriver},
    source::{IqBlock, IqSource, SourceInfo},
};
use time::OffsetDateTime;

const MANIFEST: Manifest = Manifest {
    id: "example",
    label: "pending:example.option",
    enabled: true,
    visible: false,
    live: false,
    generic_settings: true,
    rx_iq: true,
    rx_audio: false,
    cat: false,
    ptt_kinds: &[],
    tx_audio: false,
    tx_iq: false,
    sample_rates: SampleRates::Fixed(48_000),
    vendor_driver: VendorDriver::No,
};

struct ExampleSource {
    info: SourceInfo,
    next_index: u64,
}

impl IqSource for ExampleSource {
    fn info(&self) -> SourceInfo {
        self.info
    }

    fn read_block(&mut self, cancel: &Cancel) -> Result<Option<IqBlock>> {
        if cancel.is_cancelled() || self.next_index >= 48_000 {
            return Ok(None);
        }
        let first_index = self.next_index;
        let count = (48_000 - first_index).min(1_000) as usize;
        self.next_index += count as u64;
        Ok(Some(IqBlock {
            first_index,
            samples: vec![Complex32::new(0.0, 0.0); count],
        }))
    }
}

fn main() -> Result<()> {
    let mut source = ExampleSource {
        info: SourceInfo {
            rate_hz: 48_000,
            rf_center_hz: 14_074_000,
            start_utc: OffsetDateTime::UNIX_EPOCH,
        },
        next_index: 0,
    };
    let first = source.read_block(&Cancel::new())?.ok_or("missing block")?;
    println!("{}: {} samples", MANIFEST.id, first.samples.len());
    Ok(())
}
