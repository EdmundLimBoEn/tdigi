//! Real-audio streaming Morse receiver. No transmitter or external process.
#[cfg(all(test, target_os = "linux", target_pointer_width = "64"))]
mod shootout;
mod table;
#[cfg(test)]
mod tests;
mod vail;

use crate::{
    Result,
    slice::{AUDIO_RATE_HZ, AudioBlock},
};
use num_complex::Complex32;
use rustfft::{Fft, FftPlanner};
use std::{collections::VecDeque, f32::consts::TAU, sync::Arc};
use time::{Duration, OffsetDateTime};

const FFT: usize = 512;
const WINDOW: usize = 240;
const HOP: usize = 60;
const HOP_MS: f32 = 5.0;
const BIN_HZ: f32 = AUDIO_RATE_HZ as f32 / FFT as f32;
const MIN_DIT: f32 = 24.0;
const MAX_DIT: f32 = 240.0;
const CHAR_GAP_DITS: f32 = 2.0;
const TRAILING_GAP_DITS: f32 = 2.2;
const MIN_RATIO: f32 = 13.0;
// Peak-bin power / mean out-of-lobe noise-bin power (a tone SNR proxy).
const SQUELCH_OPEN_RATIO: f32 = 40.0;
const SQUELCH_HOLD_RATIO: f32 = 24.0;
const SQUELCH_HOLD_SAMPLES: u64 = 2 * AUDIO_RATE_HZ as u64;
const MIN_CHAR_CONFIDENCE: f32 = 0.05;

#[derive(Debug, Clone, PartialEq)]
pub struct CwEvent {
    pub utc: OffsetDateTime,
    /// UTC of the first mark, distinct from the character-end timestamp.
    pub mark_start_utc: OffsetDateTime,
    pub tone_hz: f32,
    pub wpm: f32,
    /// Signal and timing quality heuristic, not a calibrated probability.
    pub confidence: f32,
    pub text: String,
}

pub(crate) enum CwReceiver {
    Native(Box<CwDecoder>),
    Vail(vail::Vail),
}

impl CwReceiver {
    pub(crate) fn new(anchor: OffsetDateTime, decoder: &str) -> Result<Self> {
        match decoder {
            "cw" => Ok(Self::Native(Box::new(CwDecoder::new(anchor)))),
            "vail" => Ok(Self::Vail(vail::Vail::new(anchor)?)),
            _ => Err("unknown CW decoder".into()),
        }
    }

    pub(crate) fn push(&mut self, audio: AudioBlock) -> Result<Vec<CwEvent>> {
        match self {
            Self::Native(rx) => rx.push(audio),
            Self::Vail(rx) => rx.push(audio),
        }
    }

    pub(crate) fn finish_replay(&mut self, events: &mut Vec<CwEvent>) {
        match self {
            Self::Native(rx) => rx.finish_replay(events),
            Self::Vail(rx) => rx.finish_replay(events),
        }
    }
}

/// Decoder for contiguous 12 kHz USB audio. Recreate on capture discontinuity.
pub struct CwDecoder {
    anchor: OffsetDateTime,
    min_hz: f32,
    max_hz: f32,
    next_index: u64,
    input: VecDeque<f32>,
    window: [f32; WINDOW],
    fft: Arc<dyn Fft<f32>>,
    bins: Vec<Complex32>,
    scratch: Vec<Complex32>,
    tone: Option<f32>,
    peak: f32,
    clock: Timing,
    stable: bool,
    candidate: bool,
    candidate_frames: u32,
    run_start: u64,
    run_quality: f32,
    run_confirmed: bool,
    squelch: Squelch,
    last_mark: u64,
}

impl CwDecoder {
    pub fn new(anchor: OffsetDateTime) -> Self {
        Self::with_window(anchor, 350.0, 1100.0).expect("valid default CW search window")
    }

    pub fn with_window(anchor: OffsetDateTime, min_hz: f32, max_hz: f32) -> Result<Self> {
        if !(200.0..=2900.0).contains(&min_hz) || !(min_hz + BIN_HZ..=3000.0).contains(&max_hz) {
            return Err("invalid CW tone window".into());
        }
        let fft = FftPlanner::new().plan_fft_forward(FFT);
        let scratch = vec![Complex32::default(); fft.get_inplace_scratch_len()];
        Ok(Self {
            anchor,
            min_hz,
            max_hz,
            next_index: 0,
            input: VecDeque::with_capacity(WINDOW),
            window: std::array::from_fn(|i| {
                0.5 - 0.5 * (TAU * i as f32 / (WINDOW - 1) as f32).cos()
            }),
            fft,
            bins: vec![Complex32::default(); FFT],
            scratch,
            tone: None,
            peak: 0.0,
            clock: Timing::default(),
            stable: false,
            candidate: false,
            candidate_frames: 0,
            run_start: 0,
            run_quality: 1.0,
            run_confirmed: false,
            squelch: Squelch::default(),
            last_mark: 0,
        })
    }

    pub fn push(&mut self, audio: AudioBlock) -> Result<Vec<CwEvent>> {
        if audio.rate_hz != AUDIO_RATE_HZ || audio.first_index != self.next_index {
            return Err("CW requires contiguous 12 kHz audio".into());
        }
        if audio.mono.iter().any(|x| !x.is_finite()) {
            return Err("nonfinite CW audio".into());
        }
        self.next_index
            .checked_add(audio.mono.len() as u64)
            .ok_or("CW audio timeline overflow")?;
        let mut events = Vec::new();
        for sample in audio.mono {
            self.input.push_back(sample);
            self.next_index += 1;
            if self.input.len() == WINDOW {
                let index = self.next_index - WINDOW as u64 / 2;
                self.frame(index, &mut events);
                self.input.drain(..HOP);
            }
        }
        Ok(events)
    }

    pub(crate) fn finish_replay(&mut self, events: &mut Vec<CwEvent>) {
        if self.stable || self.candidate {
            return;
        }
        // Each quiet frame covers one hop. Even the last hop is fully
        // captured, since the window extends two hops past its centre.
        let quiet_ms = self.candidate_frames as f32 * HOP_MS;
        if let Some(dit) = self.clock.short_replay_dit(quiet_ms) {
            self.clock.acquire(dit, self.anchor, events);
            self.clock.emit(self.anchor, events);
        }
    }

    fn frame(&mut self, index: u64, events: &mut Vec<CwEvent>) {
        for ((z, x), w) in self.bins.iter_mut().zip(&self.input).zip(&self.window) {
            *z = Complex32::new(x * w, 0.0);
        }
        self.bins[WINDOW..].fill(Complex32::default());
        self.fft
            .process_with_scratch(&mut self.bins, &mut self.scratch);
        let power = |k: usize| self.bins[k].norm_sqr();
        if self.tone.is_some()
            && index.saturating_sub(self.last_mark) > 2 * u64::from(AUDIO_RATE_HZ)
            && !self.stable
            && !self.candidate
        {
            self.tone = None;
            self.peak = 0.0;
            self.clock.reset_acquisition();
            self.squelch = Squelch::default();
        }
        let (lo, hi) = match self.tone {
            Some(hz) => ((hz - 85.0).max(self.min_hz), (hz + 85.0).min(self.max_hz)),
            None => (self.min_hz, self.max_hz),
        };
        // Include the adjacent bins at the search boundary for interpolation.
        let k = ((lo / BIN_HZ).floor() as usize..=(hi / BIN_HZ).ceil() as usize)
            .max_by(|a, b| power(*a).total_cmp(&power(*b)))
            .unwrap();
        let p = power(k);
        let left = power(k - 1).max(1e-30).ln();
        let mid = p.max(1e-30).ln();
        let right = power(k + 1).max(1e-30).ln();
        let delta = (0.5 * (left - right) / (left - 2.0 * mid + right)).clamp(-0.5, 0.5);
        let hz = (k as f32 + if delta.is_finite() { delta } else { 0.0 }) * BIN_HZ;
        // Estimate broadband noise separately from the main lobe.
        let mut sum = 0.0;
        let mut count = 0;
        for i in 5usize..=135 {
            if i.abs_diff(k) > 5 {
                sum += power(i);
                count += 1;
            }
        }
        let ratio = p / (sum / count as f32).max(1e-20);
        self.peak *= 0.993;
        let marked =
            hz >= self.min_hz && hz <= self.max_hz && ratio >= MIN_RATIO && p >= self.peak * 0.20;
        let confirmed = self.squelch.update(index, ratio, marked);
        if marked {
            self.peak = self.peak.max(p);
            self.tone = Some(self.tone.map_or(hz, |old| old * 0.90 + hz * 0.10));
            if self.stable || self.candidate {
                self.last_mark = index;
            }
        } else if self.last_mark == 0 && !self.stable {
            self.tone = None;
            self.peak = 0.0;
        }
        if marked != self.candidate {
            self.candidate = marked;
            self.candidate_frames = 1;
        } else {
            self.candidate_frames = self.candidate_frames.saturating_add(1);
        }
        let quality = ((ratio / MIN_RATIO).ln() / 2.0).clamp(0.0, 1.0);
        if self.candidate_frames == 2 && self.candidate != self.stable {
            let edge = index - HOP as u64;
            let pulse = Pulse {
                mark: self.stable,
                ms: (edge - self.run_start) as f32 * HOP_MS / HOP as f32,
                start: self.run_start,
                end: edge,
                quality: self.run_quality,
                confirmed: self.run_confirmed,
                tone: self.tone.unwrap_or(hz),
            };
            self.clock.advance(pulse, self.anchor, events);
            self.stable = self.candidate;
            self.run_start = edge;
            self.run_quality = quality;
            self.run_confirmed = confirmed;
        }
        if self.stable && marked {
            self.run_quality = self.run_quality.max(quality);
            self.run_confirmed |= confirmed;
        }
        if !self.stable && !self.candidate {
            let silence = (index - self.run_start) as f32 * HOP_MS / HOP as f32;
            self.clock.silence(silence, self.anchor, events);
        }
    }
}

#[derive(Default)]
struct Squelch {
    qualifying_frames: u8,
    last_confirmed: Option<u64>,
}

impl Squelch {
    fn open(&self, index: u64) -> bool {
        self.last_confirmed
            .is_some_and(|last| index - last <= SQUELCH_HOLD_SAMPLES)
    }

    fn update(&mut self, index: u64, ratio: f32, marked: bool) -> bool {
        let threshold = if self.open(index) {
            SQUELCH_HOLD_RATIO
        } else {
            SQUELCH_OPEN_RATIO
        };
        if marked && ratio >= threshold {
            self.qualifying_frames = self.qualifying_frames.saturating_add(1);
            if self.qualifying_frames >= 3 {
                self.last_confirmed = Some(index);
                return true;
            }
        } else {
            self.qualifying_frames = 0;
        }
        false
    }
}

#[derive(Clone, Copy)]
struct Pulse {
    mark: bool,
    ms: f32,
    start: u64,
    end: u64,
    quality: f32,
    confirmed: bool,
    tone: f32,
}

#[derive(Default)]
struct Timing {
    #[cfg(test)]
    forced_dit: Option<f32>,
    #[cfg(test)]
    bypass_gate: bool,
    observations: VecDeque<Pulse>,
    pending: Vec<Pulse>,
    lead_ms: f32,
    dit: Option<f32>,
    pattern: String,
    word_pending: bool,
    has_text: bool,
    first: Option<Pulse>,
    last: Option<Pulse>,
    confidence: f32,
    confirmed: bool,
}

impl Timing {
    fn reset_acquisition(&mut self) {
        self.observations.clear();
        self.pending.clear();
        self.dit = None;
        self.pattern.clear();
        self.first = None;
        self.last = None;
        self.confidence = 0.0;
        self.confirmed = false;
        // Silence already committed the last symbol and marked the word boundary.
    }

    fn advance(&mut self, pulse: Pulse, anchor: OffsetDateTime, out: &mut Vec<CwEvent>) {
        if pulse.mark && !(12.0..=850.0).contains(&pulse.ms) {
            self.pattern.clear();
            self.pending.clear();
            self.observations.clear();
            self.dit = None;
            return;
        }
        if !pulse.mark && self.observations.is_empty() {
            self.lead_ms = pulse.ms;
            return;
        }
        if pulse.mark || pulse.ms < 1700.0 {
            self.observations.push_back(pulse);
            if self.observations.len() > 32 {
                self.observations.pop_front();
            }
        }
        if self.dit.is_none() {
            self.pending.push(pulse);
            if self.observations.iter().filter(|p| p.mark).count() >= 4 {
                self.acquire(self.estimate(), anchor, out);
            }
        } else {
            self.dit = Some(self.estimate());
            self.consume(pulse, anchor, out);
        }
    }

    fn estimate(&self) -> f32 {
        #[cfg(test)]
        if let Some(dit) = self.forced_dit {
            return dit;
        }
        // Quantize against the standard 1/3/7-unit duration lattice, fitting
        // both marks and spaces rather than assuming the shortest mark is a dit.
        let score = |dit: f32| {
            self.observations
                .iter()
                .map(|p| {
                    let n = p.ms / dit;
                    let targets: &[f32] = if p.mark {
                        &[1.0, 3.0]
                    } else {
                        &[1.0, 3.0, 7.0]
                    };
                    if !p.mark && n > 8.0 {
                        return 0.2;
                    }
                    targets
                        .iter()
                        .map(|t| ((n - t) / t.sqrt()).powi(2))
                        .fold(4.0, f32::min)
                })
                .sum::<f32>()
                + self.dit.map_or(0.0, |old| 0.3 * (dit / old - 1.0).powi(2))
        };
        (MIN_DIT as u32..=MAX_DIT as u32)
            .map(|d| d as f32)
            .min_by(|a, b| score(*a).total_cmp(&score(*b)))
            .unwrap()
    }

    fn short_replay_dit(&self, quiet_ms: f32) -> Option<f32> {
        // A lone mark cannot establish speed. Require a mark, a gap and a mark.
        if self.pending.len() < 3 {
            return None;
        }
        let dit = self.estimate();
        // Both ends must be delimited. Starting in the first gap of K looks like A.
        if self.lead_ms < CHAR_GAP_DITS * dit || quiet_ms < TRAILING_GAP_DITS * dit {
            return None;
        }
        // With fewer than four marks, require confirmed tones and both timing
        // lengths. Equal runs alone could be dits or dahs at a different speed.
        let mut short = false;
        let mut long = false;
        // Allow a quarter dit, with room for a frame hop at each edge.
        let tolerance = (0.25 * dit).max(2.0 * HOP_MS);
        for p in &self.pending {
            let units = (p.ms / dit).round();
            // The timing search rounds each dit to a whole millisecond.
            let rounding_ms = 0.5 * units;
            if (p.mark && !p.confirmed) || (p.ms - units * dit).abs() > tolerance + rounding_ms {
                return None;
            }
            match units as u32 {
                1 => short = true,
                3 => long = true,
                7 if !p.mark => {}
                _ => return None,
            }
        }
        (short && long).then_some(dit)
    }

    fn acquire(&mut self, dit: f32, anchor: OffsetDateTime, out: &mut Vec<CwEvent>) {
        self.dit = Some(dit);
        for p in std::mem::take(&mut self.pending) {
            self.consume(p, anchor, out);
        }
    }

    fn silence(&mut self, ms: f32, anchor: OffsetDateTime, out: &mut Vec<CwEvent>) {
        if self.dit.is_none() && !self.pending.is_empty() && ms >= 3.0 * MAX_DIT {
            self.acquire(self.estimate(), anchor, out);
        }
        if let Some(dit) = self.dit {
            if ms >= TRAILING_GAP_DITS * dit {
                self.emit(anchor, out);
            }
            if ms >= 5.0 * dit && self.has_text {
                self.word_pending = true;
            }
        }
    }

    fn consume(&mut self, p: Pulse, anchor: OffsetDateTime, out: &mut Vec<CwEvent>) {
        let n = p.ms / self.dit.unwrap();
        if p.mark {
            let target = if n < 2.0 { 1.0 } else { 3.0 };
            if self.pattern.is_empty() {
                self.first = Some(p);
                self.confidence = 1.0;
                self.confirmed = false;
            }
            self.confirmed |= p.confirmed;
            self.confidence = self.confidence.min(
                p.quality
                    .min((1.0 - (n - target).abs() / target).clamp(0.0, 1.0)),
            );
            if self.pattern.len() < 10 {
                self.pattern.push(if target == 1.0 { '.' } else { '-' });
            }
            self.last = Some(p);
        } else if n >= CHAR_GAP_DITS {
            self.emit(anchor, out);
            self.word_pending |= n >= 5.0 && self.has_text;
        }
    }

    fn emit(&mut self, anchor: OffsetDateTime, out: &mut Vec<CwEvent>) {
        if self.pattern.is_empty() {
            return;
        }
        let accepted = self.confirmed && self.confidence >= MIN_CHAR_CONFIDENCE;
        #[cfg(test)]
        let accepted = accepted || self.bypass_gate;
        if accepted
            && let Some((_, text)) = table::TABLE.iter().find(|(code, _)| *code == self.pattern)
        {
            let first = self.first.unwrap();
            if self.word_pending && self.has_text {
                self.event(first, first.start, " ", 1.0, anchor, out);
                self.word_pending = false;
            }
            self.event(
                self.last.unwrap(),
                first.start,
                text,
                self.confidence,
                anchor,
                out,
            );
            self.has_text = true;
        }
        self.pattern.clear();
    }

    fn event(
        &self,
        p: Pulse,
        start: u64,
        text: &str,
        confidence: f32,
        anchor: OffsetDateTime,
        out: &mut Vec<CwEvent>,
    ) {
        out.push(CwEvent {
            utc: anchor + Duration::seconds_f64(p.end as f64 / f64::from(AUDIO_RATE_HZ)),
            mark_start_utc: anchor + Duration::seconds_f64(start as f64 / f64::from(AUDIO_RATE_HZ)),
            text: text.to_owned(),
            tone_hz: p.tone,
            wpm: 1200.0 / self.dit.unwrap(),
            confidence,
        });
    }
}
