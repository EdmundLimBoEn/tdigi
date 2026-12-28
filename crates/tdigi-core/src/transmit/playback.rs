//! A single-use PCM source for an audio device callback.
use crate::Result;
use std::sync::{
    Arc,
    atomic::{AtomicU8, AtomicUsize, Ordering},
};

const PREPARED: u8 = 0;
const ARMED: u8 = 1;
const PLAYING: u8 = 2;
const DRAINING: u8 = 3;
const STOPPED: u8 = 4;

/// One audio callback consumes frames; control and stop may run on other threads.
pub struct Playback {
    samples: Arc<[f32]>,
    position: AtomicUsize,
    state: AtomicU8,
}

impl Playback {
    pub fn new(samples: Vec<f32>) -> Result<Self> {
        if samples.is_empty()
            || samples
                .iter()
                .any(|value| !value.is_finite() || value.abs() > 1.0)
        {
            return Err("invalid prepared audio".into());
        }
        Ok(Self {
            samples: samples.into(),
            position: AtomicUsize::new(0),
            state: AtomicU8::new(PREPARED),
        })
    }

    pub fn start(&self) -> Result<()> {
        self.state
            .compare_exchange(PREPARED, ARMED, Ordering::AcqRel, Ordering::Acquire)
            .map_err(|_| "prepared audio cannot be started")?;
        Ok(())
    }

    /// Stop future callback output. Device-buffered frames still need a backend flush.
    pub fn stop(&self) {
        self.state.fetch_or(STOPPED, Ordering::AcqRel);
    }

    /// True only if Stop prevented the callback from taking even the first frame.
    pub fn stopped_before_output(&self) -> bool {
        let state = self.state.load(Ordering::Acquire);
        state & STOPPED != 0 && matches!(state & !STOPPED, PREPARED | ARMED)
    }

    pub fn submitted(&self) -> bool {
        self.state.load(Ordering::Acquire) == DRAINING
    }

    /// Fill interleaved device samples, duplicating mono to every channel.
    pub fn render(&self, output: &mut [f32], channels: usize) -> Result<()> {
        if channels == 0 || !output.len().is_multiple_of(channels) {
            output.fill(0.0);
            return Err("invalid audio callback shape".into());
        }
        let mut position = self.position.load(Ordering::Relaxed);
        for frame in output.chunks_exact_mut(channels) {
            // Claim the first frame before copying it. The position is published
            // only at the end of the callback and cannot settle a race with Stop.
            let playing = match self.state.load(Ordering::Acquire) {
                PLAYING => true,
                ARMED => self
                    .state
                    .compare_exchange(ARMED, PLAYING, Ordering::AcqRel, Ordering::Acquire)
                    .is_ok(),
                _ => false,
            };
            let value = if playing && position < self.samples.len() {
                let value = self.samples[position];
                position += 1;
                value
            } else {
                0.0
            };
            frame.fill(value);
        }
        self.position.store(position, Ordering::Release);
        if position == self.samples.len() {
            let _ =
                self.state
                    .compare_exchange(PLAYING, DRAINING, Ordering::AcqRel, Ordering::Acquire);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plays_once_and_fills_every_output_channel() {
        let playback = Playback::new(vec![0.25, -0.5, 0.75]).unwrap();
        let mut before = [1.0; 4];
        playback.render(&mut before, 2).unwrap();
        assert_eq!(before, [0.0; 4]);
        playback.start().unwrap();
        let mut first = [0.0; 4];
        playback.render(&mut first, 2).unwrap();
        assert_eq!(first, [0.25, 0.25, -0.5, -0.5]);
        assert!(!playback.submitted());
        let mut last = [1.0; 4];
        playback.render(&mut last, 2).unwrap();
        assert_eq!(last, [0.75, 0.75, 0.0, 0.0]);
        assert!(playback.submitted());
        assert!(playback.start().is_err());
    }

    #[test]
    fn stopping_before_the_first_frame_survives_late_callbacks_and_retries() {
        for start in [false, true] {
            let playback = Playback::new(vec![0.75]).unwrap();
            let mut data = [1.0; 2];
            playback.render(&mut data, 2).unwrap();
            assert_eq!(data, [0.0; 2]);
            if start {
                playback.start().unwrap();
                playback.render(&mut [], 2).unwrap();
                assert!(playback.render(&mut [0.0], 2).is_err());
            }
            assert!(!playback.stopped_before_output());
            for _ in 0..2 {
                playback.stop();
                assert!(playback.stopped_before_output());
                assert!(playback.start().is_err());
                data.fill(1.0);
                playback.render(&mut data, 2).unwrap();
                assert_eq!(data, [0.0; 2]);
            }
        }
    }

    #[test]
    fn stop_cannot_be_undone_and_invalid_callbacks_emit_silence() {
        let playback = Playback::new(vec![0.4, -0.4]).unwrap();
        playback.stop();
        assert!(playback.start().is_err());
        let mut output = [1.0; 2];
        playback.render(&mut output, 1).unwrap();
        assert_eq!(output, [0.0; 2]);
        output.fill(1.0);
        assert!(playback.render(&mut output, 0).is_err());
        assert_eq!(output, [0.0; 2]);
        assert!(Playback::new(vec![f32::NAN]).is_err());
    }
}
