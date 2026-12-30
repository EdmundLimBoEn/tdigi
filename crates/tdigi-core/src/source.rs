use crate::{
    Cancel, Cancelled, Result,
    radio::{CentreProvenance, RetuneOutcome, TuningCapability, TuningRange},
};
use num_complex::Complex32;
use std::{
    fs::File,
    io::{self, BufReader, Read, Write},
    net::TcpStream,
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};
use time::OffsetDateTime;

pub mod kiwi;
pub mod multi_kiwi;
#[cfg(feature = "soapy")]
pub mod soapy;
pub(crate) mod tcp;

const BLOCK_SAMPLES: usize = 16_384;
const SOCKET_POLL: Duration = Duration::from_millis(200);
const SOCKET_TIMEOUT: Duration = Duration::from_secs(5);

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

pub(crate) fn validate_iq_sample(sample: &Complex32) -> std::result::Result<(), &'static str> {
    // The zoom spectrum uses up to 11 half-band stages (gain < 2 each)
    // and a 4096-point FFT before squaring. Even finite inputs can overflow
    // the resampler's FFT before we can check its output.
    const LIMIT: f32 = (1_u64 << 40) as f32;
    if sample.re.abs() <= LIMIT && sample.im.abs() <= LIMIT {
        Ok(())
    } else if sample.re.is_finite() && sample.im.is_finite() {
        Err("IQ sample is out of range")
    } else {
        Err("nonfinite IQ sample")
    }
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

/// The dial or sample clock of the buffered signal can no longer be trusted.
#[derive(Debug)]
pub struct CaptureInvalidated {
    reason: &'static str,
    cause: Option<crate::Error>,
}

impl CaptureInvalidated {
    pub(crate) fn with_cause(reason: &'static str, cause: crate::Error) -> Self {
        Self {
            reason,
            cause: Some(cause),
        }
    }
    pub fn new(reason: &'static str) -> Self {
        Self {
            reason,
            cause: None,
        }
    }
}

impl std::fmt::Display for CaptureInvalidated {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.reason)?;
        if let Some(cause) = &self.cause {
            write!(f, " {cause}")?;
        }
        Ok(())
    }
}

impl std::error::Error for CaptureInvalidated {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        self.cause.as_deref().map(|e| e as _)
    }
}

pub trait IqSource: Send {
    /// A live receiver can refine start_utc when its first packet arrives.
    /// After a gap, the first good read updates start_utc to that block's origin.
    fn info(&self) -> SourceInfo;
    fn gain_db(&self) -> Option<f64> {
        None
    }
    /// On a read error the session can still decode a slot or character buffered
    /// in the filter. Return [`CaptureInvalidated`] from this method or
    /// [`Self::read_next`] if previously returned samples are no longer valid.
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
    /// Independent display data, never passed through the IQ monitor.
    fn radio_scope(&self) -> Option<crate::radio::ic7760::scope::ScopeDisplay> {
        None
    }
    fn has_spectrum(&self) -> bool {
        !self.is_audio()
    }
    fn lower_sideband(&self) -> bool {
        false
    }
    fn tracks_dial(&self) -> bool {
        false
    }
    /// External dial changes start a new sample epoch without writing to the radio.
    fn poll_dial(&mut self) -> Result<Option<RetuneOutcome>> {
        Ok(None)
    }
    /// Asynchronous producers can lose capture before the next read returns.
    fn capture_losses(&self) -> Vec<crate::CaptureLoss> {
        Vec::new()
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
    /// A requested-only retune pauses frequency-labelled decoding even if
    /// the source changes hands. An initial requested centre does not.
    fn has_unverified_retune(&self) -> bool {
        false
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
        validate_iq_sample(&sample)?;
        Ok(sample)
    }
}

pub struct FileSource {
    reader: BufReader<File>,
    info: SourceInfo,
    clock_limit: u64,
    format: FileFormat,
    samples_at_open: u64,
    next_index: u64,
    failure: Option<String>,
    raw: Vec<u8>,
}

pub(crate) const REPLAY_CLOCK_ERROR: &str =
    "The recording exceeds the UTC date range. Check the start time and sample rate.";

pub(crate) fn replay_utc(start: OffsetDateTime) -> Result<OffsetDateTime> {
    // Decode output uses RFC 3339, which needs a four-digit UTC year.
    start
        .checked_to_offset(time::UtcOffset::UTC)
        .filter(|utc| (0..=9999).contains(&utc.year()))
        .ok_or_else(|| REPLAY_CLOCK_ERROR.into())
}

pub(crate) fn replay_clock(mut info: SourceInfo) -> Result<(SourceInfo, u64)> {
    info.start_utc = replay_utc(info.start_utc)?;
    let end =
        time::macros::datetime!(9999-12-31 23:59:59 UTC).unix_timestamp_nanos() + 1_000_000_000;
    let remaining = u128::try_from(end - info.start_utc.unix_timestamp_nanos())?;
    // Sample zero starts at the anchor. Count every sample starting before the exclusive end.
    let samples = (remaining * u128::from(info.rate_hz)).div_ceil(1_000_000_000);
    Ok((info, u64::try_from(samples)?))
}

impl FileSource {
    pub fn open(path: &Path, format: FileFormat, info: SourceInfo) -> Result<Self> {
        validate_rate(info.rate_hz)?;
        let (info, clock_limit) = replay_clock(info)?;
        if info.rf_center_hz <= 0 {
            return Err("RF center must be positive".into());
        }
        let (file, metadata) = crate::regular_file::open(path, "IQ file")?;
        if !metadata
            .len()
            .is_multiple_of(format.bytes_per_sample() as u64)
        {
            return Err("trailing partial IQ sample".into());
        }
        let samples_at_open = metadata.len() / format.bytes_per_sample() as u64;
        if samples_at_open > clock_limit {
            return Err(REPLAY_CLOCK_ERROR.into());
        }
        Ok(Self {
            reader: BufReader::new(file),
            info,
            clock_limit,
            format,
            samples_at_open,
            next_index: 0,
            failure: None,
            raw: vec![0; BLOCK_SAMPLES * format.bytes_per_sample()],
        })
    }

    /// Number of complete IQ samples when this file was opened.
    pub fn sample_count(&self) -> u64 {
        self.samples_at_open
    }

    /// Check the same file handle again before publishing an export.
    pub fn check_length(&self) -> Result<()> {
        let expected = self.samples_at_open * self.format.bytes_per_sample() as u64;
        if self.reader.get_ref().metadata()?.len() != expected {
            return Err("IQ file length changed".into());
        }
        Ok(())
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
        if self.failure.is_none() {
            let Some(count) = fill_block(&mut self.reader, &mut self.raw, cancel, None)? else {
                return Ok(None);
            };
            let width = self.format.bytes_per_sample();
            // A file can grow across the UTC boundary after open. Validate the
            // in-range pairs first so an earlier sample fault still wins.
            let complete = count / width;
            let allowed = (self.clock_limit - self.next_index).min(complete as u64) as usize;
            let mut samples = Vec::with_capacity(allowed);
            for bytes in self.raw[..count].chunks_exact(width).take(allowed) {
                match self.format.decode(bytes) {
                    Ok(value) => samples.push(value),
                    Err(error) => {
                        self.failure = Some(error.to_string());
                        break;
                    }
                }
            }
            if self.failure.is_none() && allowed < complete {
                self.failure = Some(REPLAY_CLOCK_ERROR.into());
            }
            if self.failure.is_none() && count < self.raw.len() {
                // A short fill reached EOF. Growth since open is allowed.
                if !count.is_multiple_of(width) {
                    self.failure = Some("trailing partial IQ sample".into());
                } else if self.samples_at_open.saturating_sub(self.next_index)
                    > samples.len() as u64
                {
                    self.failure = Some("IQ file ended earlier than expected".into());
                }
            }
            // Deliver every complete pair before the fault, regardless of block size.
            // The reader may already be past the bad pair, so never resume after it.
            if !samples.is_empty() && !cancel.is_cancelled() {
                return make_block(&mut self.next_index, samples).map(Some);
            }
        }
        match self.failure.as_deref() {
            Some(error) if !cancel.is_cancelled() => Err(error.into()),
            _ => Ok(None),
        }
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

    fn configure(&self, stream: &mut impl Write, cancel: &Cancel, deadline: Instant) -> Result<()> {
        let mut command = |id: u8, value: u32| -> Result<()> {
            let mut bytes = [0; 5];
            bytes[0] = id;
            bytes[1..].copy_from_slice(&value.to_be_bytes());
            let mut pending = bytes.as_slice();
            while !pending.is_empty() {
                tcp::check_budget(cancel, deadline)?;
                let written = stream.write(pending);
                tcp::check_budget(cancel, deadline)?;
                match written {
                    Ok(0) => {
                        return Err(io::Error::new(
                            io::ErrorKind::WriteZero,
                            "Receiver connection closed while applying settings.",
                        )
                        .into());
                    }
                    Ok(n) => pending = &pending[n..],
                    Err(e)
                        if matches!(
                            e.kind(),
                            io::ErrorKind::Interrupted
                                | io::ErrorKind::TimedOut
                                | io::ErrorKind::WouldBlock
                        ) =>
                    {
                        continue;
                    }
                    Err(e) => return Err(e.into()),
                }
            }
            Ok(())
        };
        let direct_q = self.profile == ReceiverProfile::DirectQ;
        command(0x09, if direct_q { 2 } else { 0 })?;
        command(0x02, self.rate_hz)?;
        command(0x01, self.tuner_hz()?)?;
        if !direct_q {
            match self.gain {
                Gain::Auto => command(0x03, 0)?,
                Gain::Manual(tenths_db) => {
                    command(0x03, 1)?;
                    command(0x04, tenths_db as u32)?;
                }
            }
        }

        command(0x05, self.ppm as u32)?;
        command(0x0e, u32::from(self.bias_tee))
    }
}

pub struct RtlSource {
    stream: TcpStream,
    info: SourceInfo,
    next_index: u64,
    raw: Vec<u8>,
    first: Option<IqBlock>,
    terminal_error: Option<crate::Error>,
    invert: bool,
    config: RtlConfig,
    valid: bool,
    retuned: bool,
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
        stream.set_write_timeout(Some(SOCKET_POLL))?;

        let mut header = [0; 12];
        require_block(
            &mut stream,
            &mut header,
            cancel,
            Instant::now() + SOCKET_TIMEOUT,
            "rtl_tcp header",
        )?;
        if &header[..4] != b"RTL0" {
            return Err("bad rtl_tcp header magic (expected RTL0)".into());
        }
        // Tuner type and gain count are advisory only; neither identifies the HF hardware path.

        config.configure(&mut stream, cancel, Instant::now() + SOCKET_TIMEOUT)?;

        // Discard one second of configured-rate samples as a settling heuristic.
        let mut raw = vec![0; block_samples(config.rate_hz, interactive) * 2];
        let mut remaining = config.rate_hz as usize * 2;
        // All settling chunks belong to one second of IQ, regardless of block size.
        let settle_by = Instant::now() + SOCKET_TIMEOUT;
        while remaining > 0 {
            let count = remaining.min(raw.len());
            require_block(
                &mut stream,
                &mut raw[..count],
                cancel,
                settle_by,
                "startup IQ",
            )?;
            remaining -= count;
        }

        let mut next_index = 0;
        let mut terminal_error = None;
        let first = match read_tcp_block(
            &mut stream,
            &mut raw,
            &mut next_index,
            &mut terminal_error,
            config.invert,
            cancel,
        )? {
            Some(first) => first,
            None if cancel.is_cancelled() => return Err(Cancelled.into()),
            None => return Err("rtl_tcp ended before first retained samples".into()),
        };
        // A failed first read must not confirm startup or a retune.
        if let Some(error) = terminal_error {
            return Err(error);
        }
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
            terminal_error: None,
            invert: config.invert,
            config,
            valid: true,
            retuned: false,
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
    fn has_unverified_retune(&self) -> bool {
        self.retuned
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
        self.retuned = true;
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
            &mut self.terminal_error,
            self.invert,
            cancel,
        )
    }

    fn is_live(&self) -> bool {
        true
    }
}

fn connect_endpoint(endpoint: &str, cancel: &Cancel) -> Result<TcpStream> {
    tcp::connect(endpoint.to_owned(), cancel, Instant::now() + SOCKET_TIMEOUT).map_err(|error| {
        if error.is::<Cancelled>() {
            error
        } else {
            format!("could not connect to rtl_tcp {endpoint}: {error}").into()
        }
    })
}

fn read_tcp_block(
    stream: &mut impl Read,
    raw: &mut [u8],
    next_index: &mut u64,
    terminal_error: &mut Option<crate::Error>,
    invert: bool,
    cancel: &Cancel,
) -> Result<Option<IqBlock>> {
    let count = if terminal_error.is_some() {
        0
    } else {
        let deadline = Instant::now() + SOCKET_TIMEOUT;
        match fill_with_progress(stream, raw, cancel, Some(deadline), Instant::now) {
            Ok(Some(count)) => count,
            Ok(None) => return Ok(None),
            Err((count, error)) => {
                *terminal_error = Some(error);
                count
            }
        }
    };
    let (pairs, tail) = raw[..count].as_chunks::<2>();
    if !tail.is_empty() && terminal_error.is_none() {
        *terminal_error = Some("rtl_tcp ended with incomplete IQ pair".into());
    }
    if cancel.is_cancelled() {
        return Ok(None);
    }
    if pairs.is_empty() {
        let Some(error) = terminal_error.take() else {
            return Ok(None);
        };
        // Return the original error and keep retries from splicing in later bytes.
        *terminal_error = Some(match error.downcast_ref::<io::Error>() {
            Some(io) => io::Error::new(io.kind(), io.to_string()).into(),
            None => error.to_string().into(),
        });
        return Err(error);
    }
    let q_sign = if invert { -1.0 } else { 1.0 };
    let samples = pairs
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
    deadline: Instant,
    label: &str,
) -> Result<()> {
    match fill_block(stream, buffer, cancel, Some(deadline))? {
        Some(count) if count == buffer.len() => Ok(()),
        Some(_) => Err(format!("rtl_tcp closed during {label}").into()),
        None => Err(Cancelled.into()),
    }
}

fn fill_block(
    reader: &mut impl Read,
    buffer: &mut [u8],
    cancel: &Cancel,
    deadline: Option<Instant>,
) -> Result<Option<usize>> {
    fill_with_progress(reader, buffer, cancel, deadline, Instant::now).map_err(|(_, error)| error)
}

/// Only retained rtl_tcp IQ can use a partial buffer after a read error.
fn fill_with_progress(
    reader: &mut impl Read,
    buffer: &mut [u8],
    cancel: &Cancel,
    deadline: Option<Instant>,
    mut now: impl FnMut() -> Instant,
) -> std::result::Result<Option<usize>, (usize, crate::Error)> {
    let mut filled = 0;
    while filled < buffer.len() {
        if cancel.is_cancelled() {
            return Ok(None);
        }
        let read = reader.read(&mut buffer[filled..]);
        // An operator stop that raced a receiver EOF, error or timeout is still a stop.
        if cancel.is_cancelled() {
            return Ok(None);
        }
        // A trickle of bytes can keep every socket read below its poll timeout.
        if deadline.is_some_and(|end| now() >= end) {
            return Err((
                filled,
                "rtl_tcp read timed out. Check the receiver and network connection.".into(),
            ));
        }
        match read {
            Ok(0) => break,
            Ok(count) => filled += count,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
                ) && deadline.is_some() =>
            {
                continue;
            }
            Err(error) => return Err((filled, error.into())),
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
    fn cf32_rejects_extreme_finite_components_before_resampling() {
        let limit = 2.0_f32.powi(40);
        for sample in [
            [f32::MAX, 0.0],
            [0.0, f32::MIN],
            [limit.next_up(), 0.0],
            [0.0, -limit.next_up()],
        ] {
            let pair = sample.map(f32::to_le_bytes).concat().repeat(2);
            let file = write_file(&pair);
            let mut source = FileSource::open(file.path(), FileFormat::Cf32le, info()).unwrap();
            let error = source.read_block(&Cancel::new()).unwrap_err();
            assert_eq!(error.to_string(), "IQ sample is out of range");
        }
        let bytes = [32768.0, -32768.0, limit, -limit]
            .map(f32::to_le_bytes)
            .concat();
        let file = write_file(&bytes);
        let mut source = FileSource::open(file.path(), FileFormat::Cf32le, info()).unwrap();
        let block = source.read_block(&Cancel::new()).unwrap().unwrap();
        assert_eq!(
            block.samples,
            [
                Complex32::new(32768.0, -32768.0),
                Complex32::new(limit, -limit)
            ]
        );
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
    fn check_length_detects_partial_and_whole_pair_changes() {
        for format in [FileFormat::Cf32le, FileFormat::S16le] {
            let file = write_file(&[0; 16]);
            let source = FileSource::open(file.path(), format, info()).unwrap();
            assert_eq!(source.sample_count(), 16 / format.bytes_per_sample() as u64);
            source.check_length().unwrap();
            for bytes in [8, 15, 17, 24] {
                file.as_file().set_len(bytes).unwrap();
                assert_eq!(
                    source.check_length().unwrap_err().to_string(),
                    "IQ file length changed"
                );
            }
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
            assert!(source.read_block(&Cancel::default()).unwrap().is_none());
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
                    source.set_interactive(true);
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
                    assert_eq!(err.to_string(), REPLAY_CLOCK_ERROR);
                }
                cancel.cancel();
                assert!(source.read_block(&cancel).unwrap().is_none());
            }
        }
    }

    #[test]
    fn replay_clock_preserves_earlier_sample_and_partial_pair_errors() {
        let info = SourceInfo {
            rate_hz: 12_000,
            start_utc: datetime!(9999-12-31 23:59:59.9999 UTC),
            ..info()
        };
        let cancel = Cancel::new();
        for (second, length, expected) in [
            (f32::NAN, 24, "nonfinite IQ sample"),
            (0.0, 17, "trailing partial IQ sample"),
        ] {
            let file = write_file(&[0.0, 0.0, second, 0.0].map(f32::to_le_bytes).concat());
            let mut source = FileSource::open(file.path(), FileFormat::Cf32le, info).unwrap();
            file.as_file().set_len(length).unwrap();
            let block = source.read_block(&cancel).unwrap().unwrap();
            assert_eq!(block.samples.len(), if second.is_nan() { 1 } else { 2 });
            let error = source.read_block(&cancel).unwrap_err();
            assert_eq!(error.to_string(), expected);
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

    #[cfg(unix)]
    #[test]
    fn file_opens_an_empty_symlink_target_with_nonblocking_io() {
        use std::os::{fd::AsRawFd, unix::fs::symlink};

        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("empty"), []).unwrap();
        let link = dir.path().join("recording");
        symlink("empty", &link).unwrap();
        let mut source = FileSource::open(&link, FileFormat::S16le, info()).unwrap();
        // Check the actual replay descriptor without racing a symlink replacement.
        // SAFETY: the reader owns a live descriptor and F_GETFL takes no extra argument.
        let flags = unsafe { libc::fcntl(source.reader.get_ref().as_raw_fd(), libc::F_GETFL) };
        assert!(flags >= 0, "{}", io::Error::last_os_error());
        assert_ne!(flags & libc::O_NONBLOCK, 0);
        assert!(source.read_block(&Cancel::default()).unwrap().is_none());
    }

    #[test]
    fn partial_bytes_and_interruptions_cannot_prolong_a_live_read() {
        struct Slow(usize);
        impl Read for Slow {
            fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
                self.0 += 1;
                if self.0.is_multiple_of(2) {
                    return Err(io::ErrorKind::Interrupted.into());
                }
                thread::sleep(Duration::from_millis(2));
                buffer[0] = 42;
                Ok(1)
            }
        }

        let cancel = Cancel::default();
        let mut buffer = [0; 8];
        let timeout = Duration::from_millis(5);
        let result = fill_block(
            &mut Slow(0),
            &mut buffer,
            &cancel,
            Some(Instant::now() + timeout),
        );
        assert!(result.unwrap_err().to_string().contains("timed out"));
        assert_eq!(
            fill_block(&mut Slow(0), &mut buffer, &cancel, None).unwrap(),
            Some(8)
        );
        assert_eq!(buffer, [42; 8]);
    }

    #[test]
    fn read_timeout_and_cancellation() {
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
        assert!(fill_block(&mut Idle(None), &mut [0; 2], &cancel, Some(Instant::now())).is_err());
        let mut partial = (&[0, 255, 37][..]).chain(Idle(None));
        let start = Instant::now();
        let deadline = start + SOCKET_TIMEOUT;
        let mut times = [start, deadline].into_iter();
        let (filled, error) =
            fill_with_progress(&mut partial, &mut [0; 6], &cancel, Some(deadline), || {
                times.next().unwrap()
            })
            .unwrap_err();
        assert_eq!(filled, 3);
        assert_eq!(
            error.to_string(),
            "rtl_tcp read timed out. Check the receiver and network connection."
        );
        let cancelled = fill_block(
            &mut Idle(Some(cancel.clone())),
            &mut [0; 2],
            &cancel,
            Some(Instant::now() + SOCKET_TIMEOUT),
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
            let mut reader = (&[0, 255, 37][..]).chain(CancelThen(cancel.clone(), outcome));
            let result = fill_block(
                &mut reader,
                &mut [0; 4],
                &cancel,
                Some(Instant::now() + SOCKET_TIMEOUT),
            );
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
    fn rtl_tcp_stop_during_configuration_sends_no_more_bytes() {
        struct Wire<'a> {
            bytes: Vec<u8>,
            stop_after: usize,
            cancel: &'a Cancel,
        }
        impl Write for Wire<'_> {
            fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
                self.bytes.push(bytes[0]);
                if self.bytes.len() == self.stop_after {
                    self.cancel.cancel();
                }
                Ok(1)
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut setup = config(&listener, ReceiverProfile::Converter);
        setup.converter_offset_hz = 125_000_000;
        setup.gain = Gain::Manual(197);
        setup.bias_tee = true;
        setup.ppm = -13;
        let complete = [
            [9, 0, 0, 0, 0],
            [2, 0, 3, 0xa9, 0x80],
            [1, 8, 0x49, 0xbc, 0x10],
            [3, 0, 0, 0, 1],
            [4, 0, 0, 0, 197],
            [5, 0xff, 0xff, 0xff, 0xf3],
            [14, 0, 0, 0, 1],
        ];
        let complete = complete.as_flattened();
        for stop_after in 0..=complete.len() {
            let cancel = Cancel::new();
            if stop_after == 0 {
                cancel.cancel();
            }
            let mut wire = Wire {
                bytes: Vec::new(),
                stop_after,
                cancel: &cancel,
            };
            let result = setup.configure(&mut wire, &cancel, Instant::now() + SOCKET_TIMEOUT);
            assert_eq!(
                wire.bytes,
                complete[..stop_after],
                "Stop after {stop_after} bytes"
            );
            assert!(result.unwrap_err().is::<Cancelled>());
        }
    }

    #[test]
    fn rtl_tcp_configuration_distinguishes_interruptions_from_a_broken_socket() {
        struct Writer {
            bytes: Vec<u8>,
            attempts: usize,
            terminal: Option<io::ErrorKind>,
        }
        impl Write for Writer {
            fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
                use io::ErrorKind;
                self.attempts += 1;
                match self.attempts {
                    1 => Err(ErrorKind::Interrupted.into()),
                    3 => Err(ErrorKind::WouldBlock.into()),
                    4 => Err(ErrorKind::TimedOut.into()),
                    _ if self.bytes.len() == 5 => {
                        self.terminal.map_or(Ok(0), |kind| Err(kind.into()))
                    }
                    _ => {
                        let take = bytes.len().min(2);
                        self.bytes.extend_from_slice(&bytes[..take]);
                        Ok(take)
                    }
                }
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let setup = config(&listener, ReceiverProfile::DirectQ);
        for terminal in [None, Some(io::ErrorKind::BrokenPipe)] {
            let mut wire = Writer {
                bytes: Vec::new(),
                attempts: 0,
                terminal,
            };
            let error = setup
                .configure(&mut wire, &Cancel::new(), Instant::now() + SOCKET_TIMEOUT)
                .unwrap_err();
            assert_eq!(
                error.downcast_ref::<io::Error>().unwrap().kind(),
                terminal.unwrap_or(io::ErrorKind::WriteZero)
            );
            assert_eq!(wire.bytes, [9, 0, 0, 0, 2]);
        }
    }

    #[test]
    fn rtl_tcp_expired_configuration_does_not_change_the_receiver() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let setup = config(&listener, ReceiverProfile::DirectQ);
        let mut wire = Vec::new();
        let result = setup.configure(&mut wire, &Cancel::new(), Instant::now());
        assert!(wire.is_empty());
        assert_eq!(result.unwrap_err().to_string(), tcp::TIMEOUT_ERROR);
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
                socket.set_read_timeout(Some(SOCKET_TIMEOUT)).unwrap();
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
    fn replay_delivers_only_complete_pairs_before_a_truncation_after_open() {
        let cancel = Cancel::default();
        let stopped = Cancel::default();
        stopped.cancel();
        for format in [FileFormat::Cf32le, FileFormat::S16le] {
            let width = format.bytes_per_sample();
            let original = (BLOCK_SAMPLES + 9) * width;
            for remaining in [0, 1, 8] {
                for fragment in 0..width {
                    let file = write_file(&vec![0; original]);
                    let mut source = FileSource::open(file.path(), format, info()).unwrap();
                    let first = source.read_block(&cancel).unwrap().unwrap();
                    assert_eq!(first.samples.len(), BLOCK_SAMPLES);

                    let shortened = (BLOCK_SAMPLES + remaining) * width + fragment;
                    file.as_file().set_len(shortened as u64).unwrap();
                    assert!(source.read_block(&stopped).unwrap().is_none());
                    if remaining != 0 {
                        let tail = source.read_block(&cancel).unwrap().unwrap();
                        assert_eq!(tail.first_index, BLOCK_SAMPLES as u64);
                        assert_eq!(tail.samples, vec![Complex32::default(); remaining]);
                    }
                    let expected = if fragment == 0 {
                        "IQ file ended earlier than expected"
                    } else {
                        "trailing partial IQ sample"
                    };
                    let error = source.read_block(&cancel).unwrap_err();
                    assert_eq!(error.to_string(), expected);
                    // Bytes added after a known gap cannot restore continuity.
                    file.as_file().set_len(original as u64).unwrap();
                    assert!(source.read_block(&stopped).unwrap().is_none());
                    assert_eq!(
                        source.read_block(&cancel).unwrap_err().to_string(),
                        expected
                    );
                }
            }
        }
    }

    #[test]
    fn replay_reports_the_first_bad_pair_before_a_short_tail() {
        let mut bytes = vec![0; 8];
        bytes.extend_from_slice(&f32::NAN.to_le_bytes());
        bytes.resize(24, 0);
        let file = write_file(&bytes);
        let mut source = FileSource::open(file.path(), FileFormat::Cf32le, info()).unwrap();
        file.as_file().set_len(23).unwrap();
        let cancel = Cancel::default();
        let good = source.read_block(&cancel).unwrap().unwrap();
        assert_eq!(good.samples, [Complex32::default()]);
        assert_eq!(
            source.read_block(&cancel).unwrap_err().to_string(),
            "nonfinite IQ sample"
        );
    }

    #[test]
    fn file_accepts_empty_and_growing_recordings() {
        let cancel = Cancel::default();
        for format in [FileFormat::Cf32le, FileFormat::S16le] {
            let mut file = write_file(&[]);
            let mut source = FileSource::open(file.path(), format, info()).unwrap();
            assert!(source.read_block(&cancel).unwrap().is_none());
            file.write_all(&[0; 8]).unwrap();
            file.flush().unwrap();
            let block = source.read_block(&cancel).unwrap().unwrap();
            assert_eq!(block.first_index, 0);
            assert_eq!(block.samples.len(), 8 / format.bytes_per_sample());
            assert!(source.read_block(&cancel).unwrap().is_none());
        }
    }

    #[test]
    fn replay_keeps_the_same_valid_prefix_across_block_sizes() {
        let info = SourceInfo {
            rate_hz: 12_600,
            ..info()
        };
        // The bad pair falls inside a short final read, or exactly on an interactive boundary.
        let expected: Vec<_> = (0..191_000)
            .map(|i| Complex32::new(i as f32, -(i as f32) - 0.5))
            .collect();
        let bytes: Vec<_> = expected
            .iter()
            .flat_map(|sample| [sample.re, sample.im])
            .chain([f32::NAN, 0.25])
            .flat_map(f32::to_le_bytes)
            .collect();
        let file = write_file(&bytes);
        let cancel = Cancel::default();
        for (interactive, size) in [(false, BLOCK_SAMPLES), (true, 100)] {
            let mut source = FileSource::open(file.path(), FileFormat::Cf32le, info).unwrap();
            source.set_interactive(interactive);
            for (i, chunk) in expected.chunks(size).enumerate() {
                let block = source.read_block(&cancel).unwrap().unwrap();
                assert_eq!(block.first_index, (i * size) as u64);
                assert_eq!(block.samples, chunk);
            }
            let error = source.read_block(&cancel).unwrap_err();
            assert_eq!(error.to_string(), "nonfinite IQ sample");
            assert_eq!(source.next_index, expected.len() as u64);
        }
    }

    #[test]
    fn replay_cannot_resume_past_a_bad_pair() {
        let mut bytes = [0.25, -0.5, 0.0, f32::INFINITY]
            .map(f32::to_le_bytes)
            .concat();
        bytes.resize((BLOCK_SAMPLES + 2) * 8, 0);
        let cancel = Cancel::default();
        let stopped = Cancel::default();
        stopped.cancel();
        for (offset, interactive) in [(0, false), (0, true), (8, false), (8, true)] {
            let file = write_file(&bytes[offset..]);
            let mut source = FileSource::open(file.path(), FileFormat::Cf32le, info()).unwrap();
            source.set_interactive(interactive);
            if offset == 0 {
                let block = source.read_block(&cancel).unwrap().unwrap();
                assert_eq!(block.samples, [Complex32::new(0.25, -0.5)]);
            }
            assert!(source.read_block(&stopped).unwrap().is_none());
            let error = source.read_block(&cancel).unwrap_err();
            assert_eq!(error.to_string(), "nonfinite IQ sample");
            source.set_interactive(!interactive);
            assert!(source.read_block(&stopped).unwrap().is_none());
            let retry = source.read_next(&cancel).unwrap_err();
            assert_eq!(retry.to_string(), "nonfinite IQ sample");
        }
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
                socket.set_read_timeout(Some(SOCKET_TIMEOUT)).unwrap();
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
        assert!(!source.has_unverified_retune());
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
        assert!(source.has_unverified_retune());
        drop(source);
        server.join().unwrap();
    }

    #[test]
    fn rtl_tcp_does_not_read_past_a_reset() {
        struct Reset(bool);
        impl Read for Reset {
            fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
                assert!(!self.0, "read after reset");
                self.0 = true;
                Err(io::ErrorKind::ConnectionReset.into())
            }
        }
        let cancel = Cancel::new();
        for count in 0..=3 {
            let mut reader = (&[0, 255, 37][..count]).chain(Reset(false));
            let mut index = 42;
            let mut failure = None;
            let mut read = || {
                read_tcp_block(
                    &mut reader,
                    &mut [0; 4],
                    &mut index,
                    &mut failure,
                    false,
                    &cancel,
                )
            };
            if count >= 2 {
                let prefix = read().unwrap().unwrap();
                assert_eq!(prefix.first_index, 42);
                assert_eq!(prefix.samples, [Complex32::new(-1.0, 1.0)]);
            }
            for _ in 0..2 {
                let error = read().unwrap_err();
                assert_eq!(
                    error.downcast_ref::<io::Error>().unwrap().kind(),
                    io::ErrorKind::ConnectionReset
                );
            }
            assert_eq!(index, 42 + (count / 2) as u64);
        }
    }

    #[test]
    fn rtl_tcp_keeps_complete_pairs_before_an_odd_close() {
        for prior in [BLOCK_SAMPLES, 0] {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let mut config = config(&listener, ReceiverProfile::Converter);
            config.converter_offset_hz = 125_000_000;
            config.invert = true;
            let server = thread::spawn(move || {
                let (mut socket, _) = listener.accept().unwrap();
                socket.set_read_timeout(Some(SOCKET_TIMEOUT)).unwrap();
                socket.write_all(b"RTL0\0\0\0\0\0\0\0\0").unwrap();
                socket.read_exact(&mut [0; 30]).unwrap();
                socket.write_all(&vec![128; 480_000 + prior * 2]).unwrap();
                socket.write_all(&[0, 255].repeat(1920)).unwrap();
                socket.write_all(&[255]).unwrap();
                socket.write_all(&[0, 37]).unwrap();
            });

            let cancel = Cancel::new();
            let stopped = Cancel::new();
            stopped.cancel();
            let result = RtlSource::connect(config, &cancel);
            if prior == 0 {
                assert_eq!(
                    result.err().unwrap().to_string(),
                    "rtl_tcp ended with incomplete IQ pair"
                );
                server.join().unwrap();
                continue;
            }
            let mut source = result.unwrap();
            let first = source.read_block(&cancel).unwrap().unwrap();
            assert_eq!(first.first_index, 0);
            assert_eq!(first.samples.len(), prior);
            source.set_interactive(true);
            assert!(source.read_block(&stopped).unwrap().is_none());
            let block = source.read_block(&cancel).unwrap().unwrap();
            assert_eq!(block.first_index, prior as u64);
            assert_eq!(block.samples, vec![Complex32::new(-1.0, -1.0); 1920]);
            let tail = source.read_block(&cancel).unwrap().unwrap();
            assert_eq!(tail.first_index, prior as u64 + 1920);
            assert_eq!(tail.samples, [Complex32::new(1.0, 1.0)]);
            for _ in 0..2 {
                assert!(source.read_block(&stopped).unwrap().is_none());
                assert_eq!(
                    source.read_next(&cancel).unwrap_err().to_string(),
                    "rtl_tcp ended with incomplete IQ pair"
                );
            }
            server.join().unwrap();
        }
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
            socket.set_read_timeout(Some(SOCKET_TIMEOUT)).unwrap();
            socket.write_all(b"RTL0\0\0\0\0\0\0\0\0").unwrap();
            socket.read_exact(&mut [0; 30]).unwrap();
            socket.write_all(&vec![128; 480_000 + 1]).unwrap();
        });
        assert!(RtlSource::connect(config, &Cancel::default()).is_err());
        server.join().unwrap();
    }

    #[test]
    fn rtl_session_pauses_labelled_decoding_only_after_retune() {
        use crate::{
            Session,
            config::Slice,
            decoder::Mode,
            session::{ReceiveRecord, SessionEvent, SlicePhase},
        };

        for (retune, phase, offset, text) in [
            (false, SlicePhase::Capturing, Some(0), "H"),
            (true, SlicePhase::CentreUnverified, None, ""),
        ] {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let config = config(&listener, ReceiverProfile::Tuner);
            let rate = config.rate_hz as usize;
            let (seen, wait_for_state) = std::sync::mpsc::channel();
            let server = thread::spawn(move || {
                let timeout = Duration::from_secs(10);
                let accept = || {
                    let (mut socket, _) = listener.accept().unwrap();
                    socket.set_read_timeout(Some(timeout)).unwrap();
                    socket.set_write_timeout(Some(timeout)).unwrap();
                    socket.write_all(b"RTL0\0\0\0\0\0\0\0\0").unwrap();
                    socket.read_exact(&mut [0; 30]).unwrap();
                    socket.write_all(&vec![128; 2 * rate]).unwrap();
                    socket
                };
                if retune {
                    let mut initial = accept();
                    initial.write_all(&[128; 2 * BLOCK_SAMPLES]).unwrap();
                    assert_eq!(initial.read(&mut [0; 1]).unwrap(), 0);
                }
                let mut socket = accept();
                // Four 40 ms dits at 750 Hz spell H. Leave room for the final
                // filter flush in the eight-block live decoder queue.
                let mut iq = vec![128; 2 * 7 * BLOCK_SAMPLES];
                let (pairs, _) = iq.as_chunks_mut::<2>();
                for (i, pair) in pairs.iter_mut().enumerate() {
                    if matches!(i / (rate / 25), 1 | 3 | 5 | 7) {
                        let angle = std::f64::consts::TAU * 750.0 * i as f64 / rate as f64;
                        pair[0] = (128.0 + 90.0 * angle.cos()) as u8;
                        pair[1] = (128.0 + 90.0 * angle.sin()) as u8;
                    }
                }
                socket.write_all(&iq).unwrap();
                // Live delivery coalesces slice states, so hold EOF until the first arrives.
                wait_for_state.recv_timeout(timeout).unwrap();
            });
            let cancel = Cancel::new();
            let mut source = RtlSource::connect(config, &cancel).unwrap();
            if retune {
                source.set_rx_center(14_170_000, &cancel).unwrap();
            }
            assert_eq!(source.centre_provenance(), CentreProvenance::Requested);
            let slice = Slice {
                name: "cw".into(),
                mode: Mode::Cw,
                offset_hz: 0,
                decoder: "cw".into(),
            };
            let session = Session::new_multi(Box::new(source), &[slice], Path::new("")).unwrap();
            let progress = session.progress();
            let mut states = Vec::new();
            let mut decoded = String::new();
            let error = session
                .run_events(
                    &cancel,
                    |event| match event {
                        SessionEvent::SliceState(state) => {
                            if states.is_empty() {
                                seen.send(()).unwrap();
                            }
                            states.push((state.phase, state.offset_hz));
                        }
                        SessionEvent::Decode(ReceiveRecord::Cw(record)) => {
                            decoded.push_str(&record.event.text);
                        }
                        _ => panic!("unexpected event: {event:?}"),
                    },
                    None,
                )
                .unwrap_err();
            server.join().unwrap();
            assert!(error.to_string().contains("disconnected"), "{error}");
            assert_eq!(
                progress.snapshot().captured_samples,
                7 * BLOCK_SAMPLES as u64
            );
            assert_eq!(decoded, text);
            assert_eq!(
                states,
                [(phase, offset), (SlicePhase::CaptureEnded, offset)]
            );
        }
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
            socket.set_read_timeout(Some(SOCKET_TIMEOUT)).unwrap();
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
            socket.set_read_timeout(Some(SOCKET_TIMEOUT)).unwrap();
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
        use crate::session::{SessionEvent, SlicePhase};
        let stats = session
            .run_events(
                &cancel,
                |event| match event {
                    SessionEvent::SliceState(state) if state.phase == SlicePhase::Capturing => {
                        cancel.cancel()
                    }
                    SessionEvent::Decode(_) | SessionEvent::DecodeInEpoch { .. } => {
                        panic!("no complete slot")
                    }
                    _ => {}
                },
                None,
            )
            .unwrap();
        assert!(cancel.is_cancelled(), "cancel only after capture starts");
        assert!(stats.captured_samples > 0);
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
