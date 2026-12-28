use super::*;
use crate::{
    radio::{CentreProvenance, RetuneOutcome},
    source::{GapKind, IqBlock, IqSource, ReadOutcome, SourceInfo, validate_iq_sample},
};
use num_complex::Complex32;
use time::OffsetDateTime;

pub(super) const IQ: u32 = 0;
pub(super) const AUDIO: u32 = 1;
pub(super) const TX: u32 = 2;
pub(super) const CHRONO: u32 = 3;

pub(super) struct Frame<'a> {
    pub rx: u32,
    pub kind: u32,
    pub rate: u32,
    pub format: u32,
    pub channels: u32,
    pub len: usize,
    pub count: u32,
    data: &'a [u8],
}
impl<'a> Frame<'a> {
    pub fn parse(bytes: &'a [u8]) -> Result<Self> {
        let (header, data) = bytes.split_at_checked(64).ok_or(FRAME)?;
        let word = |n: usize| u32::from_le_bytes(header[n * 4..n * 4 + 4].try_into().unwrap());
        let len = word(5) as usize;
        let format = word(2);
        let channels = word(7);
        let width = match format {
            0 => 2,
            1 => 3,
            2 | 3 => 4,
            _ => return Err(FRAME.into()),
        };
        if word(3) != 0
            || len == 0
            || len > 16384 / width
            || !matches!(channels, 1 | 2)
            || !len.is_multiple_of(channels as usize)
            || !(data.len() == len * width || (word(6) == CHRONO && data.is_empty()))
        {
            return Err(FRAME.into());
        }
        Ok(Self {
            rx: word(0),
            rate: word(1),
            format,
            len,
            kind: word(6),
            channels,
            count: word(8),
            data,
        })
    }
    pub(super) fn samples(&self) -> Result<Vec<Complex32>> {
        if self.kind == IQ && self.channels != 2 || !matches!(self.kind, IQ | AUDIO) {
            return Err(FRAME.into());
        }
        let width = self.data.len() / self.len;
        let sample = |b: &[u8]| match self.format {
            0 => i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.,
            1 => i32::from_le_bytes([0, b[0], b[1], b[2]]) as f32 / 2147483648.,
            2 => i32::from_le_bytes(b.try_into().unwrap()) as f32 / 2147483648.,
            _ => f32::from_le_bytes(b.try_into().unwrap()),
        };
        self.data
            .chunks_exact(width * self.channels as usize)
            .map(|pair| {
                let re = sample(&pair[..width]);
                // In DIGU/DIGL stereo AF can be quadrature. Use its real channel.
                let im = if self.kind == IQ {
                    sample(&pair[width..])
                } else {
                    0.
                };
                let value = Complex32::new(re, im);
                validate_iq_sample(&value)?;
                Ok(value)
            })
            .collect()
    }
}

pub(super) fn check_counter(previous: &mut Option<u32>, count: u32) -> Result<()> {
    // Older hosts leave the reserved word at zero.
    if let Some(last) = previous.replace(count)
        && !(last == 0 && count == 0)
        && last.wrapping_add(1) != count
    {
        return Err("TCI packet lost. Restart the stream.".into());
    }
    Ok(())
}

impl State {
    fn dial(&self, stream: Stream) -> Result<(i64, bool)> {
        match stream {
            Stream::Iq => Ok((self.dds.ok_or(INVALID)? as i64, false)),
            Stream::Audio => Ok((
                self.vfo.ok_or(INVALID)? as i64,
                match self.mode.as_deref() {
                    Some("LSB" | "DIGL") => true,
                    Some("USB" | "DIGU" | "CW") => false,
                    _ => return Err("Select USB, LSB, DIGU, DIGL or CW for TCI audio.".into()),
                },
            )),
        }
    }
}

pub struct Input {
    client: Client,
    stream: Stream,
    info: SourceInfo,
    lower: bool,
    next: u64,
    count: Option<u32>,
    changed: bool,
}
impl Input {
    pub fn open(source: &Source, cancel: &Cancel) -> Result<Self> {
        let settings = Settings::from_source(source)?;
        let mut client = Client::connect(settings, cancel)?;
        let rx = settings.receiver;
        let stream = settings.stream;
        let rate_hz = source.rate_and_center().0;
        let end = Instant::now() + TIMEOUT;
        match stream {
            Stream::Iq => {
                if client.state.dds.is_none() {
                    client.command(format!("DDS:{rx};"))?;
                }
                client.wait(cancel, end, |s| s.dds.is_some())?;
            }
            Stream::Audio => {
                if client.state.vfo.is_none() {
                    client.command(format!("VFO:{rx},0;"))?;
                }
                if client.state.mode.is_none() {
                    client.command(format!("MODULATION:{rx};"))?;
                }
                client.wait(cancel, end, |s| s.vfo.is_some() && s.mode.is_some())?;
            }
        }
        let (rf_center_hz, lower) = client.state.dial(stream)?;
        client.start(stream, rate_hz)?;
        let info = SourceInfo {
            rate_hz,
            rf_center_hz,
            start_utc: OffsetDateTime::now_utc(),
        };
        Ok(Self {
            client,
            info,
            stream,
            lower,
            next: 0,
            count: None,
            changed: false,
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
    fn is_audio(&self) -> bool {
        self.stream == Stream::Audio
    }
    fn lower_sideband(&self) -> bool {
        self.lower
    }
    fn tracks_dial(&self) -> bool {
        true
    }
    fn poll_dial(&mut self) -> Result<Option<RetuneOutcome>> {
        Ok(std::mem::take(&mut self.changed).then_some(RetuneOutcome {
            info: self.info,
            provenance: CentreProvenance::Verified,
            discarded_samples: 0,
        }))
    }
    fn read_block(&mut self, cancel: &Cancel) -> Result<Option<IqBlock>> {
        loop {
            match self.read_next(cancel)? {
                ReadOutcome::Block(block) => return Ok(Some(block)),
                ReadOutcome::End => return Ok(None),
                ReadOutcome::Gap { .. } => continue,
            }
        }
    }
    fn read_next(&mut self, cancel: &Cancel) -> Result<ReadOutcome> {
        // Half-duplex servers may pause RX for the entire watchdog interval.
        let end = Instant::now()
            + if self.client.state.ptt == Some(true) {
                Duration::from_secs(65)
            } else {
                TIMEOUT
            };
        loop {
            let keyed = self.client.state.ptt == Some(true);
            let data = match self.client.event(cancel, end) {
                Err(error) if error.is::<crate::Cancelled>() => return Ok(ReadOutcome::End),
                result => result?,
            };
            let (hz, lower) = self.client.state.dial(self.stream)?;
            let changed = hz != self.info.rf_center_hz || lower != self.lower;
            if changed || keyed != (self.client.state.ptt == Some(true)) {
                self.changed |= changed;
                self.info.rf_center_hz = hz;
                self.info.start_utc = OffsetDateTime::now_utc();
                self.lower = lower;
                self.next = 0;
                self.count = None;
                return Ok(ReadOutcome::Gap {
                    kind: GapKind::Discontinuity,
                    missing_samples: None,
                });
            }
            if keyed {
                continue;
            }
            let Some(bytes) = data else { continue };
            let frame = Frame::parse(&bytes)?;
            if frame.rx != self.client.rx || frame.kind != if self.is_audio() { AUDIO } else { IQ }
            {
                continue;
            }
            if frame.rate != self.info.rate_hz {
                return Err(FRAME.into());
            }
            check_counter(&mut self.count, frame.count)?;
            let samples = frame.samples()?;
            let first_index = self.next;
            if first_index == 0 {
                self.info.start_utc = OffsetDateTime::now_utc();
            }
            self.next += samples.len() as u64;
            return Ok(ReadOutcome::Block(IqBlock {
                first_index,
                samples,
            }));
        }
    }
}
