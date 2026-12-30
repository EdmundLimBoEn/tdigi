//! RF deck USB 3 I/Q. The controller's audio/CAT driver is independent.
use super::{Driver, SampleRates, VendorDriver, receive_manifest};
use crate::{
    Cancel, Cancelled, Result,
    config::{DriverSettings, Source},
    radio::{CentreProvenance, RetuneOutcome},
    source::{CaptureInvalidated, IqBlock, IqSource, SourceInfo},
};
use std::time::{Duration, Instant};
pub use tdigi_ic7760_iq::RATE;
use tdigi_ic7760_iq::Stream;
use time::OffsetDateTime;

pub const ID: &str = "ic7760-iq";
pub const LABEL: &str = "Icom IC-7760 · Main I/Q (USB 3)";

pub(super) const DRIVER: Driver = Driver {
    manifest: receive_manifest(
        ID,
        LABEL,
        true,
        true,
        SampleRates::Fixed(RATE),
        VendorDriver::DeviceDependent,
    ),
    open,
    validate: Some(validate),
};

pub fn source() -> Source {
    Source::Driver {
        driver: ID.into(),
        rate: RATE,
        // The plan needs a positive reference until the Main VFO is read.
        freq_hz: 14_074_000,
        settings: DriverSettings(serde_json::json!({})),
    }
}

fn validate(source: &Source) -> Result<()> {
    if matches!(source,Source::Driver {driver,rate:RATE,settings,..}
        if driver == ID && settings.0.as_object().is_some_and(|obj|obj.is_empty()))
    {
        Ok(())
    } else {
        Err("IC-7760 I/Q requires 1920000 samples/s and empty settings.".into())
    }
}

fn open(_: Source, cancel: &Cancel) -> Result<Box<dyn IqSource>> {
    if cancel.is_cancelled() {
        return Err(Cancelled.into());
    }
    let input = Input::new(tdigi_ic7760_iq::open(&mut std::io::sink())?)?;
    if cancel.is_cancelled() {
        return Err(Cancelled.into());
    }
    Ok(Box::new(input))
}

struct Input {
    stream: Box<dyn Stream>,
    info: SourceInfo,
    next: u64,
    check: Instant,
}

impl Input {
    fn new(mut stream: Box<dyn Stream>) -> Result<Self> {
        let center = stream.frequency()?;
        Ok(Self {
            stream,
            info: SourceInfo {
                rate_hz: RATE,
                rf_center_hz: center,
                start_utc: OffsetDateTime::now_utc(),
            },
            next: 0,
            check: Instant::now(),
        })
    }
}

impl IqSource for Input {
    fn info(&self) -> SourceInfo {
        self.info
    }
    fn is_live(&self) -> bool {
        true
    }
    fn tracks_dial(&self) -> bool {
        true
    }

    fn poll_dial(&mut self) -> Result<Option<RetuneOutcome>> {
        if self.check.elapsed() < Duration::from_millis(500) {
            return Ok(None);
        }
        let center = self.stream.frequency().map_err(lost)?;
        self.check = Instant::now();
        if center == self.info.rf_center_hz {
            return Ok(None);
        }
        self.next = 0;
        self.info.rf_center_hz = center;
        self.info.start_utc = OffsetDateTime::now_utc();
        Ok(Some(RetuneOutcome {
            info: self.info,
            provenance: CentreProvenance::Verified,
            discarded_samples: self.stream.discard_pending(),
        }))
    }

    fn read_block(&mut self, cancel: &Cancel) -> Result<Option<IqBlock>> {
        if cancel.is_cancelled() {
            self.stream.stop()?;
            return Ok(None);
        }
        let samples = self.stream.read().map_err(lost)?;
        let first_index = self.next;
        if first_index == 0 {
            self.info.start_utc = OffsetDateTime::now_utc()
                - time::Duration::seconds_f64(samples.len() as f64 / f64::from(RATE));
        }
        self.next += samples.len() as u64;
        Ok(Some(IqBlock {
            first_index,
            samples,
        }))
    }
}

fn lost(cause: crate::Error) -> crate::Error {
    Box::new(CaptureInvalidated::with_cause(
        "IC-7760 I/Q capture lost. Check USB and restart receive.",
        cause,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use num_complex::Complex32;

    struct Fake {
        hz: i64,
        reads: usize,
    }

    impl Stream for Fake {
        fn frequency(&mut self) -> Result<i64> {
            let current = self.hz;
            self.hz = 7_074_000;
            Ok(current)
        }
        fn backend(&self) -> &'static str {
            "fake"
        }
        fn read(&mut self) -> Result<Vec<Complex32>> {
            self.reads += 1;
            if self.reads == 4 {
                return Err("device removed".into());
            }
            Ok(vec![Complex32::new(0.5, -0.25); 16_384])
        }
        fn stop(&mut self) -> Result<()> {
            Ok(())
        }
    }

    #[test]
    fn follows_main_with_new_sample_epochs_and_invalidates_unplugged_capture() {
        let cancel = Cancel::new();
        let mut rx = Input::new(Box::new(Fake {
            hz: 14_074_000,
            reads: 0,
        }))
        .unwrap();
        assert!(rx.is_live() && rx.has_spectrum() && rx.tracks_dial());
        assert!(rx.ptt_provider().is_none());
        assert_eq!(rx.info().rate_hz, RATE);
        assert_eq!(rx.info().rf_center_hz, 14_074_000);
        for expected in [0, 16_384] {
            let block = rx.read_block(&cancel).unwrap().unwrap();
            assert_eq!(block.first_index, expected);
        }
        rx.check -= Duration::from_secs(1);
        let changed = rx.poll_dial().unwrap().unwrap();
        assert_eq!(changed.info.rf_center_hz, 7_074_000);
        assert_eq!(rx.read_block(&cancel).unwrap().unwrap().first_index, 0);
        let error = rx.read_block(&cancel).unwrap_err();
        assert!(error.is::<CaptureInvalidated>());
        assert!(error.to_string().contains("device removed"));
    }

    #[test]
    fn fixed_rate_no_custom_commands_or_dll_in_profiles() {
        let mut config = source();
        validate(&config).unwrap();
        if let Source::Driver { rate, .. } = &mut config {
            *rate = 960_000;
        }
        assert!(validate(&config).is_err());
        if let Source::Driver { rate, settings, .. } = &mut config {
            *rate = RATE;
            settings.0 = serde_json::json!({"dll":"arbitrary.dll"});
        }
        assert!(validate(&config).is_err());
    }
}
