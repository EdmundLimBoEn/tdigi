//! Verified 12 kHz text-mode waveforms. A waveform must decode before the first PTT request.
mod codec;
mod simulator;

use super::{controller::Controller, text, valid_waveform};
use crate::{
    Cancel, Cancelled, Result,
    decoder::Mode,
    js8::Js8Backend,
    settings::{Settings, transmit_band_allowed},
    slice::AudioBlock,
    slot::Slot,
    text::TextDecoder,
};
use serde::Deserialize;
use std::{
    io::{Seek, Write},
    str::FromStr,
    time::Duration,
};
use time::{OffsetDateTime, macros::datetime};

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum Profile {
    Js8,
    Js8Fast,
    Js8Turbo,
    Js8Slow,
    Rtty,
    #[serde(rename = "olivia-8-250")]
    Olivia8Narrow,
    #[serde(rename = "olivia-8-500")]
    Olivia8,
    #[serde(rename = "olivia-16-500")]
    Olivia16,
    #[serde(rename = "olivia-32-1000")]
    Olivia32,
}

impl FromStr for Profile {
    type Err = String;
    fn from_str(value: &str) -> std::result::Result<Self, String> {
        serde_json::from_value(serde_json::Value::String(value.into())).map_err(|e| e.to_string())
    }
}

impl Profile {
    pub fn mode(self) -> Mode {
        match self {
            Self::Js8 => Mode::Js8,
            Self::Js8Fast => Mode::Js8Fast,
            Self::Js8Turbo => Mode::Js8Turbo,
            Self::Js8Slow => Mode::Js8Slow,
            Self::Rtty => Mode::Rtty,
            Self::Olivia16 => Mode::Olivia16,
            Self::Olivia8Narrow => Mode::Olivia8Narrow,
            Self::Olivia32 => Mode::Olivia32,
            Self::Olivia8 => Mode::Olivia,
        }
    }
    fn olivia(self) -> Option<(u32, u32)> {
        match self {
            Self::Olivia8Narrow => Some((8, 250)),
            Self::Olivia8 => Some((8, 500)),
            Self::Olivia16 => Some((16, 500)),
            Self::Olivia32 => Some((32, 1000)),
            _ => None,
        }
    }
    fn delay_ms(self) -> usize {
        match self {
            Self::Js8 | Self::Js8Slow => 500,
            Self::Js8Fast => 200,
            Self::Js8Turbo => 100,
            _ => 0,
        }
    }
    fn timeout(self, max: u8) -> Duration {
        Duration::from_secs(match self {
            Self::Js8 => 14,
            Self::Js8Fast => 9,
            Self::Js8Turbo => 5,
            Self::Js8Slow => 28,
            _ => max as u64,
        })
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Request {
    pub profile: Profile,
    pub message: String,
    pub dial_hz: i64,
    pub max_seconds: u8,
    pub reply_to_utc: Option<String>,
}

pub struct Waveform {
    profile: Profile,
    frames: Vec<Vec<f32>>,
    watchdog: Duration,
    pub decoded: String,
    first_odd: Option<bool>,
}

const RATE: usize = 12_000;
const ANCHOR: OffsetDateTime = datetime!(2026-12-04 12:00 UTC);

impl Request {
    pub fn validate(&self, settings: &Settings) -> Result<()> {
        let tx = &settings.transmit;
        let station = &settings.station;
        if !crate::reporter::valid_call(&station.call) {
            return Err(text::NOT_ENABLED_OR_NO_CALL.into());
        }
        if !(1..=60).contains(&self.max_seconds) || tx.offset_hz != 1500 {
            return Err("Use 1500 Hz audio and a continuous limit of 1 to 60 seconds.".into());
        }
        // The common guard includes 200 Hz of margin. Reserve a further
        // half-channel for wide Olivia profiles on either sideband.
        let extra = self
            .profile
            .olivia()
            .map_or(0, |(_, width)| width as u16 / 2);
        if !transmit_band_allowed(station.iaru_region, self.dial_hz, tx.offset_hz + extra) {
            return Err(text::BAND_UNAVAILABLE.into());
        }
        if self.message.trim().is_empty()
            || self.message.len() > 120
            || !self
                .message
                .bytes()
                .all(|b| b.is_ascii_graphic() || b == b' ')
        {
            return Err(text::INVALID_MESSAGE.into());
        }
        self.first_odd(settings)?;
        Ok(())
    }

    fn first_odd(&self, settings: &Settings) -> Result<Option<bool>> {
        let period = self.profile.mode().period_nanos();
        let cq = self
            .message
            .split_ascii_whitespace()
            .next()
            .is_some_and(|s| s.eq_ignore_ascii_case("CQ"));
        if let Some(observed) = &self.reply_to_utc {
            if period == 0 || cq {
                return Err("Only JS8 replies take an observed slot.".into());
            }
            let stamp =
                OffsetDateTime::parse(observed, &time::format_description::well_known::Rfc3339)?
                    .unix_timestamp_nanos();
            if stamp.rem_euclid(period) != 0 {
                return Err("Observed UTC is not a JS8 slot boundary.".into());
            }
            return Ok(Some(stamp.div_euclid(period).rem_euclid(2) == 0));
        }
        Ok((cq && period > 0).then_some(matches!(
            settings.transmit.parity,
            crate::settings::TransmitParity::Odd
        )))
    }

    /// Refuse a changed, incomplete or undecodable payload before any send.
    pub fn generate(&self, settings: &Settings, cancel: &Cancel) -> Result<Waveform> {
        self.validate(settings)?;
        if cancel.is_cancelled() {
            return Err(Cancelled.into());
        }
        let mode = self.profile.mode();
        let call = &settings.station.call;
        let message = if self.profile.olivia().is_some() {
            self.message.clone()
        } else {
            self.message.to_ascii_uppercase()
        };
        let mut frames = if let Some((tones, width)) = self.profile.olivia() {
            vec![codec::olivia(tones, width, &message)?]
        } else if mode == Mode::Rtty {
            vec![codec::rtty(&message)?]
        } else {
            codec::js8(mode, call, &message, cancel)?
        };
        let watchdog = self
            .profile
            .timeout(self.max_seconds)
            .min(Duration::from_secs(
                settings.transmit.watchdog_seconds.into(),
            ));
        for samples in &mut frames {
            if duration(samples) + Duration::from_millis(200) >= watchdog {
                return Err("Message exceeds the transmit limit or watchdog.".into());
            }
            let last = samples.len() - 1;
            for (i, sample) in samples.iter_mut().enumerate() {
                let ramp =
                    (i.min(last - i).min(60) as f32 / 60. * std::f32::consts::FRAC_PI_2).sin();
                *sample *= settings.transmit.level * ramp * ramp;
            }
            if !valid_waveform(samples) {
                return Err(text::INVALID_MESSAGE.into());
            }
        }
        let mut wave = Waveform {
            profile: self.profile,
            frames,
            watchdog,
            decoded: String::new(),
            first_odd: self.first_odd(settings)?,
        };
        let decoded = wave.decode(&wave.pcm(), cancel)?;
        let is_cq = mode.js8_speed().is_some()
            && message.starts_with("CQ ")
            && decoded.trim_end() == format!("{call}: @ALLCALL {message}");
        if !is_cq
            && decoded != message
            && !(mode.js8_speed().is_some() && decoded.trim_end() == format!("{call}: {message}"))
        {
            return Err("Decoded text did not match the message.".into());
        }
        wave.decoded = decoded;
        Ok(wave)
    }
}

fn duration(samples: &[f32]) -> Duration {
    Duration::from_secs_f64(samples.len() as f64 / RATE as f64)
}

impl Waveform {
    pub fn watchdog(&self) -> Duration {
        self.watchdog
    }
    pub fn first_frame(&self) -> &[f32] {
        &self.frames[0]
    }

    fn pcm(&self) -> Vec<i16> {
        let slot = self.profile.mode().frames_per_slot();
        let mut pcm = Vec::new();
        for frame in &self.frames {
            let start = pcm.len();
            pcm.resize(start + self.profile.delay_ms() * 12, 0);
            pcm.extend(frame.iter().map(|v| (v * 32767.).round() as i16));
            if slot > 0 {
                pcm.resize(start + slot, 0);
            }
        }
        pcm
    }
    pub fn write_wav(&self, writer: impl Write + Seek) -> Result<()> {
        let mut wav = hound::WavWriter::new(
            writer,
            hound::WavSpec {
                sample_rate: RATE as u32,
                channels: 1,
                bits_per_sample: 16,
                sample_format: hound::SampleFormat::Int,
            },
        )?;
        for sample in self.pcm() {
            wav.write_sample(sample)?;
        }
        wav.finalize()?;
        Ok(())
    }

    fn decode(&self, pcm: &[i16], cancel: &Cancel) -> Result<String> {
        let mode = self.profile.mode();
        if mode.js8_speed().is_some() {
            let mut backend = Js8Backend::with_cancel(mode, "loopback".into(), 0, cancel)?;
            let mut records = Vec::new();
            for (i, frame) in pcm.chunks(mode.frames_per_slot()).enumerate() {
                let utc =
                    ANCHOR + time::Duration::nanoseconds((i as i128 * mode.period_nanos()) as i64);
                let slot = backend.decode_slot(
                    Slot {
                        utc,
                        pcm: frame.to_vec(),
                        clipped: 0,
                    },
                    cancel,
                )?;
                if !slot.rejections.is_empty() {
                    return Err("JS8 checksum failed.".into());
                }
                records.extend(slot.decodes);
            }
            if records.len() != 1
                || !records[0]
                    .js8
                    .as_ref()
                    .is_some_and(|meta| meta.complete && meta.frames.len() == self.frames.len())
            {
                return Err("JS8 message incomplete or ambiguous.".into());
            }
            return Ok(records.remove(0).message);
        }
        let mut decoder = TextDecoder::new(mode, ANCHOR)?;
        let mut text = String::new();
        for (i, block) in pcm.chunks(4096).enumerate() {
            if cancel.is_cancelled() {
                return Err(Cancelled.into());
            }
            for event in decoder.push(AudioBlock {
                first_index: (i * 4096) as u64,
                rate_hz: RATE as u32,
                mono: block.iter().map(|&v| v as f32 / 32768.).collect(),
            })? {
                text.push_str(&event.text);
            }
        }
        Ok(text)
    }
}

#[cfg(test)]
mod tests;
