//! Opt-in, sample-driven spectrum of the original complex IQ.
use num_complex::Complex32;
use rustfft::{Fft, FftPlanner};
use std::{f32::consts::TAU, sync::Arc};

pub const BINS: usize = 2048;

pub struct Spectrum {
    fft: Arc<dyn Fft<f32>>,
    window: [f32; BINS],
    normalization: f32,
    buffer: Vec<Complex32>,
    scratch: Vec<Complex32>,
    power: [f32; BINS],
    filled: usize,
    skip: usize,
    stride: usize,
    initialized: bool,
}

pub fn bin_hz(center: i64, rate: u32, bin: usize) -> f64 {
    center as f64 + (bin as f64 - BINS as f64 / 2.0) * f64::from(rate) / BINS as f64
}

impl Spectrum {
    pub fn new(rate: u32) -> Self {
        let fft = FftPlanner::new().plan_fft_forward(BINS);
        let window =
            std::array::from_fn(|i| 0.5 - 0.5 * (TAU * i as f32 / (BINS - 1) as f32).cos());
        let normalization = window.iter().sum::<f32>().powi(2);
        Self {
            scratch: vec![Complex32::default(); fft.get_inplace_scratch_len()],
            fft,
            window,
            normalization,
            buffer: vec![Complex32::default(); BINS],
            power: [0.0; BINS],
            filled: 0,
            skip: 0,
            stride: BINS.max(rate as usize / 8),
            initialized: false,
        }
    }

    pub fn reset(&mut self, rate: u32) {
        self.filled = 0;
        self.skip = 0;
        self.stride = BINS.max(rate as usize / 8);
        self.initialized = false;
    }

    /// Number of IQ pairs between the starts of successive FFT windows.
    pub fn stride_samples(&self) -> usize {
        self.stride
    }

    pub fn push(&mut self, mut samples: &[Complex32], mut emit: impl FnMut([u8; BINS])) {
        while !samples.is_empty() {
            if self.skip != 0 {
                let skip = self.skip.min(samples.len());
                self.skip -= skip;
                samples = &samples[skip..];
                continue;
            }
            let count = (BINS - self.filled).min(samples.len());
            self.buffer[self.filled..self.filled + count].copy_from_slice(&samples[..count]);
            self.filled += count;
            samples = &samples[count..];
            if self.filled != BINS {
                continue;
            }
            for (sample, weight) in self.buffer.iter_mut().zip(self.window) {
                *sample *= weight;
            }
            self.fft
                .process_with_scratch(&mut self.buffer, &mut self.scratch);
            let bytes = std::array::from_fn(|k| {
                let p = self.buffer[(k + BINS / 2) % BINS].norm_sqr() / self.normalization;
                self.power[k] = if self.initialized {
                    0.65 * self.power[k] + 0.35 * p
                } else {
                    p
                };
                let db = (10.0 * self.power[k].max(1e-11).log10()).clamp(-110.0, 0.0);
                ((db + 110.0) * 255.0 / 110.0).round() as u8
            });
            self.initialized = true;
            self.filled = 0;
            self.skip = self.stride - BINS;
            emit(bytes);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn tone(bin: i32, amplitude: f32) -> Vec<Complex32> {
        (0..BINS)
            .map(|i| Complex32::from_polar(amplitude, TAU * bin as f32 * i as f32 / BINS as f32))
            .collect()
    }
    #[test]
    fn coherent_tones_and_rf_mapping() {
        for offset in [-147, 93] {
            let mut spectrum = Spectrum::new(2_048_000);
            let signal = tone(offset, 1.0);
            let mut row = None;
            spectrum.push(&signal[..777], |r| row = Some(r));
            assert!(row.is_none());
            spectrum.push(&signal[777..], |r| row = Some(r));
            let row = row.unwrap();
            let bin = (1024 + offset) as usize;
            assert_eq!(row[bin], 255);
            assert_eq!(row.iter().position(|x| *x == 255), Some(bin));
            assert_eq!(
                bin_hz(14_050_000, 2_048_000, bin),
                f64::from(14_050_000 + offset * 1000)
            );
        }
    }
    #[test]
    fn stride_ema_and_reset() {
        let rate = 32_768;
        let mut spectrum = Spectrum::new(rate);
        let mut rows = Vec::new();
        spectrum.push(&tone(10, 1.0), |r| rows.push(r));
        spectrum.push(&tone(10, 0.0), |r| rows.push(r));
        assert_eq!(rows.len(), 1);
        spectrum.push(&tone(10, 0.0), |r| rows.push(r));
        let expected = ((110.0 + 10.0 * 0.65_f32.log10()) * 255.0 / 110.0).round() as u8;
        assert_eq!(rows[1][1034], expected);
        spectrum.reset(rate);
        spectrum.push(&tone(10, 0.0), |r| rows.push(r));
        assert_eq!(rows[2][1034], 0);
    }
}

/// Absolute RF viewport. Its revision is independent of the listening VFO.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScopeView {
    pub center_hz: f64,
    pub span_hz: f64,
    pub revision: u64,
}

impl ScopeView {
    pub fn full(center: i64, rate: u32) -> Self {
        Self {
            center_hz: center as f64,
            span_hz: f64::from(rate),
            revision: 0,
        }
    }

    pub fn clamped(self, source_center: i64, rate: u32) -> Self {
        let rate = f64::from(rate);
        let center = source_center as f64;
        let span_hz = if self.span_hz.is_finite() {
            self.span_hz.clamp(1_000.0_f64.min(rate), rate)
        } else {
            rate
        };
        let room = (rate - span_hz) / 2.0;
        let center_hz = if self.center_hz.is_finite() {
            self.center_hz.clamp(center - room, center + room)
        } else {
            center
        };
        Self {
            center_hz,
            span_hz,
            revision: self.revision,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpectrumMapping {
    pub first_bin_hz: f64,
    pub bin_hz: f64,
    pub view_low_hz: f64,
    pub view_high_hz: f64,
}

const HALF_BAND_TAPS: usize = 63;
const HALF_BAND_HISTORY: usize = HALF_BAND_TAPS.next_power_of_two();

/// Half-band Blackman FIR. Evaluate only nonzero coefficients, and only on
/// retained samples. This leaves the central 80% of each output band usable.
struct HalfBand {
    history: [Complex32; HALF_BAND_HISTORY],
    taps: Vec<(usize, f32)>,
    at: usize,
    odd: bool,
    filled: usize,
}

impl HalfBand {
    fn new() -> Self {
        let taps: Vec<_> = (0..HALF_BAND_TAPS)
            .filter_map(|n| {
                let x = n as i32 - (HALF_BAND_TAPS / 2) as i32;
                let impulse = if x == 0 {
                    0.5
                } else if x % 2 == 0 {
                    return None;
                } else {
                    (std::f32::consts::FRAC_PI_2 * x as f32).sin()
                        / (std::f32::consts::PI * x as f32)
                };
                let phase = TAU * n as f32 / (HALF_BAND_TAPS - 1) as f32;
                Some((
                    n,
                    impulse * (0.42 - 0.5 * phase.cos() + 0.08 * (2.0 * phase).cos()),
                ))
            })
            .collect();
        let sum = taps.iter().map(|(_, tap)| tap).sum::<f32>();
        Self {
            history: [Complex32::default(); HALF_BAND_HISTORY],
            taps: taps.into_iter().map(|(n, h)| (n, h / sum)).collect(),
            at: 0,
            odd: false,
            filled: 0,
        }
    }

    fn push(&mut self, sample: Complex32) -> Option<Complex32> {
        self.history[self.at] = sample;
        self.filled = (self.filled + 1).min(HALF_BAND_TAPS);
        self.odd = !self.odd;
        let output = if self.odd && self.filled == HALF_BAND_TAPS {
            let mut sum = Complex32::default();
            for &(n, h) in &self.taps {
                let index = self.at.wrapping_sub(n) % HALF_BAND_HISTORY;
                sum += self.history[index] * h;
            }
            Some(sum)
        } else {
            None
        };
        self.at = (self.at + 1) % HALF_BAND_HISTORY;
        output
    }
}

struct NarrowSpectrum {
    oscillator: Complex32,
    step: Complex32,
    since_normalized: u16,
    stages: Vec<HalfBand>,
    fft: Arc<dyn Fft<f32>>,
    window: Vec<f32>,
    normalization: f32,
    buffer: Vec<Complex32>,
    scratch: Vec<Complex32>,
    power: Vec<f32>,
    filled: usize,
    skip_input: usize,
    warmup: usize,
    stride: usize,
    initialized: bool,
}

impl NarrowSpectrum {
    fn new(rate: u32, offset_hz: f64, stages: usize, channel_rate: f64, bins: usize) -> Self {
        let fft = FftPlanner::new().plan_fft_forward(bins);
        let window: Vec<_> = (0..bins)
            .map(|i| 0.5 - 0.5 * (TAU * i as f32 / (bins - 1) as f32).cos())
            .collect();
        let normalization = window.iter().sum::<f32>().powi(2);
        Self {
            oscillator: Complex32::new(1.0, 0.0),
            step: Complex32::from_polar(
                1.0,
                (-std::f64::consts::TAU * offset_hz / f64::from(rate)) as f32,
            ),
            since_normalized: 0,
            stages: (0..stages).map(|_| HalfBand::new()).collect(),
            scratch: vec![Complex32::default(); fft.get_inplace_scratch_len()],
            fft,
            window,
            normalization,
            buffer: vec![Complex32::default(); bins],
            power: vec![0.0; bins],
            filled: 0,
            skip_input: 0,
            warmup: 0,
            stride: bins.max((channel_rate / 8.0).ceil() as usize),
            initialized: false,
        }
    }

    fn push(&mut self, samples: &[Complex32], mut emit: impl FnMut(Vec<u8>)) {
        let bins = self.buffer.len();
        'input: for &sample in samples {
            let mut sample = sample * self.oscillator;
            self.oscillator *= self.step;
            self.since_normalized += 1;
            if self.since_normalized == 512 {
                self.oscillator /= self.oscillator.norm();
                self.since_normalized = 0;
            }
            if self.skip_input != 0 {
                self.skip_input -= 1;
                continue;
            }
            for stage in &mut self.stages {
                let Some(next) = stage.push(sample) else {
                    continue 'input;
                };
                sample = next;
            }
            if self.warmup != 0 {
                self.warmup -= 1;
                continue;
            }
            self.buffer[self.filled] = sample * self.window[self.filled];
            self.filled += 1;
            if self.filled != bins {
                continue;
            }
            self.fft
                .process_with_scratch(&mut self.buffer, &mut self.scratch);
            let row = (0..bins)
                .map(|k| {
                    let power = self.buffer[(k + bins / 2) % bins].norm_sqr() / self.normalization;
                    self.power[k] = if self.initialized {
                        0.65 * self.power[k] + 0.35 * power
                    } else {
                        power
                    };
                    let db = (10.0 * self.power[k].max(1e-11).log10()).clamp(-110.0, 0.0);
                    ((db + 110.0) * 255.0 / 110.0).round() as u8
                })
                .collect();
            self.initialized = true;
            self.filled = 0;
            // For decimation D, the filters need (taps - 1) * (D - 1)
            // previous inputs. Keep that much history by running the last
            // taps - 1 outputs in the gap. Skip only whole groups of D
            // so the decimator phase and the oscillator stay aligned.
            let gap = self.stride - bins;
            self.warmup = gap.min(HALF_BAND_TAPS - 1);
            self.skip_input = (gap - self.warmup) << self.stages.len();
            emit(row);
        }
    }
}

enum ZoomEngine {
    Full(Box<Spectrum>),
    Narrow(NarrowSpectrum),
}

/// A zoom computes new, physically narrower FFT bins rather than enlarging
/// the full-span bitmap. Create a fresh instance on an RF or viewport change.
pub struct ZoomSpectrum {
    engine: ZoomEngine,
    mapping: SpectrumMapping,
    first: usize,
    end: usize,
}

impl ZoomSpectrum {
    pub fn new(source_center: i64, rate: u32, view: ScopeView) -> Self {
        let view = view.clamped(source_center, rate);
        let mut channel_rate = f64::from(rate);
        let mut stages = 0;
        while channel_rate / 2.0 >= 1.25 * view.span_hz {
            channel_rate /= 2.0;
            stages += 1;
        }
        let (engine, fft_center, bins) = if stages == 0 {
            // Near full span, use the original FFT and select its visible bins.
            (
                ZoomEngine::Full(Box::new(Spectrum::new(rate))),
                source_center as f64,
                BINS,
            )
        } else {
            let mut bins = 4096;
            while bins as f64 / channel_rate > 0.256 && bins > 256 {
                bins /= 2;
            }
            (
                ZoomEngine::Narrow(NarrowSpectrum::new(
                    rate,
                    view.center_hz - source_center as f64,
                    stages,
                    channel_rate,
                    bins,
                )),
                view.center_hz,
                bins,
            )
        };
        let bin_hz = channel_rate / bins as f64;
        let fft_low = fft_center - channel_rate / 2.0;
        let view_low_hz = view.center_hz - view.span_hz / 2.0;
        let view_high_hz = view.center_hz + view.span_hz / 2.0;
        let first = (((view_low_hz - fft_low) / bin_hz - 0.5).ceil() as usize).min(bins - 1);
        let end =
            (((view_high_hz - fft_low) / bin_hz + 0.5).ceil() as usize).clamp(first + 1, bins);
        Self {
            engine,
            mapping: SpectrumMapping {
                first_bin_hz: fft_low + first as f64 * bin_hz,
                bin_hz,
                view_low_hz,
                view_high_hz,
            },
            first,
            end,
        }
    }

    pub fn mapping(&self) -> SpectrumMapping {
        self.mapping
    }

    pub fn push(&mut self, samples: &[Complex32], mut emit: impl FnMut(Vec<u8>)) {
        let (first, end) = (self.first, self.end);
        match &mut self.engine {
            ZoomEngine::Full(full) => full.push(samples, |row| emit(row[first..end].to_vec())),
            ZoomEngine::Narrow(narrow) => {
                narrow.push(samples, |row| emit(row[first..end].to_vec()))
            }
        }
    }
}

#[cfg(test)]
mod zoom_tests {
    use super::*;

    #[test]
    fn zoom_resolves_tones_and_rejects_alias_at_both_rf_offsets() {
        let source_center = 14_050_000;
        for offset in [-200_000., 200_000.] {
            let rate = 2_048_000;
            let view = ScopeView {
                center_hz: source_center as f64 + offset,
                span_hz: 32_000.,
                revision: 1,
            };
            let mut zoom = ZoomSpectrum::new(source_center, rate, view);
            let map = zoom.mapping();
            assert_eq!(map.bin_hz, 15.625);
            let mut row = Vec::new();
            let mut full = Spectrum::new(rate);
            let mut coarse = [0; BINS];
            let iq: Vec<_> = (0..rate / 8)
                .map(|n| {
                    let tone = |amplitude, hz: f64| {
                        Complex32::from_polar(
                            amplitude,
                            (std::f64::consts::TAU * hz * f64::from(n) / f64::from(rate))
                                .rem_euclid(std::f64::consts::TAU)
                                as f32,
                        )
                    };
                    tone(0.3, offset + 156.25)
                        + tone(0.25, offset + 281.25)
                        + tone(0.4, offset + 65_000.)
                })
                .collect();
            for chunk in iq.chunks(1739) {
                full.push(chunk, |r| coarse = r);
                zoom.push(chunk, |r| row = r);
            }
            let idx =
                |hz: f64| ((view.center_hz + hz - map.first_bin_hz) / map.bin_hz).round() as usize;
            let a = idx(156.25_f64);
            let b = idx(281.25_f64);
            assert!(row[a] > 220 && row[b] > 220);
            assert!(row[a] > row[a - 1] && row[a] > row[a + 1]);
            assert!(row[b] > row[b - 1] && row[b] > row[b + 1]);
            assert_eq!(b - a, 8);
            assert!(row[idx(218.75_f64)] + 50 < row[a]);
            assert!(
                row[idx(1000.0_f64)] < 100,
                "aliased blocker: {}",
                row[idx(1000.0_f64)]
            );
            let coarse_center = ((source_center as f64 + offset - bin_hz(source_center, rate, 0))
                / 1000.)
                .round() as usize;
            assert!(coarse[coarse_center] > coarse[coarse_center - 1]);
            assert!(coarse[coarse_center] > coarse[coarse_center + 1]);

            // Deliberately remove the anti-alias taps. The same RF blocker
            // must become a strong +1 kHz ghost under this mutation.
            if offset > 0.0 {
                let mut mutant = ZoomSpectrum::new(source_center, rate, view);
                let ZoomEngine::Narrow(narrow) = &mut mutant.engine else {
                    panic!("crop-only FFT")
                };
                for stage in &mut narrow.stages {
                    stage.taps = vec![(0, 1.0)];
                }
                let mut aliased = Vec::new();
                mutant.push(&iq, |r| aliased = r);
                assert!(
                    aliased[idx(1000.0)] > 220,
                    "alias oracle failed to distinguish decimation without filtering"
                );
            }
        }
    }

    #[test]
    fn zoom_keeps_row_timing_and_rejects_tones_between_windows() {
        let rate = 512_064;
        let center = 83_000.0;
        let mut zoom = ZoomSpectrum::new(
            0,
            rate,
            ScopeView {
                center_hz: center,
                span_hz: 40_000.0,
                revision: 1,
            },
        );
        let map = zoom.mapping();
        let period = rate / 8;
        let mut rows = Vec::new();
        let mut delivered = Vec::new();
        // Alternate sides of the tuned frequency. A stronger carrier at
        // the centre is present only between the acquisition windows.
        for n in 0..3 * period {
            let (amplitude, offset) = if (35_000..62_000).contains(&(n % period)) {
                (1.0, 0.0)
            } else if n / period == 1 {
                (0.5, 64.0 * map.bin_hz)
            } else {
                (0.5, -64.0 * map.bin_hz)
            };
            let phase = std::f64::consts::TAU * (center + offset) * f64::from(n) / f64::from(rate);
            let iq =
                Complex32::from_polar(amplitude, phase.rem_euclid(std::f64::consts::TAU) as f32);
            zoom.push(&[iq], |row| {
                rows.push(row);
                delivered.push(n);
            });
        }
        assert_eq!(delivered.len(), 3);
        assert!(delivered.windows(2).all(|w| w[1] - w[0] == period));
        let bin = ((center - map.first_bin_hz) / map.bin_hz).round() as usize;
        for (i, row) in rows.iter().enumerate() {
            assert!(row[bin] < 50, "unexpected carrier in row {i}");
            let signal = if i == 1 { bin + 64 } else { bin - 64 };
            assert!(row[signal] > 220, "missing signal in row {i}");
        }
    }

    #[test]
    fn zoom_filter_history_matches_a_fresh_window_after_a_gap() {
        let rate = 512_064;
        let mut continuing = NarrowSpectrum::new(rate, 0.0, 3, 64_008.0, 4096);
        let mut fresh = NarrowSpectrum::new(rate, 0.0, 3, 64_008.0, 4096);
        let mut rows = 0;
        continuing.push(&vec![Complex32::new(0.5, -0.5); rate as usize / 8], |_| {
            rows += 1
        });
        assert_eq!(rows, 1);

        // With the oscillator at DC, the first windowed samples must be
        // identical even before the FFT, averaging and byte rounding.
        let start: Vec<_> = (0..512)
            .map(|i| Complex32::from_polar(0.25, i as f32 * 0.04))
            .collect();
        for chunk in start.chunks(37) {
            continuing.push(chunk, |_| panic!("early row"));
        }
        fresh.push(&start, |_| panic!("early row"));
        assert!(fresh.filled > 1);
        assert_eq!(
            &continuing.buffer[..continuing.filled],
            &fresh.buffer[..fresh.filled]
        );
    }

    #[test]
    fn viewport_clamps_and_honors_nonintegral_bin_mapping() {
        for side in [-1.0, 1.0] {
            let view = ScopeView {
                center_hz: 14_050_000.0 + side * 240_000.0,
                span_hz: 31_003.0,
                revision: 7,
            };
            let view = view.clamped(14_050_000, 250_050);
            let spectrum = ZoomSpectrum::new(14_050_000, 250_050, view);
            let m = spectrum.mapping();
            assert_eq!(view.revision, 7);
            assert_eq!(m.view_high_hz - m.view_low_hz, 31_003.0);
            assert!(m.view_low_hz >= 14_050_000.0 - 125_025.0);
            assert!(m.view_high_hz <= 14_050_000.0 + 125_025.0);
            assert!((m.first_bin_hz - m.view_low_hz).abs() <= m.bin_hz / 2.0);
        }
    }
}
