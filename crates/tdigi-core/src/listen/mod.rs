//! Receive-only software VFO and speaker PCM. Independent of decoder DSP.
mod audio;
mod dsp;
#[cfg(feature = "audio-output")]
pub mod output;

pub use audio::{AudioSink, AudioSinkStats, NullSink, WavSink, WriteReport};
pub use dsp::Demodulator;

use crate::{Result, source::validate_rate};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum ListenMode {
    Am,
    Nfm,
    Wfm,
    Usb,
    Lsb,
    Cw,
}

impl ListenMode {
    pub fn step_hz(self) -> i64 {
        match self {
            Self::Am => 1_000,
            Self::Nfm => 2_500,
            Self::Wfm => 50_000,
            Self::Usb | Self::Lsb => 100,
            Self::Cw => 10,
        }
    }

    pub fn channel_rate(self, source_rate: u32) -> u32 {
        source_rate.min(match self {
            Self::Am => 24_000,
            Self::Nfm => 48_000,
            Self::Wfm => 256_000,
            Self::Usb | Self::Lsb | Self::Cw => 12_000,
        })
    }

    fn transition_hz(self) -> i32 {
        match self {
            Self::Am => 800,
            Self::Nfm => 1_200,
            Self::Wfm => 17_000,
            Self::Usb | Self::Lsb | Self::Cw => 100,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VfoPlan {
    pub dial_hz: i64,
    pub mode: ListenMode,
    /// Signed passband edges relative to the listening dial, in Hz.
    pub low_hz: i32,
    pub high_hz: i32,
    pub bfo_hz: u32,
    pub volume: f32,
    pub agc: bool,
    pub squelch_db: Option<f32>,
    pub deemphasis_us: u32,
}

impl VfoPlan {
    pub fn new(dial_hz: i64, mode: ListenMode) -> Self {
        let (low_hz, high_hz) = match mode {
            ListenMode::Am => (-5_000, 5_000),
            ListenMode::Nfm => (-6_250, 6_250),
            ListenMode::Wfm => (-90_000, 90_000),
            ListenMode::Usb => (300, 2_700),
            ListenMode::Lsb => (-2_700, -300),
            ListenMode::Cw => (-250, 250),
        };
        Self {
            dial_hz,
            mode,
            low_hz,
            high_hz,
            bfo_hz: 700,
            volume: 0.5,
            agc: !matches!(mode, ListenMode::Wfm | ListenMode::Nfm),
            squelch_db: None,
            deemphasis_us: 50,
        }
    }

    /// Fit the default AM or NFM filter to a centered signal at a supported rate.
    /// An explicit dial still needs to fit the recording without shifting it.
    pub fn default_for_rate(dial_hz: i64, mode: ListenMode, rate_hz: u32) -> Self {
        let mut plan = Self::new(dial_hz, mode);
        let min_rate = match mode {
            ListenMode::Am => 12_000,
            ListenMode::Nfm => 15_000,
            _ => return plan,
        };
        if rate_hz >= min_rate {
            let half = crate::radio::usable_half_width(rate_hz) as i32 - mode.transition_hz();
            plan.high_hz = plan.high_hz.min(half);
            plan.low_hz = -plan.high_hz;
        }
        plan
    }

    pub fn validate(&self, rate_hz: u32) -> Result<()> {
        validate_rate(rate_hz)?;
        let low = i64::from(self.low_hz);
        let high = i64::from(self.high_hz);
        let width = high - low;
        let symmetric = low == -high;
        let valid_edges = match self.mode {
            ListenMode::Am => symmetric && (4_000..=16_000).contains(&width),
            ListenMode::Nfm => symmetric && (8_000..=20_000).contains(&width),
            ListenMode::Wfm => symmetric && (140_000..=180_000).contains(&width),
            ListenMode::Usb => low >= 100 && high <= 3_600 && width >= 300,
            ListenMode::Lsb => low >= -3_600 && high <= -100 && width >= 300,
            ListenMode::Cw => symmetric && (100..=1_000).contains(&width),
        };
        if !valid_edges {
            return Err("invalid listening passband".into());
        }
        if !self.volume.is_finite()
            || !(0.0..=1.0).contains(&self.volume)
            || self
                .squelch_db
                .is_some_and(|db| !(-160.0..=0.0).contains(&db))
            || !(400..=900).contains(&self.bfo_hz)
            || !matches!(self.deemphasis_us, 50 | 75)
            || self.dial_hz <= 0
        {
            return Err("invalid listening controls".into());
        }
        if self.mode == ListenMode::Wfm && rate_hz < 240_000 {
            return Err("WFM requires at least 240 kS/s".into());
        }
        let half_channel = i64::from(self.mode.channel_rate(rate_hz)) / 2;
        let guard = i64::from(self.mode.transition_hz());
        if low - guard < -half_channel || high + guard > half_channel {
            return Err("listening passband exceeds available IQ bandwidth".into());
        }
        let (low_hz, high_hz) = self.footprint()?;
        if !crate::radio::valid_rf_edges(low_hz, high_hz) {
            return Err("VFO passband outside usable RF span".into());
        }
        Ok(())
    }

    /// Entire RF footprint, including transition, as absolute integer Hz.
    pub fn footprint(&self) -> Result<(i64, i64)> {
        let guard = i64::from(self.mode.transition_hz());
        Ok((
            self.dial_hz
                .checked_add(i64::from(self.low_hz) - guard)
                .ok_or("listening frequency overflow")?,
            self.dial_hz
                .checked_add(i64::from(self.high_hz) + guard)
                .ok_or("listening frequency overflow")?,
        ))
    }

    /// Conservative usable span; the outer 5% at either edge is not qualified.
    pub fn fits(&self, rf_center_hz: i64, rate_hz: u32) -> bool {
        if self.validate(rate_hz).is_err() {
            return false;
        }
        let (low, high) = match self.footprint() {
            Ok(edges) => edges,
            Err(_) => return false,
        };
        let half_width = crate::radio::usable_half_width(rate_hz);
        low >= rf_center_hz.saturating_sub(half_width)
            && high <= rf_center_hz.saturating_add(half_width)
    }
}

#[cfg(test)]
mod tests;
