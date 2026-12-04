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
