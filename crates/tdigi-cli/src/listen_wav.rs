use super::FormatArg;
use clap::{Args, ValueEnum};
use std::{
    io::ErrorKind,
    path::{Path, PathBuf},
};
use tdigi_core::{
    Cancel, Cancelled, Result,
    listen::{AudioSink, Demodulator, ListenMode, VfoPlan, WavSink},
    source::{FileFormat, FileSource, IqSource, SourceInfo},
};
use tempfile::NamedTempFile;
use time::OffsetDateTime;

const AUDIO_RATE: u32 = 48_000;

#[derive(Args)]
pub struct Options {
    /// Raw interleaved IQ recording
    #[arg(long, value_name = "FILE")]
    iq: PathBuf,
    #[arg(long, value_enum)]
    format: FormatArg,
    /// IQ sample rate
    #[arg(long, value_name = "HZ")]
    rate: u32,
    /// Recorded RF center frequency
    #[arg(long, value_name = "HZ")]
    center: i64,
    /// Listening dial relative to the RF center
    #[arg(long, value_name = "SIGNED_HZ", allow_negative_numbers = true)]
    offset: i64,
    #[arg(long, value_enum)]
    mode: Mode,
    /// Lower filter edge relative to the dial, in Hz (requires --high-hz)
    #[arg(
        long,
        value_name = "SIGNED_HZ",
        allow_negative_numbers = true,
        requires = "high_hz"
    )]
    low_hz: Option<i32>,
    /// Upper filter edge relative to the dial, in Hz (requires --low-hz)
    #[arg(
        long,
        value_name = "SIGNED_HZ",
        allow_negative_numbers = true,
        requires = "low_hz"
    )]
    high_hz: Option<i32>,
    /// New WAV file to create without overwriting an existing path
    #[arg(long, value_name = "FILE")]
    output: PathBuf,
}

#[derive(Clone, Copy, ValueEnum)]
enum Mode {
    Am,
    Nfm,
    Wfm,
    Usb,
    Lsb,
    Cw,
}

impl Options {
    pub fn run(self) -> Result<()> {
        let cancel = Cancel::new();
        let interrupt = cancel.clone();
        ctrlc::set_handler(move || interrupt.cancel())?;

        match self.output.symlink_metadata() {
            Ok(_) => return Err("Output already exists. Choose a new WAV file.".into()),
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
        let format = match self.format {
            FormatArg::Cf32le => FileFormat::Cf32le,
            FormatArg::S16le => FileFormat::S16le,
        };
        let info = SourceInfo {
            rate_hz: self.rate,
            rf_center_hz: self.center,
            start_utc: OffsetDateTime::UNIX_EPOCH,
        };
        let mut source = FileSource::open(&self.iq, format, info)?;
        let mut remaining = output_frames(&source)?;
        let dial = self
            .center
            .checked_add(self.offset)
            .ok_or("listening frequency overflow")?;
        let mode = match self.mode {
            Mode::Am => ListenMode::Am,
            Mode::Nfm => ListenMode::Nfm,
            Mode::Wfm => ListenMode::Wfm,
            Mode::Usb => ListenMode::Usb,
            Mode::Lsb => ListenMode::Lsb,
            Mode::Cw => ListenMode::Cw,
        };
        let mut plan = VfoPlan::default_for_rate(dial, mode, self.rate);
        if let Some((low, high)) = self.low_hz.zip(self.high_hz) {
            if mode == ListenMode::Nfm && self.rate < 15_000 {
                return Err("NFM requires at least 15 kS/s".into());
            }
            plan.low_hz = low;
            plan.high_hz = high;
        }
        if plan.footprint()?.0 <= 0 {
            return Err("VFO passband outside usable RF span".into());
        }
        let mut dsp = Demodulator::new(self.rate, self.center, plan, AUDIO_RATE)?;
        let parent = self
            .output
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let temp = NamedTempFile::new_in(parent)?;
        let mut sink = WavSink::from_file(temp.as_file().try_clone()?, AUDIO_RATE)?;
        let mut read = 0_u64;
        while let Some(block) = source.read_block(&cancel)? {
            if block.first_index != read || block.samples.is_empty() {
                return Err("IQ samples are out of sequence.".into());
            }
            read = read
                .checked_add(block.samples.len() as u64)
                .filter(|&end| end <= source.sample_count())
                .ok_or("The IQ recording grew during export.")?;
            // Extreme finite values can overflow the FFT and power detector
            // before the listener's final output limiter.
            const MAX_IQ: f32 = (1_u64 << 40) as f32;
            if block
                .samples
                .iter()
                .any(|z| z.re.abs() > MAX_IQ || z.im.abs() > MAX_IQ)
            {
                return Err("IQ sample is out of range".into());
            }
            write_audio(&mut sink, &dsp.push(&block.samples)?, &mut remaining)?;
        }
        // FileSource also signals cancellation with end of input.
        check_export(&cancel)?;
        if read != source.sample_count() {
            return Err("IQ file ended earlier than expected".into());
        }
        write_audio(&mut sink, &dsp.finish()?, &mut remaining)?;
        if remaining != 0 {
            return Err("Incomplete WAV audio.".into());
        }
        sink.finish()?;
        temp.as_file().sync_all()?;
        source.check_length()?;
        check_export(&cancel)?;
        temp.persist_noclobber(self.output)?;
        Ok(())
    }
}

fn check_export(cancel: &Cancel) -> std::io::Result<()> {
    if cancel.is_cancelled() {
        // Stopping reception can succeed. An interrupted export has no output file.
        return Err(std::io::Error::new(ErrorKind::Interrupted, Cancelled));
    }
    Ok(())
}

fn output_frames(source: &FileSource) -> Result<u64> {
    let samples = source.sample_count();
    if samples == 0 {
        return Err("The IQ recording is empty.".into());
    }
    let frames = u128::from(samples) * u128::from(AUDIO_RATE) / u128::from(source.info().rate_hz);
    if frames == 0 {
        return Err("The IQ recording is too short for one audio frame.".into());
    }
    // Hound's 68-byte float WAV header contributes 60 bytes to the u32
    // RIFF size. The other eight bytes are the RIFF tag and size itself.
    if frames > u128::from((u32::MAX - 60) / 4) {
        return Err("The audio exceeds the WAV (RIFF) size limit.".into());
    }
    Ok(frames as u64)
}

fn write_audio(sink: &mut WavSink, frames: &[f32], remaining: &mut u64) -> Result<()> {
    *remaining = remaining
        .checked_sub(frames.len() as u64)
        .ok_or("Unexpected WAV audio length.")?;
    if frames.iter().any(|x| !x.is_finite()) {
        return Err("The audio contains a non-finite sample.".into());
    }
    let report = sink.write_mono(0, frames)?;
    if report.dropped != 0 || report.written != frames.len() {
        return Err("Incomplete WAV audio.".into());
    }
    Ok(())
}
