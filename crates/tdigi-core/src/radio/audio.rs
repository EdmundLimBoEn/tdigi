//! Adapt one mono AF receiver to the existing USB decode pipeline.
use crate::{
    Cancel, Result,
    radio::{CentreProvenance, interfaces::AudioSource},
    source::{IqBlock, IqSource, SourceInfo, validate_rate},
};
use num_complex::Complex32;
use time::OffsetDateTime;

/// The caller supplies the actual dial and sample-clock origin. AF is not a
/// hardware IQ spectrum; the real-valued signal is used only to feed the
/// existing USB audio extraction path at offset zero.
pub struct AudioDecodeSource {
    audio: Box<dyn AudioSource>,
    info: SourceInfo,
    provenance: CentreProvenance,
    live: bool,
    next_index: u64,
}

impl AudioDecodeSource {
    pub fn new(
        audio: Box<dyn AudioSource>,
        dial_hz: i64,
        start_utc: OffsetDateTime,
        provenance: CentreProvenance,
        live: bool,
    ) -> Result<Self> {
        validate_rate(audio.rate_hz())?;
        if dial_hz <= 0 {
            return Err("Invalid audio dial. Check the receiver frequency.".into());
        }
        Ok(Self {
            info: SourceInfo {
                rate_hz: audio.rate_hz(),
                rf_center_hz: dial_hz,
                start_utc,
            },
            audio,
            provenance,
            live,
            next_index: 0,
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
    fn capture_loss(&self) -> Option<crate::CaptureLoss> {
        self.audio.capture_loss()
    }
    fn centre_provenance(&self) -> CentreProvenance {
        self.provenance
    }

    fn read_block(&mut self, cancel: &Cancel) -> Result<Option<IqBlock>> {
        if cancel.is_cancelled() {
            return Ok(None);
        }
        let Some(block) = self.audio.read_audio(cancel)? else {
            return Ok(None);
        };
        if block.first_index != self.next_index || block.samples.is_empty() {
            return Err("Audio interrupted. Restart capture.".into());
        }
        if block.samples.iter().any(|sample| !sample.is_finite()) {
            return Err("Invalid audio sample. Restart capture.".into());
        }
        self.next_index = self
            .next_index
            .checked_add(block.samples.len() as u64)
            .ok_or("Audio timeline exceeded its limit. Restart capture.")?;
        Ok(Some(IqBlock {
            first_index: block.first_index,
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
