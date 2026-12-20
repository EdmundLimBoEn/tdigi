use crate::{
    Cancel, Cancelled, Result,
    radio::{CentreProvenance, RetuneOutcome, TuningCapability, TuningRange},
};
use num_complex::Complex32;
use std::{
    fs::File,
    io::{self, BufRead, BufReader, Read, Write},
    net::{TcpStream, ToSocketAddrs},
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};
use time::OffsetDateTime;

pub mod kiwi;
pub mod multi_kiwi;
#[cfg(feature = "soapy")]
pub mod soapy;

const BLOCK_SAMPLES: usize = 16_384;
const SOCKET_POLL: Duration = Duration::from_millis(200);
const SOCKET_IDLE: Duration = Duration::from_secs(5);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SourceInfo {
    pub rate_hz: u32,
    pub rf_center_hz: i64,
    pub start_utc: OffsetDateTime,
}

#[derive(Debug)]
pub struct IqBlock {
    pub first_index: u64,
    pub samples: Vec<Complex32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GapKind {
    Overflow,
    Corruption,
    Discontinuity,
}

#[derive(Debug)]
pub enum ReadOutcome {
    Block(IqBlock),
    /// A break in contiguous IQ. The count is present only when measured.
    Gap {
        kind: GapKind,
        missing_samples: Option<u64>,
    },
    End,
}

pub trait IqSource: Send {
    /// After a gap, the first good read updates start_utc to that block's origin.
    fn info(&self) -> SourceInfo;
    fn gain_db(&self) -> Option<f64> {
        None
    }
    fn read_block(&mut self, cancel: &Cancel) -> Result<Option<IqBlock>>;
    fn read_next(&mut self, cancel: &Cancel) -> Result<ReadOutcome> {
        Ok(match self.read_block(cancel)? {
            Some(block) => ReadOutcome::Block(block),
            None => ReadOutcome::End,
        })
    }
    fn is_live(&self) -> bool {
        false
    }
    /// Real-valued AF adapted for decoding has no independently tunable IQ span.
    fn is_audio(&self) -> bool {
        false
    }
    fn ptt_provider(&self) -> Option<Arc<dyn crate::radio::interfaces::PttProvider>> {
        None
    }
    fn tuning_capability(&self) -> TuningCapability {
        TuningCapability::Fixed
    }
    fn centre_provenance(&self) -> CentreProvenance {
        CentreProvenance::Verified
    }
    /// Only the capture owner may call this between reads. On success, the
    /// next retained block begins at index zero with a new UTC origin.
    fn set_rx_center(&mut self, _hz: i64, _cancel: &Cancel) -> Result<RetuneOutcome> {
        Err("fixed source: hardware retune unavailable".into())
    }
    fn set_interactive(&mut self, _interactive: bool) {}
}

fn take_first(first: &mut Option<IqBlock>, max_samples: usize) -> Option<IqBlock> {
    let mut block = first.take()?;
    if block.samples.len() > max_samples {
        let remainder = block.samples.split_off(max_samples);
        *first = Some(IqBlock {
            first_index: block.first_index + max_samples as u64,
            samples: remainder,
        });
    }
    Some(block)
}

fn block_samples(rate_hz: u32, interactive: bool) -> usize {
    if interactive {
        (rate_hz as usize * 8 / 1000).clamp(1, BLOCK_SAMPLES)
    } else {
        BLOCK_SAMPLES
    }
}

/// Limits the resampler allocation to manageable rational FFT sizes.
pub fn validate_rate(rate_hz: u32) -> Result<()> {
    if !(12_000..=3_200_000).contains(&rate_hz) || !rate_hz.is_multiple_of(50) {
        return Err(format!(
            "unsupported IQ rate {rate_hz}; use a multiple of 50 Hz between 12000 and 3200000"
        )
        .into());
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileFormat {
    Cf32le,
    S16le,
}

impl FileFormat {
    fn bytes_per_sample(self) -> usize {
        match self {
            Self::Cf32le => 8,
            Self::S16le => 4,
        }
    }

    fn decode(self, bytes: &[u8]) -> Result<Complex32> {
        let sample = match self {
            Self::Cf32le => Complex32::new(
                f32::from_le_bytes(bytes[..4].try_into()?),
                f32::from_le_bytes(bytes[4..].try_into()?),
            ),
            Self::S16le => Complex32::new(
                f32::from(i16::from_le_bytes(bytes[..2].try_into()?)) / 32768.0,
                f32::from(i16::from_le_bytes(bytes[2..].try_into()?)) / 32768.0,
            ),
        };
        if !sample.re.is_finite() || !sample.im.is_finite() {
            return Err("nonfinite IQ sample".into());
        }
        Ok(sample)
    }
}

pub struct FileSource {
    reader: BufReader<File>,
    info: SourceInfo,
    clock_limit: u64,
    format: FileFormat,
    next_index: u64,
    raw: Vec<u8>,
}

const REPLAY_CLOCK_ERROR: &str =
    "The recording exceeds the UTC date range. Check the start time and sample rate.";

pub(crate) fn replay_utc(start: OffsetDateTime) -> Result<OffsetDateTime> {
    // Decode output uses RFC 3339, which needs a four-digit UTC year.
    start
        .checked_to_offset(time::UtcOffset::UTC)
        .filter(|utc| (0..=9999).contains(&utc.year()))
        .ok_or_else(|| REPLAY_CLOCK_ERROR.into())
}

fn replay_sample_limit(info: SourceInfo) -> Result<u64> {
    let end =
        time::macros::datetime!(9999-12-31 23:59:59 UTC).unix_timestamp_nanos() + 1_000_000_000;
    let remaining = u128::try_from(end - info.start_utc.unix_timestamp_nanos())?;
    // Sample zero starts at the anchor. Count every sample starting before the exclusive end.
    let samples = (remaining * u128::from(info.rate_hz)).div_ceil(1_000_000_000);
    Ok(u64::try_from(samples)?)
}

impl FileSource {
    pub fn open(path: &Path, format: FileFormat, mut info: SourceInfo) -> Result<Self> {
        validate_rate(info.rate_hz)?;
        info.start_utc = replay_utc(info.start_utc)?;
        if info.rf_center_hz <= 0 {
            return Err("RF center must be positive".into());
        }
        if !std::fs::metadata(path)?.is_file() {
            return Err(format!("not a regular IQ file: {}", path.display()).into());
        }
        let file = File::open(path)?;
        let metadata = file.metadata()?;
        if !metadata.is_file() {
            return Err(format!("not a regular IQ file: {}", path.display()).into());
        }
        if !metadata
            .len()
            .is_multiple_of(format.bytes_per_sample() as u64)
        {
            return Err("trailing partial IQ sample".into());
        }
        let clock_limit = replay_sample_limit(info)?;
        if metadata.len() / format.bytes_per_sample() as u64 > clock_limit {
            return Err(REPLAY_CLOCK_ERROR.into());
        }
        Ok(Self {
            reader: BufReader::new(file),
            info,
            clock_limit,
            format,
            next_index: 0,
            raw: vec![0; BLOCK_SAMPLES * format.bytes_per_sample()],
        })
    }
}

impl IqSource for FileSource {
    fn set_interactive(&mut self, interactive: bool) {
        self.raw.resize(
            block_samples(self.info.rate_hz, interactive) * self.format.bytes_per_sample(),
            0,
        );
    }

    fn info(&self) -> SourceInfo {
        self.info
    }

    fn read_block(&mut self, cancel: &Cancel) -> Result<Option<IqBlock>> {
        // A growing file can cross the UTC boundary in the middle of a block.
        // Keep the valid prefix and leave any excess buffered for the next read.
        let remaining = self.clock_limit - self.next_index;
        if remaining == 0 {
            if !cancel.is_cancelled() && !self.reader.fill_buf()?.is_empty() {
                return Err(REPLAY_CLOCK_ERROR.into());
            }
            return Ok(None);
        }
        let available = remaining.saturating_mul(self.format.bytes_per_sample() as u64);
        let len = available.min(self.raw.len() as u64) as usize;
        let buffer = &mut self.raw[..len];
        let Some(count) = fill_block(&mut self.reader, buffer, cancel, None)? else {
            return Ok(None);
        };
        if count == 0 {
            return Ok(None);
        }
        let bytes_per_sample = self.format.bytes_per_sample();
        if !count.is_multiple_of(bytes_per_sample) {
            return Err("trailing partial IQ sample".into());
        }
        let samples = self.raw[..count]
            .chunks_exact(bytes_per_sample)
            .map(|bytes| self.format.decode(bytes))
            .collect::<Result<Vec<_>>>()?;
        make_block(&mut self.next_index, samples).map(Some)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReceiverProfile {
    Tuner,
    DirectQ,
    /// External upconverter with known positive LO.
    Converter,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gain {
    Auto,
    /// Tuner gain in tenths of a dB.
    Manual(i32),
}

#[derive(Clone, Debug)]
pub struct RtlConfig {
    pub endpoint: String,
    pub rate_hz: u32,
    pub rf_center_hz: i64,
    pub profile: ReceiverProfile,
    pub converter_offset_hz: i64,
    pub gain: Gain,
    pub invert: bool,
    pub bias_tee: bool,
    pub ppm: i32,
    /// For deterministic tests; production callers use the receipt-time estimate.
    pub origin_override: Option<OffsetDateTime>,
}

impl RtlConfig {
    pub fn validate(&self) -> Result<()> {
        validate_rate(self.rate_hz)?;
        if !(225_001..=300_000).contains(&self.rate_hz)
            && !(900_001..=3_200_000).contains(&self.rate_hz)
        {
            return Err("rtl_tcp rate must be in 225001..=300000 or 900001..=3200000 Hz".into());
        }
        if self.rf_center_hz <= 0 {
            return Err("RF center must be positive".into());
        }
        match self.profile {
            ReceiverProfile::Converter if self.converter_offset_hz <= 0 => {
                return Err("converter profile requires a known positive LO".into());
            }
            ReceiverProfile::Tuner | ReceiverProfile::DirectQ if self.converter_offset_hz != 0 => {
                return Err("converter offset requires converter profile".into());
            }
            _ => {}
        }
        if self.invert && self.profile != ReceiverProfile::Converter {
            return Err("IQ inversion requires converter profile".into());
        }
        if self.profile == ReceiverProfile::DirectQ && self.gain != Gain::Auto {
            return Err("direct-Q bypasses tuner gain; specify auto gain".into());
        }
        if !self.endpoint.rsplit_once(':').is_some_and(|(host, port)| {
            !host.is_empty() && port.parse::<u16>().is_ok_and(|p| p != 0)
        }) {
            return Err("rtl_tcp endpoint must contain a host and nonzero port".into());
        }
        self.tuner_hz()?;
        Ok(())
    }

    pub fn tuner_hz(&self) -> Result<u32> {
        let hz = self
            .rf_center_hz
            .checked_add(self.converter_offset_hz)
            .ok_or("tuner frequency overflow")?;
        u32::try_from(hz).map_err(|_| "tuner frequency outside rtl_tcp u32 range".into())
    }
}

pub struct RtlSource {
    stream: TcpStream,
    info: SourceInfo,
    next_index: u64,
    raw: Vec<u8>,
    first: Option<IqBlock>,
    invert: bool,
    config: RtlConfig,
    valid: bool,
    interactive: bool,
}

impl RtlSource {
    pub fn connect(config: RtlConfig, cancel: &Cancel) -> Result<Self> {
        Self::connect_with_block_size(config, cancel, false)
    }

    fn connect_with_block_size(
        config: RtlConfig,
        cancel: &Cancel,
        interactive: bool,
    ) -> Result<Self> {
        config.validate()?;
        if cancel.is_cancelled() {
            return Err(Cancelled.into());
        }
        let mut stream = connect_endpoint(&config.endpoint, cancel)?;
        stream.set_read_timeout(Some(SOCKET_POLL))?;
        stream.set_write_timeout(Some(SOCKET_IDLE))?;

        let mut header = [0; 12];
        require_block(&mut stream, &mut header, cancel, "rtl_tcp header")?;
        if &header[..4] != b"RTL0" {
            return Err("bad rtl_tcp header magic (expected RTL0)".into());
        }
        // Tuner type and gain count are advisory only; neither identifies the HF hardware path.

        let direct_q = config.profile == ReceiverProfile::DirectQ;
        receiver_command(&mut stream, 0x09, if direct_q { 2 } else { 0 })?;
        receiver_command(&mut stream, 0x02, config.rate_hz)?;
        receiver_command(&mut stream, 0x01, config.tuner_hz()?)?;
        if !direct_q {
            match config.gain {
                Gain::Auto => receiver_command(&mut stream, 0x03, 0)?,
                Gain::Manual(tenths_db) => {
                    receiver_command(&mut stream, 0x03, 1)?;
                    receiver_command(&mut stream, 0x04, tenths_db as u32)?;
                }
            }
        }

        receiver_command(&mut stream, 0x05, config.ppm as u32)?;
        receiver_command(&mut stream, 0x0e, u32::from(config.bias_tee))?;

        // Discard one second of configured-rate samples as a settling heuristic.
        let mut raw = vec![0; block_samples(config.rate_hz, interactive) * 2];
        let mut remaining = config.rate_hz as usize * 2;
        while remaining > 0 {
            let count = remaining.min(raw.len());
            require_block(&mut stream, &mut raw[..count], cancel, "startup IQ")?;
            remaining -= count;
        }

        let mut next_index = 0;
        let first = match read_tcp_block(
            &mut stream,
            &mut raw,
            &mut next_index,
            config.invert,
            cancel,
        )? {
            Some(first) => first,
            None if cancel.is_cancelled() => return Err(Cancelled.into()),
            None => return Err("rtl_tcp ended before first retained samples".into()),
        };
        let start_utc = config.origin_override.unwrap_or_else(|| {
            // The transport provides no acquisition timestamps. Estimate once, then use the sample clock.
            OffsetDateTime::now_utc()
                - time::Duration::nanoseconds(
                    (first.samples.len() as i64 * 1_000_000_000) / i64::from(config.rate_hz),
                )
        });
        Ok(Self {
            stream,
            info: SourceInfo {
                rate_hz: config.rate_hz,
                rf_center_hz: config.rf_center_hz,
                start_utc,
            },
            next_index,
            raw,
            first: Some(first),
            invert: config.invert,
            config,
            valid: true,
            interactive,
        })
    }
}

impl IqSource for RtlSource {
    fn tuning_capability(&self) -> TuningCapability {
        TuningCapability::RequestedOnly(vec![TuningRange {
            minimum_hz: 1,
            maximum_hz: i64::from(u32::MAX) - self.config.converter_offset_hz,
            step_hz: 0,
        }])
    }
    fn centre_provenance(&self) -> CentreProvenance {
        CentreProvenance::Requested
    }
    fn set_interactive(&mut self, interactive: bool) {
        self.interactive = interactive;
        self.raw
            .resize(block_samples(self.info.rate_hz, interactive) * 2, 0);
    }
    fn set_rx_center(&mut self, hz: i64, cancel: &Cancel) -> Result<RetuneOutcome> {
        let mut config = self.config.clone();
        config.rf_center_hz = hz;
        // A retune is not part of the startup fixture's old UTC segment.
        config.origin_override = None;
        config.validate()?;
        if cancel.is_cancelled() {
            return Err(Cancelled.into());
        }
        self.valid = false;
        self.first = None;
        // Reconnect to abandon the queued TCP bytes and reapply the complete
        // receive configuration. Stock rtl_tcp offers no command ack or IQ
        // epoch, so even a fresh connection + discard is only a request.
        self.stream.shutdown(std::net::Shutdown::Both)?;
        let source = Self::connect_with_block_size(config, cancel, self.interactive)?;
        let outcome = RetuneOutcome {
            info: source.info(),
            provenance: CentreProvenance::Requested,
            discarded_samples: u64::from(source.info().rate_hz),
        };
        *self = source;
        Ok(outcome)
    }

    fn info(&self) -> SourceInfo {
        self.info
    }

    fn read_block(&mut self, cancel: &Cancel) -> Result<Option<IqBlock>> {
        if cancel.is_cancelled() {
            return Ok(None);
        }
        if !self.valid {
            return Err("RTL RX centre transition failed; reopen receiver".into());
        }
        if let Some(first) = take_first(
            &mut self.first,
            block_samples(self.info.rate_hz, self.interactive),
        ) {
            return Ok(Some(first));
        }
        read_tcp_block(
            &mut self.stream,
            &mut self.raw,
            &mut self.next_index,
            self.invert,
            cancel,
        )
    }

    fn is_live(&self) -> bool {
        true
    }
}

fn connect_endpoint(endpoint: &str, cancel: &Cancel) -> Result<TcpStream> {
    let mut last_error = None;
    for address in endpoint.to_socket_addrs()? {
        if cancel.is_cancelled() {
            return Err(Cancelled.into());
        }
        match TcpStream::connect_timeout(&address, SOCKET_IDLE) {
            Ok(stream) => return Ok(stream),
            Err(error) => last_error = Some(error),
        }
    }
    if cancel.is_cancelled() {
        return Err(Cancelled.into());
    }
    Err(format!(
        "could not connect to rtl_tcp {endpoint}: {}",
        last_error.map_or("no resolved address".to_string(), |error| error.to_string())
    )
    .into())
}

// This is private and only called with the enumerated receive configuration commands above.
fn receiver_command(stream: &mut TcpStream, command: u8, value: u32) -> Result<()> {
    let mut bytes = [0; 5];
    bytes[0] = command;
    bytes[1..].copy_from_slice(&value.to_be_bytes());
    stream.write_all(&bytes)?;
    Ok(())
}

fn read_tcp_block(
    stream: &mut TcpStream,
    raw: &mut [u8],
    next_index: &mut u64,
    invert: bool,
    cancel: &Cancel,
) -> Result<Option<IqBlock>> {
    let Some(count) = fill_block(stream, raw, cancel, Some(SOCKET_IDLE))? else {
        return Ok(None);
    };
    if count == 0 {
        return Ok(None);
    }
    if !count.is_multiple_of(2) {
        return Err("rtl_tcp ended with incomplete IQ pair".into());
    }
    let q_sign = if invert { -1.0 } else { 1.0 };
    let samples = raw[..count]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| {
            Complex32::new(
                (f32::from(pair[0]) - 127.5) / 127.5,
                q_sign * (f32::from(pair[1]) - 127.5) / 127.5,
            )
        })
        .collect();
    make_block(next_index, samples).map(Some)
}

fn make_block(next_index: &mut u64, samples: Vec<Complex32>) -> Result<IqBlock> {
    let first_index = *next_index;
    *next_index = first_index
        .checked_add(samples.len() as u64)
        .ok_or("IQ sample index overflow")?;
    Ok(IqBlock {
        first_index,
        samples,
    })
}

fn require_block(
    stream: &mut TcpStream,
    buffer: &mut [u8],
    cancel: &Cancel,
    label: &str,
) -> Result<()> {
    match fill_block(stream, buffer, cancel, Some(SOCKET_IDLE))? {
        Some(count) if count == buffer.len() => Ok(()),
        Some(_) => Err(format!("rtl_tcp closed during {label}").into()),
        None => Err(Cancelled.into()),
    }
}

/// Accumulate fragments across arbitrary read boundaries. Since callers supply complete
/// samples' worth of capacity, only EOF can leave a partial final sample.
fn fill_block(
    reader: &mut impl Read,
    buffer: &mut [u8],
    cancel: &Cancel,
    idle_timeout: Option<Duration>,
) -> Result<Option<usize>> {
    let mut filled = 0;
    let mut last_progress = Instant::now();
    while filled < buffer.len() {
        if cancel.is_cancelled() {
            return Ok(None);
        }
        let read = reader.read(&mut buffer[filled..]);
        // An operator stop that raced a receiver EOF or error is still a stop.
        if !matches!(read, Ok(count) if count > 0) && cancel.is_cancelled() {
            return Ok(None);
        }
        match read {
            Ok(0) => break,
            Ok(count) => {
                filled += count;
                last_progress = Instant::now();
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
                ) && idle_timeout.is_some() =>
            {
                if cancel.is_cancelled() {
                    return Ok(None);
                }
                if idle_timeout.is_some_and(|timeout| last_progress.elapsed() >= timeout) {
                    return Err("rtl_tcp read timed out without sample progress".into());
                }
            }
            Err(error) => return Err(error.into()),
        }
    }
    Ok(Some(filled))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{net::TcpListener, thread};
    use time::macros::datetime;

    fn info() -> SourceInfo {
        SourceInfo {
            rate_hz: 240_000,
            rf_center_hz: 14_050_000,
            start_utc: datetime!(2026-12-04 12:00 UTC),
        }
    }

    fn write_file(bytes: &[u8]) -> tempfile::NamedTempFile {
        let mut file = tempfile::NamedTempFile::new().unwrap();
        file.write_all(bytes).unwrap();
        file.flush().unwrap();
        file
    }

    #[test]
    fn file_formats_and_eof() {
        let cancel = Cancel::default();
        for (format, bytes, expected) in [
            (
                FileFormat::Cf32le,
                [0.25_f32.to_le_bytes(), (-0.5_f32).to_le_bytes()].concat(),
                Complex32::new(0.25, -0.5),
            ),
            (
                FileFormat::S16le,
                [i16::MAX.to_le_bytes(), i16::MIN.to_le_bytes()].concat(),
                Complex32::new(32767.0 / 32768.0, -1.0),
            ),
        ] {
            let file = write_file(&bytes);
            let mut source = FileSource::open(file.path(), format, info()).unwrap();
            let block = source.read_block(&cancel).unwrap().unwrap();
            assert_eq!(block.first_index, 0);
            assert_eq!(block.samples, vec![expected]);
            assert!(source.read_block(&cancel).unwrap().is_none());
        }
    }

    #[test]
    fn rejects_invalid_file_and_input_rate() {
        let file = write_file(&[0, 1, 2]);
        assert!(FileSource::open(file.path(), FileFormat::Cf32le, info()).is_err());
        let file = write_file(&[f32::NAN.to_le_bytes(), 0_f32.to_le_bytes()].concat());
        let mut source = FileSource::open(file.path(), FileFormat::Cf32le, info()).unwrap();
        assert!(source.read_block(&Cancel::default()).is_err());
        for rate in [0, 11_950, 240_001, 3_200_050, u32::MAX] {
            assert!(validate_rate(rate).is_err());
        }
        assert!(validate_rate(240_000).is_ok());
        assert!(validate_rate(2_048_000).is_ok());
    }

    #[test]
    fn replay_clock_checks_the_last_sample_and_files_that_grow() {
        let info = SourceInfo {
            rate_hz: 12_000,
            start_utc: datetime!(9999-12-31 23:59:59 UTC),
            ..info()
        };
        for (format, bytes) in [(FileFormat::S16le, 4), (FileFormat::Cf32le, 8)] {
            let file = write_file(&vec![0; 12_000 * bytes]);
            let mut source = FileSource::open(file.path(), format, info).unwrap();
            let block = source.read_block(&Cancel::default()).unwrap().unwrap();
            assert_eq!(block.samples.len(), 12_000);
            file.as_file().set_len((12_001 * bytes) as u64).unwrap();
            assert!(FileSource::open(file.path(), format, info).is_err());
            assert!(source.read_block(&Cancel::default()).is_err());
        }
    }

    #[test]
    fn replay_clock_growth_keeps_the_last_in_range_samples_before_the_error() {
        for (format, width) in [(FileFormat::S16le, 4), (FileFormat::Cf32le, 8)] {
            for (rate_hz, start_utc, length) in [
                (12_000, datetime!(9999-12-31 23:59:45 UTC), 180_000),
                (12_050, datetime!(9999-12-31 23:59:59.5 UTC), 6_025),
                (3_200_000, datetime!(9999-12-31 23:59:59.999999687 UTC), 2),
                (3_200_000, datetime!(9999-12-31 23:59:59.999999688 UTC), 1),
            ] {
                let info = SourceInfo {
                    rate_hz,
                    start_utc,
                    ..info()
                };
                let file = write_file(&vec![0; length * width]);
                let mut source = FileSource::open(file.path(), format, info).unwrap();
                let cancel = Cancel::new();
                let mut received = 0;
                if length > BLOCK_SAMPLES {
                    let first = source.read_block(&cancel).unwrap().unwrap();
                    assert_eq!(first.first_index, 0);
                    received += first.samples.len();
                }
                file.as_file()
                    .set_len(((length + 1) * width) as u64)
                    .unwrap();
                assert!(FileSource::open(file.path(), format, info).is_err());
                while received < length {
                    let block = source.read_block(&cancel).unwrap().unwrap();
                    assert_eq!(block.first_index, received as u64);
                    assert!(!block.samples.is_empty());
                    received += block.samples.len();
                }
                assert_eq!(received, length);
                for interactive in [false, true] {
                    source.set_interactive(interactive);
                    let err = source.read_block(&cancel).unwrap_err();
                    assert!(err.to_string().contains("UTC date range"));
                }
                cancel.cancel();
                assert!(source.read_block(&cancel).unwrap().is_none());
            }
        }
    }

    #[test]
    fn replay_clock_uses_utc_before_advancing_the_recording() {
        let file = write_file(&vec![0; 24_000 * 4]);
        let mut info = SourceInfo {
            rate_hz: 12_000,
            start_utc: datetime!(9999-12-31 23:59:59 +08:00),
            ..info()
        };
        let source = FileSource::open(file.path(), FileFormat::S16le, info).unwrap();
        assert_eq!(source.info().start_utc.offset(), time::UtcOffset::UTC);
        assert_eq!(source.info().start_utc, datetime!(9999-12-31 15:59:59 UTC));
        info.start_utc = datetime!(9999-12-31 23:59:59 -08:00);
        assert!(FileSource::open(file.path(), FileFormat::S16le, info).is_err());
        info.start_utc = datetime!(0000-01-01 00:00 +01:00);
        assert!(FileSource::open(file.path(), FileFormat::S16le, info).is_err());
        info.start_utc = datetime!(0000-01-01 01:00 +01:00);
        assert!(FileSource::open(file.path(), FileFormat::S16le, info).is_ok());
    }

    #[test]
    fn preserves_index_across_blocks_and_checks_cancel() {
        let file = write_file(&vec![0; (BLOCK_SAMPLES + 1) * 4]);
        let mut source = FileSource::open(file.path(), FileFormat::S16le, info()).unwrap();
        let cancel = Cancel::default();
        let first = source.read_block(&cancel).unwrap().unwrap();
        assert_eq!(first.first_index, 0);
        assert_eq!(first.samples.len(), BLOCK_SAMPLES);
        let second = source.read_block(&cancel).unwrap().unwrap();
        assert_eq!(second.first_index, BLOCK_SAMPLES as u64);
        assert_eq!(second.samples.len(), 1);
        cancel.cancel();
        assert!(source.read_block(&cancel).unwrap().is_none());
    }

    #[test]
    fn idle_timeout_and_cancellation() {
        struct Idle(Option<Cancel>);
        impl Read for Idle {
            fn read(&mut self, _buf: &mut [u8]) -> io::Result<usize> {
                if let Some(cancel) = &self.0 {
                    cancel.cancel();
                }
                Err(io::ErrorKind::WouldBlock.into())
            }
        }
        let cancel = Cancel::default();
        assert!(fill_block(&mut Idle(None), &mut [0; 2], &cancel, Some(Duration::ZERO)).is_err());
        let cancelled = fill_block(
            &mut Idle(Some(cancel.clone())),
            &mut [0; 2],
            &cancel,
            Some(SOCKET_IDLE),
        )
        .unwrap();
        assert!(cancelled.is_none());
    }

    #[test]
    fn cancellation_wins_over_eof_and_errors() {
        struct CancelThen(Cancel, Option<io::ErrorKind>);
        impl Read for CancelThen {
            fn read(&mut self, _buf: &mut [u8]) -> io::Result<usize> {
                self.0.cancel();
                match self.1 {
                    Some(kind) => Err(kind.into()),
                    None => Ok(0),
                }
            }
        }
        for outcome in [None, Some(io::ErrorKind::ConnectionReset)] {
            let cancel = Cancel::default();
            let mut reader = CancelThen(cancel.clone(), outcome);
            let result = fill_block(&mut reader, &mut [0; 2], &cancel, Some(SOCKET_IDLE));
            assert!(result.unwrap().is_none(), "{outcome:?}");
        }
        let mut eof: &[u8] = &[];
        let uncancelled = fill_block(&mut eof, &mut [0; 2], &Cancel::default(), None);
        assert_eq!(uncancelled.unwrap(), Some(0));
    }

    fn config(listener: &TcpListener, profile: ReceiverProfile) -> RtlConfig {
        RtlConfig {
            endpoint: listener.local_addr().unwrap().to_string(),
            // A small supported rate keeps startup test traffic small.
            rate_hz: 240_000,
            rf_center_hz: 14_050_000,
            profile,
            converter_offset_hz: 0,
            gain: Gain::Auto,
            invert: false,
            bias_tee: false,
            ppm: 0,
            origin_override: Some(info().start_utc),
        }
    }

    #[test]
    fn rtl_tcp_fragmentation_and_receiver_profiles() {
        for (profile, invert) in [
            (ReceiverProfile::Tuner, false),
            (ReceiverProfile::DirectQ, false),
            (ReceiverProfile::Converter, false),
            (ReceiverProfile::Converter, true),
        ] {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let mut config = config(&listener, profile);
            if profile == ReceiverProfile::Converter {
                config.converter_offset_hz = 125_000_000;
                config.gain = Gain::Manual(197);
                config.invert = invert;
                config.bias_tee = invert;
                config.ppm = if invert { -13 } else { 13 };
            }
            let mut commands = match profile {
                ReceiverProfile::Tuner => vec![(9, 0), (2, 240_000), (1, 14_050_000), (3, 0)],
                ReceiverProfile::DirectQ => vec![(9, 2), (2, 240_000), (1, 14_050_000)],
                ReceiverProfile::Converter => {
                    vec![(9, 0), (2, 240_000), (1, 139_050_000), (3, 1), (4, 197)]
                }
            };
            commands.extend([
                (0x05, config.ppm as u32),
                (0x0e, u32::from(config.bias_tee)),
            ]);
            let server = thread::spawn(move || {
                let (mut socket, _) = listener.accept().unwrap();
                socket.set_read_timeout(Some(SOCKET_IDLE)).unwrap();
                for fragment in [b"RT".as_slice(), b"L0\0\0\0", b"\x05\0\0\0\x1d"] {
                    socket.write_all(fragment).unwrap();
                }
                for (id, value) in commands {
                    let mut command = [0; 5];
                    socket.read_exact(&mut command).unwrap();
                    assert_eq!(command[0], id);
                    assert_eq!(u32::from_be_bytes(command[1..].try_into().unwrap()), value);
                }
                socket.write_all(&vec![128; 480_000]).unwrap();
                socket.write_all(&[0]).unwrap();
                socket.write_all(&[255, 64]).unwrap();
                socket.write_all(&[192]).unwrap();
                socket
                    .write_all(&[0, 255].repeat(BLOCK_SAMPLES - 2))
                    .unwrap();
                socket.write_all(&[255, 0]).unwrap();
                socket.shutdown(std::net::Shutdown::Write).unwrap();
                assert_eq!(
                    socket.read(&mut [0; 1]).unwrap(),
                    0,
                    "unexpected extra receiver command"
                );
            });
            let cancel = Cancel::default();
            let mut source = RtlSource::connect(config, &cancel).unwrap();
            assert!(source.is_live());
            assert_eq!(source.info().start_utc, info().start_utc);
            assert_eq!(source.info().rf_center_hz, 14_050_000);
            let block = source.read_block(&cancel).unwrap().unwrap();
            assert_eq!(block.first_index, 0);
            let q = if invert { -1.0 } else { 1.0 };
            assert_eq!(block.samples.len(), BLOCK_SAMPLES);
            assert_eq!(block.samples[0], Complex32::new(-1.0, q));
            assert_eq!(
                block.samples[1],
                Complex32::new(-63.5 / 127.5, q * 64.5 / 127.5)
            );
            assert_eq!(block.samples[BLOCK_SAMPLES - 1], Complex32::new(-1.0, q));
            let second = source.read_block(&cancel).unwrap().unwrap();
            assert_eq!(second.first_index, BLOCK_SAMPLES as u64);
            assert_eq!(second.samples, vec![Complex32::new(1.0, -q)]);
            assert!(source.read_block(&cancel).unwrap().is_none());
            drop(source);
            server.join().unwrap();
        }
    }

    #[test]
    fn fixed_source_short_interactive_reads_preserve_metadata() {
        let file = write_file(&vec![0; (BLOCK_SAMPLES + 1) * 4]);
        let mut source = FileSource::open(file.path(), FileFormat::S16le, info()).unwrap();
        assert_eq!(source.tuning_capability(), TuningCapability::Fixed);
        let cancel = Cancel::default();
        assert!(source.set_rx_center(14_200_000, &cancel).is_err());
        source.set_interactive(true);
        let first = source.read_block(&cancel).unwrap().unwrap();
        assert_eq!(first.first_index, 0);
        assert_eq!(first.samples.len(), 1920);
        assert_eq!(source.info().rf_center_hz, info().rf_center_hz);
        assert_eq!(source.info().start_utc, info().start_utc);
        source.set_interactive(false);
        let second = source.read_block(&cancel).unwrap().unwrap();
        assert_eq!(second.first_index, 1920);
        assert_eq!(
            second.samples.len() + first.samples.len(),
            BLOCK_SAMPLES + 1
        );
    }

    #[test]
    fn rtl_retune_reconnects_preserves_profile_but_does_not_confirm_centre() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut config = config(&listener, ReceiverProfile::Converter);
        config.converter_offset_hz = 125_000_000;
        config.invert = true;
        let server = thread::spawn(move || {
            for (rf, retained) in [(14_050_000, BLOCK_SAMPLES), (14_170_000, 1920)] {
                let (mut socket, _) = listener.accept().unwrap();
                socket.set_read_timeout(Some(SOCKET_IDLE)).unwrap();
                socket.write_all(b"RTL0\0\0\0\0\0\0\0\0").unwrap();
                for (id, value) in [
                    (9, 0),
                    (2, 240_000),
                    (1, rf + 125_000_000),
                    (3, 0),
                    (5, 0),
                    (14, 0),
                ] {
                    let mut command = [0; 5];
                    socket.read_exact(&mut command).unwrap();
                    assert_eq!(command[0], id);
                    assert_eq!(u32::from_be_bytes(command[1..].try_into().unwrap()), value);
                }
                // rtl_tcp can deliver old IQ longer than the discard policy;
                // a reconnect must not be mistaken for verified stream identity.
                socket.write_all(&vec![128; 480_000]).unwrap();
                socket.write_all(&[64, 192].repeat(retained)).unwrap();
                assert_eq!(socket.read(&mut [0; 1]).unwrap(), 0);
            }
        });
        let cancel = Cancel::default();
        let mut source = RtlSource::connect(config, &cancel).unwrap();
        assert_eq!(source.centre_provenance(), CentreProvenance::Requested);
        assert!(matches!(
            source.tuning_capability(),
            TuningCapability::RequestedOnly(_)
        ));
        assert!(!source.tuning_capability().can_tune(i64::from(u32::MAX)));
        assert!(source.set_rx_center(i64::from(u32::MAX), &cancel).is_err());
        source.set_interactive(true);
        let first = source.read_block(&cancel).unwrap().unwrap();
        assert_eq!(first.first_index, 0);
        assert_eq!(first.samples.len(), 1920);
        let second = source.read_block(&cancel).unwrap().unwrap();
        assert_eq!(second.first_index, 1920);
        assert_eq!(second.samples.len(), 1920);
        let outcome = source.set_rx_center(14_170_000, &cancel).unwrap();
        assert_eq!(outcome.provenance, CentreProvenance::Requested);
        assert_eq!(outcome.info.rf_center_hz, 14_170_000);
        assert_eq!(outcome.discarded_samples, 240_000);
        assert_ne!(outcome.info.start_utc, info().start_utc);
        let retained = source.read_block(&cancel).unwrap().unwrap();
        assert_eq!(retained.first_index, 0);
        assert_eq!(retained.samples.len(), 1920);
        assert_eq!(
            retained.samples[0],
            Complex32::new(-63.5 / 127.5, -64.5 / 127.5)
        );
        drop(source);
        server.join().unwrap();
    }

    #[test]
    fn rtl_tcp_rejects_truncated_or_invalid_stream() {
        for header in [b"RTL".as_slice(), b"BAD!\0\0\0\0\0\0\0\0"] {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let config = config(&listener, ReceiverProfile::Tuner);
            let server = thread::spawn(move || {
                let (mut socket, _) = listener.accept().unwrap();
                socket.write_all(header).unwrap();
            });
            assert!(RtlSource::connect(config, &Cancel::default()).is_err());
            server.join().unwrap();
        }

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let config = config(&listener, ReceiverProfile::Tuner);
        let server = thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            socket.set_read_timeout(Some(SOCKET_IDLE)).unwrap();
            socket.write_all(b"RTL0\0\0\0\0\0\0\0\0").unwrap();
            socket.read_exact(&mut [0; 30]).unwrap();
            socket.write_all(&vec![128; 480_000 + 1]).unwrap();
        });
        assert!(RtlSource::connect(config, &Cancel::default()).is_err());
        server.join().unwrap();
    }

    #[test]
    fn live_rates_intersect_dsp_and_receiver_limits() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut config = config(&listener, ReceiverProfile::Tuner);
        for rate in [12_000, 225_000, 300_050, 480_000, 900_000, 3_200_050] {
            config.rate_hz = rate;
            assert!(config.validate().is_err(), "{rate}");
        }
        for rate in [225_050, 240_000, 300_000, 900_050, 2_048_000, 3_200_000] {
            config.rate_hz = rate;
            assert!(config.validate().is_ok(), "{rate}");
        }
        assert!(validate_rate(480_000).is_ok());
    }

    #[test]
    fn startup_cancel_is_distinct_from_closed_receiver() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let config = config(&listener, ReceiverProfile::Tuner);
        let cancel = Cancel::new();
        let signal = cancel.clone();
        let server = thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            socket.set_read_timeout(Some(SOCKET_IDLE)).unwrap();
            socket.write_all(b"RTL0\0\0\0\0\0\0\0\0").unwrap();
            socket.read_exact(&mut [0; 30]).unwrap();
            signal.cancel();
            assert_eq!(socket.read(&mut [0; 1]).unwrap(), 0);
        });
        let error = RtlSource::connect(config, &cancel).err().unwrap();
        assert!(error.is::<Cancelled>());
        server.join().unwrap();
    }

    #[test]
    fn session_cancellation_closes_receiver() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let config = config(&listener, ReceiverProfile::Tuner);
        let server = thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            socket.set_read_timeout(Some(SOCKET_IDLE)).unwrap();
            socket.write_all(b"RTL0\0\0\0\0\0\0\0\0").unwrap();
            socket.read_exact(&mut [0; 30]).unwrap();
            socket
                .write_all(&vec![128; 480_000 + BLOCK_SAMPLES * 2])
                .unwrap();
            assert_eq!(socket.read(&mut [0; 1]).unwrap(), 0);
        });
        let cancel = Cancel::new();
        let source = RtlSource::connect(config, &cancel).unwrap();
        let session = crate::Session::new(
            Box::new(source),
            "ft8".into(),
            24_000,
            &std::env::current_exe().unwrap(),
        )
        .unwrap();
        let signal = cancel.clone();
        let trigger = thread::spawn(move || {
            thread::sleep(Duration::from_millis(50));
            signal.cancel();
        });
        session
            .run(&cancel, |_| panic!("no complete slot"))
            .unwrap();
        trigger.join().unwrap();
        server.join().unwrap();
    }

    #[test]
    fn validates_converter_and_gain() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut config = config(&listener, ReceiverProfile::DirectQ);
        config.gain = Gain::Manual(250);
        assert!(config.validate().is_err());
        config.gain = Gain::Auto;
        config.invert = true;
        assert!(config.validate().is_err());
        config.invert = false;
        config.converter_offset_hz = 125_000_000;
        assert!(config.validate().is_err());
        config.profile = ReceiverProfile::Converter;
        assert!(config.validate().is_ok());
        config.converter_offset_hz = i64::MAX;
        assert!(config.validate().is_err());
    }
}
