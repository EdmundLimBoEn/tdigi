use super::{
    DecoderOptions, DirectMode,
    output::{Console, diagnostic},
};
use clap::{Args, ValueEnum};
use hound::{SampleFormat, WavReader};
use std::{
    fs::File,
    io::{self, BufReader, Read, Seek},
    path::{Path, PathBuf},
};
use tdigi_core::{
    Cancel, Cancelled, Result, Session,
    radio::{
        CentreProvenance,
        audio::AudioDecodeSource,
        interfaces::{AudioBlock, AudioSource},
    },
    source::validate_rate,
};
use time::{Duration, OffsetDateTime, UtcOffset, format_description::well_known::Rfc3339};

#[derive(Args)]
pub(super) struct ReplayWav {
    /// Mono 16-bit PCM or 32-bit float WAV file
    #[arg(long, value_name = "FILE")]
    pub(super) wav: PathBuf,
    // Session includes the full 3,500 Hz USB passband when computing the upper RF edge.
    /// USB dial frequency in Hz when the audio was recorded
    #[arg(long, value_parser = clap::value_parser!(i64).range(1..=i64::MAX - 3500))]
    pub(super) dial_hz: i64,
    /// Time of the first sample in RFC 3339 format with a time zone
    #[arg(long)]
    pub(super) start_utc: String,
    /// Decode one mode at the recorded dial
    #[arg(long, value_enum, ignore_case = true)]
    mode: WavMode,
    #[command(flatten)]
    pub(super) decoder: DecoderOptions,
}

#[derive(Clone, Copy, ValueEnum)]
enum WavMode {
    Ft8,
    Ft4,
    Sstv,
}

impl ReplayWav {
    pub(super) fn slice(&self) -> tdigi_core::config::Slice {
        match self.mode {
            WavMode::Ft8 => DirectMode::Ft8,
            WavMode::Ft4 => DirectMode::Ft4,
            WavMode::Sstv => DirectMode::Sstv,
        }
        .slice(0)
    }

    pub(super) fn session(
        &self,
        console: &Console,
        cancel: &Cancel,
        slice: tdigi_core::config::Slice,
    ) -> Result<Session> {
        let mode = slice.mode;
        if self.decoder.disable_modes.iter().any(|m| m.matches(mode)) {
            return Err(tdigi_core::config::NoEnabledSlices.into());
        }
        let start = OffsetDateTime::parse(&self.start_utc, &Rfc3339)
            .map_err(|_| "Use an RFC 3339 timestamp with a time zone for --start-utc")?
            .checked_to_offset(UtcOffset::UTC)
            .filter(|utc| (0..=9999).contains(&utc.year()))
            .ok_or("The WAV start time is outside the UTC range")?;
        let mut audio = WavAudio::open(&self.wav, cancel)?;
        let rate = audio.rate_hz();
        let nanos = (u64::from(audio.reader.duration()) * 1_000_000_000).div_ceil(u64::from(rate));
        start
            .checked_add(Duration::nanoseconds(i64::try_from(nanos)?))
            .filter(|end| end.year() <= 9999)
            .ok_or("The WAV recording extends beyond the UTC range")?;
        // A partial slot can end between two 12 kHz frames. Discard it at
        // the recording rate so rounding cannot shorten the final full slot.
        let origin = start.unix_timestamp_nanos();
        let delay = if mode.period_nanos() == 0 {
            0
        } else {
            (-origin).rem_euclid(mode.period_nanos())
        };
        let frames = u128::try_from(delay)? * u128::from(rate);
        audio.skip = usize::try_from(frames.div_ceil(1_000_000_000))?;
        let first_slot = OffsetDateTime::from_unix_timestamp_nanos(origin + delay)
            .map_err(|_| "The WAV recording extends beyond the UTC range")?;
        let source = AudioDecodeSource::new(
            Box::new(audio),
            self.dial_hz,
            first_slot,
            CentreProvenance::Verified,
            false,
        )?;
        if self.decoder.receiver_status {
            let receiver = super::receiver_status::Receiver::recording();
            let _ = console.diagnostics(|out| receiver.opened(out, &source));
        }
        diagnostic!(
            console,
            "WAV: rate={rate} Hz dial={} Hz mode={mode}",
            self.dial_hz
        );
        if cancel.is_cancelled() {
            return Err(Cancelled.into());
        }
        Session::new_multi_cancellable(
            Box::new(source),
            &[slice],
            self.decoder.jt9(),
            self.decoder.depth.unwrap_or_default(),
            cancel,
        )
    }
}

type AudioStream<R> = io::Chain<io::Cursor<Vec<u8>>, R>;

// Hound 3.5 stops at the first data chunk and skips odd-length metadata
// without its RIFF pad byte. Check the entire layout, then give it just the
// format and data headers followed by the original sample stream.
fn wave_reader<R: Read + Seek>(
    mut input: R,
    len: u64,
    cancel: &Cancel,
) -> Result<WavReader<AudioStream<R>>> {
    let mut header = vec![0; 12];
    input.read_exact(&mut header).map_err(wav_error)?;
    if hound::read_wave_header(&mut header.as_slice()).map_err(wav_error)? != len {
        return Err("WAV file length does not match its header".into());
    }

    let mut offset = 12;
    let mut audio = None;
    const BAD_LAYOUT: &str =
        "Use a WAV file with one format chunk followed by one audio data chunk";
    while offset < len {
        if cancel.is_cancelled() {
            return Err(Cancelled.into());
        }
        let mut chunk = [0; 8];
        input.read_exact(&mut chunk).map_err(wav_error)?;
        let size = u32::from_le_bytes(chunk[4..].try_into()?);
        let start = offset + 8;
        offset = start + u64::from(size) + u64::from(size & 1);
        if offset > len {
            return Err("WAV file length does not match its header".into());
        }
        match &chunk[..4] {
            b"fmt " if header.len() == 12 && matches!(size, 16 | 18 | 40) => {
                header.extend(chunk);
                header.resize(20 + size as usize, 0);
                input.read_exact(&mut header[20..]).map_err(wav_error)?;
            }
            b"fmt " => return Err(BAD_LAYOUT.into()),
            id => {
                if id == b"data" {
                    if header.len() == 12 || audio.is_some() {
                        return Err(BAD_LAYOUT.into());
                    }
                    header.extend(chunk);
                    audio = Some((start, size));
                }
                input.seek(io::SeekFrom::Start(offset)).map_err(wav_error)?;
            }
        }
    }
    let (start, size) = audio.ok_or(BAD_LAYOUT)?;
    input.seek(io::SeekFrom::Start(start)).map_err(wav_error)?;
    let riff_size = u32::try_from(header.len() - 8)? + size;
    header[4..8].copy_from_slice(&riff_size.to_le_bytes());
    // Hound reports valid bits for extensible WAV. Check the physical frame
    // width and container bits too, before interpreting the sample bytes.
    let format = &header[20..];
    let frame_bytes = u16::from_le_bytes(format[12..14].try_into()?);
    let container_bits = u16::from_le_bytes(format[14..16].try_into()?);
    let reader = WavReader::new(io::Cursor::new(header).chain(input)).map_err(wav_error)?;
    let spec = reader.spec();
    if spec.channels != 1
        || container_bits != spec.bits_per_sample
        || frame_bytes != container_bits / 8
        || !matches!(
            (spec.sample_format, spec.bits_per_sample),
            (SampleFormat::Int, 16) | (SampleFormat::Float, 32)
        )
    {
        return Err("Use a mono 16-bit PCM or 32-bit float WAV file".into());
    }
    Ok(reader)
}

struct WavAudio {
    reader: WavReader<AudioStream<BufReader<File>>>,
    next_index: u64,
    skip: usize,
    error: Option<String>,
}

impl WavAudio {
    fn open(path: &Path, cancel: &Cancel) -> Result<Self> {
        if cancel.is_cancelled() {
            return Err(Cancelled.into());
        }
        let (file, metadata) = tdigi_core::regular_file::open(path, "file").map_err(wav_error)?;
        let reader = wave_reader(BufReader::new(file), metadata.len(), cancel)?;
        let spec = reader.spec();
        validate_rate(spec.sample_rate).map_err(
            |_| "Use a WAV sample rate between 12000 and 3200000 Hz in multiples of 50 Hz",
        )?;
        if reader.duration() == 0 {
            return Err("The WAV file contains no samples".into());
        }
        Ok(Self {
            reader,
            next_index: 0,
            skip: 0,
            error: None,
        })
    }
}

fn wav_error(error: impl std::fmt::Display) -> String {
    format!("Could not read WAV file ({error})")
}

// Preserve every valid frame before an error, even if they share a read.
fn read_chunk(
    samples: impl Iterator<Item = hound::Result<f32>>,
    error: &mut Option<String>,
) -> Vec<f32> {
    const BLOCK: usize = 8192;
    let mut block = Vec::with_capacity(BLOCK);
    for sample in samples.take(BLOCK) {
        match sample {
            Ok(value) if (-1.0..=1.0).contains(&value) => block.push(value),
            Ok(_) => {
                *error = Some("WAV samples must be finite and between -1 and 1".into());
                break;
            }
            Err(err) => {
                *error = Some(wav_error(err));
                break;
            }
        }
    }
    block
}

impl AudioSource for WavAudio {
    fn rate_hz(&self) -> u32 {
        self.reader.spec().sample_rate
    }

    fn read_audio(&mut self, cancel: &Cancel) -> Result<Option<AudioBlock>> {
        let samples = loop {
            if cancel.is_cancelled() {
                return Ok(None);
            }
            if let Some(error) = &self.error {
                return Err(error.clone().into());
            }
            let mut samples = match self.reader.spec().sample_format {
                SampleFormat::Int => read_chunk(
                    self.reader
                        .samples::<i16>()
                        .map(|s| s.map(|v| f32::from(v) / 32768.0)),
                    &mut self.error,
                ),
                SampleFormat::Float => read_chunk(self.reader.samples::<f32>(), &mut self.error),
            };
            if cancel.is_cancelled() || (samples.is_empty() && self.error.is_none()) {
                return Ok(None);
            }
            let skip = self.skip.min(samples.len());
            self.skip -= skip;
            if skip < samples.len() {
                samples.drain(..skip);
                break samples;
            }
        };
        let first_index = self.next_index;
        self.next_index = first_index
            .checked_add(u64::try_from(samples.len())?)
            .ok_or("WAV sample count overflow")?;
        Ok(Some(AudioBlock {
            first_index,
            samples,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hound::{WavSpec, WavWriter};
    use std::fs;

    const PCM: WavSpec = WavSpec {
        channels: 1,
        sample_rate: 12_000,
        bits_per_sample: 16,
        sample_format: SampleFormat::Int,
    };

    #[test]
    fn streams_contiguous_blocks_and_honours_cancellation() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/ft4-first.wav");
        let cancel = Cancel::new();
        let mut audio = WavAudio::open(&path, &cancel).unwrap();
        let first = audio.read_audio(&cancel).unwrap().unwrap();
        let second = audio.read_audio(&cancel).unwrap().unwrap();
        assert_eq!(first.first_index, 0);
        assert_eq!(second.first_index, first.samples.len() as u64);
        cancel.cancel();
        assert!(audio.read_audio(&cancel).unwrap().is_none());
        assert!(matches!(WavAudio::open(&path, &cancel), Err(e) if e.is::<Cancelled>()));
    }

    #[test]
    fn skips_padded_metadata_without_moving_the_audio_or_accepting_extra_data() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("metadata.wav");
        let mut wav = WavWriter::create(&path, PCM).unwrap();
        for value in [i16::MIN, -32, i16::MAX] {
            wav.write_sample(value).unwrap();
        }
        wav.finalize().unwrap();
        let original = fs::read(&path).unwrap();
        let data = original.windows(4).position(|v| v == b"data").unwrap();
        let mut padded = original[..data].to_vec();
        padded.extend(b"JUNK\x03\0\0\0abc\0");
        padded.extend_from_slice(&original[data..]);
        padded.extend(b"LIST\x04\0\0\0INFO");
        let save = |bytes: &mut Vec<u8>| {
            let len = u32::try_from(bytes.len() - 8).unwrap();
            bytes[4..8].copy_from_slice(&len.to_le_bytes());
            fs::write(&path, bytes).unwrap();
        };
        save(&mut padded);
        let cancel = Cancel::new();
        let mut audio = WavAudio::open(&path, &cancel).unwrap();
        let block = audio.read_audio(&cancel).unwrap().unwrap();
        assert_eq!(block.first_index, 0);
        assert_eq!(block.samples, [-1.0, -1.0 / 1024.0, 32767.0 / 32768.0]);
        assert!(audio.read_audio(&cancel).unwrap().is_none());
        drop(audio);
        for suffix in [
            &original[data..],
            &original[12..data],
            b"JUNK\x03\0\0\0abc",
            b"LIST\xff\xff\xff\xff",
            b"data",
        ] {
            let mut bytes = original.clone();
            bytes.extend(suffix);
            save(&mut bytes);
            assert!(WavAudio::open(&path, &cancel).is_err(), "{suffix:?}");
        }
    }

    #[test]
    fn rejects_invalid_formats_rates_and_truncation() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("bad.wav");
        let cancel = Cancel::new();
        assert!(WavAudio::open(dir.path(), &cancel).is_err());
        fs::write(&path, b"this is not a WAV recording").unwrap();
        assert!(WavAudio::open(&path, &cancel).is_err());
        for (channels, bits_per_sample, sample_rate) in [
            (2, 16, 12_000),
            (1, 24, 12_000),
            (1, 32, 12_000),
            (1, 16, 8_000),
            (1, 16, 44_101),
            (1, 16, 3_200_050),
        ] {
            let spec = WavSpec {
                channels,
                bits_per_sample,
                sample_rate,
                ..PCM
            };
            let mut w = WavWriter::create(&path, spec).unwrap();
            for _ in 0..spec.channels {
                w.write_sample(0_i16).unwrap();
            }
            w.finalize().unwrap();
            assert!(WavAudio::open(&path, &cancel).is_err(), "{spec:?}");
        }
        WavWriter::create(&path, PCM).unwrap().finalize().unwrap();
        assert!(WavAudio::open(&path, &cancel).is_err());
        let mut bytes = include_bytes!("../tests/data/ft4-first.wav").to_vec();
        bytes.pop();
        fs::write(&path, &bytes).unwrap();
        assert!(WavAudio::open(&path, &cancel).is_err());
        let riff_size = u32::try_from(bytes.len() - 8).unwrap();
        bytes[4..8].copy_from_slice(&riff_size.to_le_bytes());
        fs::write(&path, bytes).unwrap();
        assert!(WavAudio::open(&path, &cancel).is_err());
    }

    #[test]
    fn extensible_valid_bits_must_fit_the_declared_sample_container() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("extensible.wav");
        let cancel = Cancel::new();
        for (format, bytes, bits) in [(1_u8, 2_u16, 16_u16), (3, 4, 32)] {
            let mut wav = b"RIFF\x40\0\0\0WAVEfmt \x28\0\0\0\xfe\xff\x01\0".to_vec();
            wav.extend(12_000_u32.to_le_bytes());
            wav.extend((12_000 * u32::from(bytes)).to_le_bytes());
            wav.extend(bytes.to_le_bytes());
            wav.extend(bits.to_le_bytes());
            wav.extend(22_u16.to_le_bytes());
            wav.extend(bits.to_le_bytes());
            wav.extend(4_u32.to_le_bytes());
            wav.extend([
                format, 0, 0, 0, 0, 0, 16, 0, 128, 0, 0, 170, 0, 56, 155, 113,
            ]);
            wav.extend(b"data\x04\0\0\0\0\0\0\0");
            fs::write(&path, &wav).unwrap();
            let mut audio = WavAudio::open(&path, &cancel).unwrap();
            assert_eq!(
                audio.read_audio(&cancel).unwrap().unwrap().samples,
                vec![0.0; 4 / usize::from(bytes)]
            );
            drop(audio);
            wav[34..36].copy_from_slice(&(bits / 2).to_le_bytes());
            fs::write(&path, wav).unwrap();
            assert!(WavAudio::open(&path, &cancel).is_err(), "{format}");
        }
    }

    #[test]
    fn wav_prefix_ends_at_the_first_bad_sample_even_during_a_skip() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tail.wav");
        let spec = WavSpec {
            bits_per_sample: 32,
            sample_format: SampleFormat::Float,
            ..PCM
        };
        let good = |i: usize| (i % 257) as f32 / 128.0 - 1.0;
        for (prefix, skip) in [
            (90_000, 0),
            (8193, 7),
            (8193, 8193),
            (8191, 8192),
            (8192, 0),
        ] {
            let mut w = WavWriter::create(&path, spec).unwrap();
            for i in 0..prefix {
                w.write_sample(good(i)).unwrap();
            }
            w.write_sample(1.01_f32).unwrap();
            w.write_sample(0.5_f32).unwrap();
            w.finalize().unwrap();

            let cancel = Cancel::new();
            let mut audio = WavAudio::open(&path, &cancel).unwrap();
            audio.skip = skip;
            let mut frames = 0;
            let error = loop {
                match audio.read_audio(&cancel) {
                    Ok(Some(block)) => {
                        assert_eq!(block.first_index, frames as u64);
                        assert!(!block.samples.is_empty());
                        for value in block.samples {
                            assert_eq!(value, good(skip + frames));
                            frames += 1;
                        }
                    }
                    Ok(None) => panic!("expected invalid sample at {prefix}"),
                    Err(error) => break error.to_string(),
                }
            };
            assert_eq!(frames, prefix.saturating_sub(skip));
            assert!(error.contains("between -1 and 1"));
            cancel.cancel();
            assert!(audio.read_audio(&cancel).unwrap().is_none());
            assert_eq!(
                audio.read_audio(&Cancel::new()).err().unwrap().to_string(),
                error
            );
        }
    }

    #[test]
    fn wav_prefix_keeps_complete_pcm_frames_after_a_file_shrinks() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("short.wav");
        let mut w = WavWriter::create(&path, PCM).unwrap();
        for i in 0..25_000_i16 {
            w.write_sample(i).unwrap();
        }
        w.finalize().unwrap();
        let cancel = Cancel::new();
        let mut audio = WavAudio::open(&path, &cancel).unwrap();
        let len = path.metadata().unwrap().len();
        // Leave one byte of the final sample in the file.
        File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_len(len - 1)
            .unwrap();
        let mut frames = 0;
        loop {
            match audio.read_audio(&cancel) {
                Ok(Some(block)) => {
                    assert_eq!(block.first_index, frames);
                    for value in block.samples {
                        assert_eq!(value, frames as f32 / 32768.0);
                        frames += 1;
                    }
                }
                Ok(None) => panic!("unexpected EOF"),
                Err(error) => {
                    assert!(error.to_string().contains("Could not read WAV file"));
                    break;
                }
            }
        }
        assert_eq!(frames, 24_999);
        assert!(audio.read_audio(&cancel).is_err());
    }

    #[test]
    fn rejects_nonfinite_and_oversized_float_samples() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("float.wav");
        let spec = WavSpec {
            bits_per_sample: 32,
            sample_format: SampleFormat::Float,
            ..PCM
        };
        let cancel = Cancel::new();
        for sample in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, f32::MAX, -1.01] {
            let mut w = WavWriter::create(&path, spec).unwrap();
            w.write_sample(sample).unwrap();
            w.finalize().unwrap();
            let mut audio = WavAudio::open(&path, &cancel).unwrap();
            assert!(audio.read_audio(&cancel).is_err(), "{sample}");
        }
    }
}
