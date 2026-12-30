//! The worker's playback boundary. These sinks receive demodulated mono PCM only.
use crate::{Cancel, Result};
use std::{fs::File, io::BufWriter, path::Path};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WriteReport {
    pub written: usize,
    pub dropped: usize,
}

#[derive(Clone, Debug, Default, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioSinkStats {
    pub rate_hz: u32,
    pub queued_frames: usize,
    pub dropped_frames: u64,
    /// Missing PCM frames in callbacks that ran short, excluding prefill.
    pub underruns: u64,
    pub underrun_events: u64,
    pub device_xruns: u64,
    pub high_water: usize,
    pub device_error: bool,
    pub correction_ppm: f64,
    /// Null-sink observations for the current PCM generation (CI only).
    pub observed_frames: u64,
    pub observed_peak: Option<f32>,
}

pub trait AudioSink: Send {
    fn stats(&self) -> AudioSinkStats {
        AudioSinkStats {
            rate_hz: self.rate_hz(),
            ..Default::default()
        }
    }
    fn rate_hz(&self) -> u32;
    fn write_mono(&mut self, epoch: u64, frames: &[f32]) -> Result<WriteReport>;
    fn invalidate(&mut self, epoch: u64);
    fn finish(&mut self) -> Result<()>;

    /// Sinks that wait for buffered playback should poll for Stop or mute
    /// while draining. Immediate finalizers need no extra work.
    fn finish_interruptible(&mut self, _stop: &mut dyn FnMut() -> bool) -> Result<()> {
        self.finish()
    }

    /// At EOF the filter tail may be larger than a playback queue's remaining space.
    fn finish_with_tail(&mut self, epoch: u64, frames: &[f32], cancel: &Cancel) -> Result<()> {
        self.finish_with_tail_interruptible(epoch, frames, &mut || cancel.is_cancelled())
    }

    fn finish_with_tail_interruptible(
        &mut self,
        epoch: u64,
        frames: &[f32],
        stop: &mut dyn FnMut() -> bool,
    ) -> Result<()> {
        let write = if stop() {
            Ok(())
        } else {
            self.write_mono(epoch, frames).map(drop)
        };
        if stop() {
            self.invalidate(epoch.saturating_add(1));
        }
        write.and(self.finish_interruptible(stop))
    }
}

pub struct NullSink {
    rate: u32,
    epoch: u64,
    frames: u64,
    peak: f32,
    epoch_frames: u64,
    epoch_peak: f32,
}

impl NullSink {
    pub fn new(rate: u32) -> Self {
        Self {
            rate,
            epoch: 0,
            frames: 0,
            peak: 0.0,
            epoch_frames: 0,
            epoch_peak: 0.0,
        }
    }

    pub fn frames(&self) -> u64 {
        self.frames
    }
    pub fn peak(&self) -> f32 {
        self.peak
    }
}

impl AudioSink for NullSink {
    fn stats(&self) -> AudioSinkStats {
        AudioSinkStats {
            rate_hz: self.rate,
            observed_frames: self.epoch_frames,
            observed_peak: Some(self.epoch_peak),
            ..Default::default()
        }
    }
    fn rate_hz(&self) -> u32 {
        self.rate
    }

    fn write_mono(&mut self, epoch: u64, frames: &[f32]) -> Result<WriteReport> {
        if epoch < self.epoch {
            return Ok(WriteReport {
                written: 0,
                dropped: frames.len(),
            });
        }
        self.invalidate(epoch);
        self.frames += frames.len() as u64;
        self.epoch_frames += frames.len() as u64;
        self.epoch_peak = frames
            .iter()
            .fold(self.epoch_peak, |peak, frame| peak.max(frame.abs()));
        self.peak = self.peak.max(self.epoch_peak);
        Ok(WriteReport {
            written: frames.len(),
            dropped: 0,
        })
    }

    fn invalidate(&mut self, epoch: u64) {
        if epoch > self.epoch {
            self.epoch = epoch;
            self.epoch_frames = 0;
            self.epoch_peak = 0.0;
        }
    }
    fn finish(&mut self) -> Result<()> {
        Ok(())
    }
}

pub struct WavSink {
    rate: u32,
    epoch: u64,
    writer: Option<hound::WavWriter<BufWriter<File>>>,
}

impl WavSink {
    pub fn new(path: impl AsRef<Path>, rate: u32) -> Result<Self> {
        Self::from_file(File::create(path).map_err(hound::Error::from)?, rate)
    }

    /// Write to a newly created, empty file positioned at byte zero.
    pub fn from_file(file: File, rate: u32) -> Result<Self> {
        let writer = hound::WavWriter::new(
            BufWriter::new(file),
            hound::WavSpec {
                channels: 1,
                sample_rate: rate,
                bits_per_sample: 32,
                sample_format: hound::SampleFormat::Float,
            },
        )?;
        Ok(Self {
            rate,
            epoch: 0,
            writer: Some(writer),
        })
    }
}

impl AudioSink for WavSink {
    fn rate_hz(&self) -> u32 {
        self.rate
    }

    fn write_mono(&mut self, epoch: u64, frames: &[f32]) -> Result<WriteReport> {
        if epoch < self.epoch {
            return Ok(WriteReport {
                written: 0,
                dropped: frames.len(),
            });
        }
        let writer = self.writer.as_mut().ok_or("WAV sink closed")?;
        self.epoch = epoch;
        for &value in frames {
            writer.write_sample(value)?;
        }
        Ok(WriteReport {
            written: frames.len(),
            dropped: 0,
        })
    }

    fn invalidate(&mut self, epoch: u64) {
        self.epoch = self.epoch.max(epoch);
    }

    fn finish(&mut self) -> Result<()> {
        if let Some(writer) = self.writer.take() {
            writer.finalize()?;
        }
        Ok(())
    }
}
