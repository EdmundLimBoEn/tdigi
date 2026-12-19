//! UTC-aligned digital mode slot framing over a continuous mono sample clock.

use time::OffsetDateTime;

use crate::{
    Result,
    decoder::Mode,
    slice::{AUDIO_RATE_HZ, AudioBlock},
};

const NANOS_PER_SECOND: i128 = 1_000_000_000;
pub const FRAMES_PER_SLOT: usize = Mode::Ft8.frames_per_slot();

#[derive(Debug)]
pub struct Slot {
    pub utc: OffsetDateTime,
    pub pcm: Vec<i16>,
    pub clipped: u64,
}

enum SlotBuffer {
    Pcm(Vec<i16>),
    RealAudio(Vec<f32>),
}

pub struct SlotFramer {
    expected_index: u64,
    next_slot_index: u64,
    next_slot_ns: i128,
    buffer: SlotBuffer,
    clipped: u64,
    mode: Mode,
}

impl SlotFramer {
    pub fn new(start_utc: OffsetDateTime) -> Result<Self> {
        Self::with_mode(start_utc, Mode::Ft8)
    }

    pub fn with_mode(start_utc: OffsetDateTime, mode: Mode) -> Result<Self> {
        Self::for_source(start_utc, mode, false)
    }

    pub(crate) fn for_source(
        start_utc: OffsetDateTime,
        mode: Mode,
        is_audio: bool,
    ) -> Result<Self> {
        if mode.period_nanos() == 0 {
            return Err("streaming mode is not a slotted mode".into());
        }
        let start_ns = start_utc.unix_timestamp_nanos();
        let delay_ns = (-start_ns).rem_euclid(mode.period_nanos());
        let first =
            (delay_ns * i128::from(AUDIO_RATE_HZ) + NANOS_PER_SECOND - 1) / NANOS_PER_SECOND;
        Ok(Self {
            expected_index: 0,
            next_slot_index: u64::try_from(first)?,
            next_slot_ns: start_ns + delay_ns,
            buffer: if is_audio {
                SlotBuffer::RealAudio(Vec::with_capacity(mode.frames_per_slot()))
            } else {
                SlotBuffer::Pcm(Vec::with_capacity(mode.frames_per_slot()))
            },
            clipped: 0,
            mode,
        })
    }

    /// Discard an initial partial UTC slot and only return complete mode-specific slots.
    /// Dropping this framer discards an unfinished slot.
    pub fn push(&mut self, block: AudioBlock) -> Result<Vec<Slot>> {
        if block.rate_hz != AUDIO_RATE_HZ || block.first_index != self.expected_index {
            return Err(
                "discontinuous or invalid-rate audio block; start a new slot framer".into(),
            );
        }
        if block.mono.iter().any(|value| !value.is_finite()) {
            return Err("nonfinite audio sample".into());
        }
        let end = self
            .expected_index
            .checked_add(block.mono.len() as u64)
            .ok_or("audio timeline overflow")?;
        let skip = self
            .next_slot_index
            .saturating_sub(block.first_index)
            .min(block.mono.len() as u64);
        let mut slots = Vec::new();

        let mut samples = block.mono.into_iter().skip(skip as usize);
        while let Some(pcm) = self.fill_slot(&mut samples) {
            // The next boundary can lie past year 9999 even when every
            // sample in the recording has a representable UTC timestamp.
            slots.push(Slot {
                utc: OffsetDateTime::from_unix_timestamp_nanos(self.next_slot_ns)?,
                pcm,
                clipped: std::mem::take(&mut self.clipped),
            });
            self.next_slot_ns += self.mode.period_nanos();
            self.next_slot_index = self
                .next_slot_index
                .checked_add(self.mode.frames_per_slot() as u64)
                .ok_or("audio timeline overflow")?;
        }
        self.expected_index = end;
        Ok(slots)
    }

    fn fill_slot(&mut self, samples: &mut impl Iterator<Item = f32>) -> Option<Vec<i16>> {
        let frames = self.mode.frames_per_slot();
        let mut quantize = |value: f32, gain: f32| {
            self.clipped += u64::from(!(-1.0..=1.0).contains(&value));
            ((value * gain).clamp(-1.0, 1.0) * 32767.0).round() as i16
        };
        match &mut self.buffer {
            SlotBuffer::Pcm(pcm) => {
                pcm.extend(samples.take(frames - pcm.len()).map(|v| quantize(v, 1.0)));
                (pcm.len() == frames).then(|| std::mem::replace(pcm, Vec::with_capacity(frames)))
            }
            SlotBuffer::RealAudio(audio) => {
                audio.extend(samples.take(frames - audio.len()));
                if audio.len() < frames {
                    return None;
                }
                // Selecting either sideband halves a real signal's amplitude.
                // Restore the level before rounding, up to the slot's headroom.
                let peak = audio.iter().fold(0.0_f32, |peak, v| peak.max(v.abs()));
                let gain = peak.recip().clamp(1.0, 2.0);
                Some(audio.drain(..).map(|v| quantize(v, gain)).collect())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::macros::datetime;

    fn block(first_index: u64, frames: usize, value: f32) -> AudioBlock {
        AudioBlock {
            first_index,
            rate_hz: AUDIO_RATE_HZ,
            mono: vec![value; frames],
        }
    }

    #[test]
    fn real_audio_uses_one_gain_per_slot_before_rounding() {
        let mut framer =
            SlotFramer::for_source(OffsetDateTime::UNIX_EPOCH, Mode::Ft4, true).unwrap();
        let n = Mode::Ft4.frames_per_slot();
        assert!(framer.push(block(0, n - 1, 0.1875)).unwrap().is_empty());
        let mut tail = block((n - 1) as u64, 2 * n + 1, 0.1875);
        tail.mono[0] = -0.75;
        tail.mono[1] = 0.375 / 32767.0;
        tail.mono[n + 1] = 1.25;
        let slots = framer.push(tail).unwrap();
        assert_eq!(slots.len(), 3);
        assert_eq!(slots[0].pcm[0], 8192);
        assert_eq!(slots[0].pcm[n - 1], -32767);
        assert_eq!(&slots[1].pcm[..2], &[1, 12288]);
        assert_eq!(&slots[2].pcm[..2], &[32767, 6144]);
        assert_eq!(
            [slots[0].clipped, slots[1].clipped, slots[2].clipped],
            [0, 0, 1]
        );
    }

    #[test]
    fn exact_slots_cross_midnight_without_drift() {
        let mut framer = SlotFramer::new(datetime!(2026-12-04 23:59:45 UTC)).unwrap();
        assert!(
            framer
                .push(block(0, FRAMES_PER_SLOT - 1, 0.25))
                .unwrap()
                .is_empty()
        );
        let slots = framer
            .push(block(
                (FRAMES_PER_SLOT - 1) as u64,
                FRAMES_PER_SLOT + 1,
                2.0,
            ))
            .unwrap();
        assert_eq!(slots.len(), 2);
        assert_eq!(slots[0].utc, datetime!(2026-12-04 23:59:45 UTC));
        assert_eq!(slots[1].utc, datetime!(2026-12-05 00:00:00 UTC));
        assert_eq!(slots[0].pcm.len(), FRAMES_PER_SLOT);
        assert_eq!(slots[0].pcm[0], 8192);
        assert_eq!(slots[0].pcm[FRAMES_PER_SLOT - 1], 32767);
        assert_eq!(slots[0].clipped, 1);
        assert_eq!(slots[1].clipped, FRAMES_PER_SLOT as u64);
        assert!(
            framer
                .push(block(2 * FRAMES_PER_SLOT as u64, FRAMES_PER_SLOT - 1, 0.0))
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn final_utc_slot_needs_no_timestamp_for_an_unused_successor() {
        for (mode, last) in [
            (Mode::Ft8, datetime!(9999-12-31 23:59:45 UTC)),
            (Mode::Ft4, datetime!(9999-12-31 23:59:52.5 UTC)),
            (Mode::Js8Turbo, datetime!(9999-12-31 23:59:54 UTC)),
        ] {
            let mut framer = SlotFramer::with_mode(last, mode).unwrap();
            let frames = mode.frames_per_slot();
            let slots = framer.push(block(0, frames, 0.25)).unwrap();
            assert_eq!(slots.len(), 1);
            assert_eq!(slots[0].utc, last);
            assert_eq!(slots[0].pcm.len(), frames);
            assert!(framer.push(block(frames as u64, frames, 0.0)).is_err());
        }

        let mut tail = SlotFramer::new(datetime!(9999-12-31 23:59:59 UTC)).unwrap();
        assert!(tail.push(block(0, 12_000, 0.0)).unwrap().is_empty());
    }

    #[test]
    fn unaligned_start_ceil_and_timezone() {
        let start = datetime!(2026-12-05 07:59:59.999999999 +08:00);
        let mut framer = SlotFramer::new(start).unwrap();
        assert!(
            framer
                .push(block(0, FRAMES_PER_SLOT, 0.0))
                .unwrap()
                .is_empty()
        );
        let slots = framer.push(block(FRAMES_PER_SLOT as u64, 1, -2.0)).unwrap();
        assert_eq!(slots.len(), 1);
        assert_eq!(slots[0].utc, datetime!(2026-12-05 00:00:00 UTC));
        assert_eq!(slots[0].pcm[0], 0);
        assert_eq!(slots[0].pcm[FRAMES_PER_SLOT - 1], -32767);
        assert_eq!(slots[0].clipped, 1);
    }

    #[test]
    fn ft4_half_seconds_cross_midnight_and_skip_initial_partial() {
        let mut framer =
            SlotFramer::with_mode(datetime!(2026-12-04 23:59:51 UTC), Mode::Ft4).unwrap();
        let slots = framer.push(block(0, 9 * 12_000, 0.0)).unwrap();
        assert_eq!(slots.len(), 1);
        assert_eq!(slots[0].utc, datetime!(2026-12-04 23:59:52.5 UTC));
        assert_eq!(slots[0].pcm.len(), 90_000);
        let slots = framer.push(block(9 * 12_000, 180_000, 0.0)).unwrap();
        assert_eq!(slots.len(), 2);
        assert_eq!(slots[0].utc, datetime!(2026-12-05 00:00:00 UTC));
        assert_eq!(slots[1].utc, datetime!(2026-12-05 00:00:07.5 UTC));
    }

    #[test]
    fn rejects_discontinuous_audio() {
        let mut framer = SlotFramer::new(datetime!(2026-12-05 00:00 UTC)).unwrap();
        assert!(framer.push(block(0, 11, 0.0)).unwrap().is_empty());
        assert!(framer.push(block(12, 10, 0.0)).is_err());
        assert!(framer.push(block(11, 10, f32::INFINITY)).is_err());
        assert!(
            framer
                .push(AudioBlock {
                    first_index: 11,
                    rate_hz: 48_000,
                    mono: vec![]
                })
                .is_err()
        );
    }
}
