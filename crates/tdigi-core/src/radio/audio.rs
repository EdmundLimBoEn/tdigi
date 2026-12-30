//! Adapt one mono AF receiver to the existing USB decode pipeline.
use crate::{
    Cancel, Result,
    radio::{CentreProvenance, interfaces::AudioSource},
    source::{IqBlock, IqSource, REPLAY_CLOCK_ERROR, SourceInfo, replay_clock, validate_rate},
};
use num_complex::Complex32;
use time::OffsetDateTime;

pub(super) const AUDIO_INTERRUPTED: &str = "Audio interrupted. Restart capture.";

/// The caller supplies the actual dial and sample-clock origin. AF is not a
/// hardware IQ spectrum; the real-valued signal is used only to feed the
/// existing USB audio extraction path at offset zero.
pub struct AudioDecodeSource {
    audio: Box<dyn AudioSource>,
    info: SourceInfo,
    provenance: CentreProvenance,
    live: bool,
    clock_limit: u64,
    next_index: u64,
    origin: u64,
}

impl AudioDecodeSource {
    #[cfg(feature = "audio-input")]
    pub(super) fn follow_verified_dial(&mut self, hz: i64) -> crate::radio::RetuneOutcome {
        let discarded_samples = self.audio.discard_pending();
        self.next_index += discarded_samples;
        self.info.start_utc += time::Duration::seconds_f64(
            (self.next_index - self.origin) as f64 / f64::from(self.info.rate_hz),
        );
        self.origin = self.next_index;
        self.info.rf_center_hz = hz;
        crate::radio::RetuneOutcome {
            info: self.info,
            provenance: CentreProvenance::Verified,
            discarded_samples,
        }
    }

    pub fn new(
        audio: Box<dyn AudioSource>,
        dial_hz: i64,
        start_utc: OffsetDateTime,
        provenance: CentreProvenance,
        live: bool,
    ) -> Result<Self> {
        let rate_hz = audio.rate_hz();
        validate_rate(rate_hz)?;
        if dial_hz <= 0 {
            return Err("Invalid audio dial. Check the receiver frequency.".into());
        }
        let info = SourceInfo {
            rate_hz,
            rf_center_hz: dial_hz,
            start_utc,
        };
        let (info, clock_limit) = if live {
            (info, u64::MAX)
        } else {
            replay_clock(info)?
        };
        Ok(Self {
            info,
            clock_limit,
            audio,
            provenance,
            live,
            next_index: 0,
            origin: 0,
        })
    }
}

impl IqSource for AudioDecodeSource {
    fn info(&self) -> SourceInfo {
        self.info
    }
    fn is_live(&self) -> bool {
        self.live
    }
    fn is_audio(&self) -> bool {
        true
    }
    fn capture_losses(&self) -> Vec<crate::CaptureLoss> {
        self.audio.capture_loss().into_iter().collect()
    }
    fn centre_provenance(&self) -> CentreProvenance {
        self.provenance
    }

    fn read_block(&mut self, cancel: &Cancel) -> Result<Option<IqBlock>> {
        if cancel.is_cancelled() {
            return Ok(None);
        }
        if self.next_index > self.clock_limit {
            return Err(REPLAY_CLOCK_ERROR.into());
        }
        let Some(mut block) = self.audio.read_audio(cancel)? else {
            return Ok(None);
        };
        if block.first_index != self.next_index || block.samples.is_empty() {
            return Err(AUDIO_INTERRUPTED.into());
        }
        // Advance by the full read so the first excess sample remains an
        // error after delivering the valid prefix of a replay block.
        let count = block.samples.len() as u64;
        let allowed = (self.clock_limit - self.next_index).min(count) as usize;
        block.samples.truncate(allowed);
        if block.samples.iter().any(|sample| !sample.is_finite()) {
            return Err("Invalid audio sample. Restart capture.".into());
        }
        self.next_index = self
            .next_index
            .checked_add(count)
            .ok_or("Audio timeline exceeded its limit. Restart capture.")?;
        if allowed == 0 {
            return Err(REPLAY_CLOCK_ERROR.into());
        }
        Ok(Some(IqBlock {
            first_index: block.first_index - self.origin,
            samples: block
                .samples
                .into_iter()
                .map(|sample| Complex32::new(sample, 0.0))
                .collect(),
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::radio::interfaces::AudioBlock;

    struct Blocks(Vec<AudioBlock>);
    impl AudioSource for Blocks {
        fn rate_hz(&self) -> u32 {
            48_000
        }
        fn read_audio(&mut self, _: &Cancel) -> Result<Option<AudioBlock>> {
            Ok((!self.0.is_empty()).then(|| self.0.remove(0)))
        }
    }

    #[test]
    fn replay_clock_keeps_mono_audio_through_the_last_in_range_frame() {
        use time::macros::datetime;

        let replay = |start, blocks| {
            AudioDecodeSource::new(
                Box::new(Blocks(blocks)),
                14_074_000,
                start,
                CentreProvenance::Requested,
                false,
            )
        };
        assert!(replay(datetime!(0000-01-01 00:00 +01:00), vec![]).is_err());
        // At 48 kHz the remaining 21 microseconds contain two sample starts.
        let start = datetime!(9999-12-31 22:59:59.999979 -01:00);
        for (count, extra) in [(2, false), (3, false), (2, true)] {
            let mut blocks = vec![AudioBlock {
                first_index: 0,
                samples: vec![0.5; count],
            }];
            if extra {
                blocks.push(AudioBlock {
                    first_index: 2,
                    samples: vec![0.25],
                });
            }
            let mut source = replay(start, blocks).unwrap();
            assert_eq!(source.info().start_utc.offset(), time::UtcOffset::UTC);
            let cancel = Cancel::new();
            let block = source.read_block(&cancel).unwrap().unwrap();
            assert_eq!(block.samples, [Complex32::new(0.5, 0.0); 2]);
            if count == 2 && !extra {
                assert!(source.read_block(&cancel).unwrap().is_none());
            } else {
                for _ in 0..2 {
                    let error = source.read_block(&cancel).unwrap_err();
                    assert_eq!(error.to_string(), REPLAY_CLOCK_ERROR);
                }
                cancel.cancel();
                assert!(source.read_block(&cancel).unwrap().is_none());
            }
        }
    }

    #[test]
    fn rejects_gaps_and_nonfinite_audio_without_advancing() {
        let blocks = Blocks(vec![
            AudioBlock {
                first_index: 0,
                samples: vec![0.5, -0.5],
            },
            AudioBlock {
                first_index: 3,
                samples: vec![0.25],
            },
            AudioBlock {
                first_index: 2,
                samples: vec![f32::NAN],
            },
            AudioBlock {
                first_index: 2,
                samples: vec![0.25],
            },
        ]);
        let mut source = AudioDecodeSource::new(
            Box::new(blocks),
            14_074_000,
            OffsetDateTime::UNIX_EPOCH,
            CentreProvenance::Requested,
            true,
        )
        .unwrap();
        let cancel = Cancel::new();
        assert!(source.is_audio() && source.is_live());
        assert_eq!(source.centre_provenance(), CentreProvenance::Requested);
        assert_eq!(
            source.read_block(&cancel).unwrap().unwrap().samples,
            [Complex32::new(0.5, 0.0), Complex32::new(-0.5, 0.0)]
        );
        assert!(source.read_block(&cancel).is_err());
        assert!(source.read_block(&cancel).is_err());
        assert_eq!(source.read_block(&cancel).unwrap().unwrap().first_index, 2);
        cancel.cancel();
        assert!(source.read_block(&cancel).unwrap().is_none());
    }

    #[test]
    fn audio_session_rejects_a_fabricated_rf_offset() {
        use crate::{config::Slice, decoder::Mode};
        let source = AudioDecodeSource::new(
            Box::new(Blocks(vec![])),
            14_074_000,
            OffsetDateTime::UNIX_EPOCH,
            CentreProvenance::Requested,
            true,
        )
        .unwrap();
        let slice = Slice {
            name: "ft8".into(),
            mode: Mode::Ft8,
            decoder: "jt9".into(),
            offset_hz: 1_000,
        };
        let error =
            crate::Session::new_multi(Box::new(source), &[slice], std::path::Path::new("jt9"))
                .err()
                .unwrap();
        assert_eq!(
            error.to_string(),
            "Audio input requires zero offset. Tune on the radio."
        );
    }
}
