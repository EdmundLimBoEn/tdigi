//! Streaming receive-only IQ mixer, complex rate conversion, and single-sideband filter.

use std::f64::consts::{PI, TAU};

use num_complex::Complex32;
use rubato::{FftFixedInOut, Resampler};

use crate::{
    Result,
    source::{IqBlock, validate_iq_sample, validate_rate},
};

pub const AUDIO_RATE_HZ: u32 = 12_000;
pub(crate) const PASSBAND_HZ: i64 = 3_500;
const FIR_LEN: usize = 513;
const FIR_DELAY: usize = FIR_LEN / 2;

#[derive(Debug)]
pub struct AudioBlock {
    pub first_index: u64,
    pub rate_hz: u32,
    pub mono: Vec<f32>,
}

pub fn validate_channel(rate_hz: u32, offset_hz: i64) -> Result<()> {
    validate_passband(rate_hz, offset_hz, false)
}

pub(crate) fn validate_passband(rate_hz: u32, offset_hz: i64, lower: bool) -> Result<()> {
    validate_rate(rate_hz)?;
    let nyquist = i64::from(rate_hz) / 2;
    // Leave room for the passband and transition on the side carrying the signal.
    if lower {
        if !(-nyquist + PASSBAND_HZ..=nyquist).contains(&offset_hz) {
            return Err("LSB slice must fit within source Nyquist limits".into());
        }
    } else if !(-nyquist..=nyquist - PASSBAND_HZ).contains(&offset_hz) {
        return Err("USB slice must fit within source Nyquist limits".into());
    }
    Ok(())
}

pub struct UsbSlice {
    rate_hz: u32,
    mixer_step: i64,
    phase: i64,
    oscillator: Complex32,
    oscillator_step: Complex32,
    resampler: FftFixedInOut<f32>,
    input: Vec<Vec<f32>>,
    output: Vec<Vec<f32>>,
    filled: usize,
    taps: [Complex32; FIR_LEN],
    history: [Vec<f32>; 2],
    next_input: u64,
    next_audio: u64,
    start_fraction: u64,
    skip: usize,
    finished: bool,
    fm_previous: Option<Complex32>,
}

impl UsbSlice {
    pub fn new(rate_hz: u32, offset_hz: i64) -> Result<Self> {
        Self::for_sideband(rate_hz, offset_hz, false)
    }

    pub(crate) fn for_sideband(rate_hz: u32, offset_hz: i64, lower: bool) -> Result<Self> {
        Self::build(rate_hz, offset_hz, lower, false)
    }

    pub(crate) fn for_receive(
        rate: u32,
        offset: i64,
        lower: bool,
        mode: crate::decoder::Mode,
        dial: i64,
        audio: bool,
    ) -> Result<Self> {
        let sstv = mode == crate::decoder::Mode::Sstv && !audio;
        Self::build(
            rate,
            offset,
            lower || (sstv && dial == crate::sstv::LSB_HZ),
            sstv && dial == crate::sstv::ISS_HZ,
        )
    }

    fn build(rate_hz: u32, offset_hz: i64, lower: bool, fm: bool) -> Result<Self> {
        validate_passband(rate_hz, offset_hz, lower)?;
        let resampler = FftFixedInOut::<f32>::new(
            rate_hz as usize,
            if fm { 24000 } else { AUDIO_RATE_HZ as usize },
            rate_hz as usize / 50,
            2,
        )?;
        let skip = if fm {
            resampler.output_delay() / 2
        } else {
            resampler.output_delay() + FIR_DELAY
        };
        let input = resampler.input_buffer_allocate(true);
        let output = resampler.output_buffer_allocate(true);
        let history = std::array::from_fn(|_| vec![0.0; FIR_LEN - 1 + output[0].len()]);
        let fs = i64::from(rate_hz);
        Ok(Self {
            rate_hz,
            mixer_step: (-offset_hz).rem_euclid(fs),
            phase: 0,
            oscillator: Complex32::new(1.0, 0.0),
            oscillator_step: Complex32::from_polar(
                1.0,
                (TAU * (-offset_hz).rem_euclid(fs) as f64 / fs as f64) as f32,
            ),
            resampler,
            input,
            output,
            filled: 0,
            // Only the filter is conjugated. The mixer offset stays in RF coordinates.
            taps: if lower {
                usb_taps().map(|tap| tap.conj())
            } else {
                usb_taps()
            },
            history,
            next_input: 0,
            next_audio: 0,
            start_fraction: 0,
            skip,
            finished: false,
            fm_previous: fm.then(Complex32::default),
        })
    }

    pub(crate) fn align_to_slot_clock(&mut self, start: time::OffsetDateTime) {
        debug_assert_eq!(self.next_input, 0);
        // The framer rounds the initial discard up to a whole audio frame.
        // Count audio boundaries crossed on that same UTC grid, including
        // the fraction of the first frame already elapsed at capture start.
        const SECOND: u64 = 1_000_000_000;
        let fraction = (u64::from(start.nanosecond()) * u64::from(AUDIO_RATE_HZ)) % SECOND;
        // Only integer multiples of 1/rate can change the final quotient.
        self.start_fraction = fraction * u64::from(self.rate_hz) / SECOND;
    }

    /// Feed the next contiguous IQ block. A discontinuity requires a new slice.
    pub fn push(&mut self, block: &IqBlock) -> Result<Option<AudioBlock>> {
        if self.finished {
            return Err("cannot feed a finished USB slice".into());
        }
        if block.first_index != self.next_input {
            return Err("discontinuous IQ block; start a new slice".into());
        }
        block.samples.iter().try_for_each(validate_iq_sample)?;
        let first_index = self.next_audio;
        let mut mono = Vec::new();
        self.next_input
            .checked_add(block.samples.len() as u64)
            .ok_or("IQ timeline overflow")?;
        let rate = i64::from(self.rate_hz);
        let frame_size = self.resampler.input_frames_next();
        let mut remaining = block.samples.as_slice();
        while !remaining.is_empty() {
            // Reanchor at an absolute sample boundary, independent of the
            // source's IQ block partition, without a branch per sample.
            let count = (1024 - (self.next_input as usize & 1023))
                .min(frame_size - self.filled)
                .min(remaining.len());
            let (real, imaginary) = self.input.split_at_mut(1);
            let mut oscillator = self.oscillator;
            for ((&iq, real), imaginary) in remaining[..count]
                .iter()
                .zip(&mut real[0][self.filled..self.filled + count])
                .zip(&mut imaginary[0][self.filled..self.filled + count])
            {
                let mixed = iq * oscillator;
                oscillator *= self.oscillator_step;
                *real = mixed.re;
                *imaginary = mixed.im;
            }
            self.oscillator = oscillator;
            self.filled += count;
            self.next_input += count as u64;
            self.phase = (self.phase + self.mixer_step * count as i64) % rate;
            if self.next_input.is_multiple_of(1024) {
                self.oscillator =
                    Complex32::from_polar(1.0, (TAU * self.phase as f64 / rate as f64) as f32);
            }
            remaining = &remaining[count..];
            if self.filled == frame_size {
                self.convert_block(&mut mono)?;
            }
        }
        Ok(make_audio(first_index, mono))
    }

    pub(crate) fn is_finished(&self) -> bool {
        self.finished
    }

    /// Flush only captured time. Zero padding drains delay but cannot extend the
    /// capture or manufacture a full FT8 slot when input ends early.
    pub fn finish(&mut self) -> Result<Option<AudioBlock>> {
        if self.finished {
            return Ok(None);
        }
        self.finished = true;
        let first_index = self.next_audio;
        let mut mono = Vec::new();
        let limit = self.audio_limit()?;
        while self.next_audio < limit {
            // Complete the partially-filled input block; further iterations use
            // all zeros to release the state still held by the FFT and USB FIR.
            for channel in &mut self.input {
                channel[self.filled..].fill(0.0);
            }
            self.convert_block(&mut mono)?;
        }
        Ok(make_audio(first_index, mono))
    }

    fn audio_limit(&self) -> Result<u64> {
        let frames = (u128::from(self.next_input) * u128::from(AUDIO_RATE_HZ)
            + u128::from(self.start_fraction))
            / u128::from(self.rate_hz);
        Ok(u64::try_from(frames)?)
    }

    fn convert_block(&mut self, mono: &mut Vec<f32>) -> Result<()> {
        let expected_input = self.resampler.input_frames_next();
        let (consumed, written) =
            self.resampler
                .process_into_buffer(&self.input, &mut self.output, None)?;
        if consumed != expected_input {
            return Err("unexpected resampler input count".into());
        }
        self.filled = 0;
        let limit = self.audio_limit()?;

        // Keep the full narrow FM channel through rate conversion. Only
        // decimate to the decoder clock after the phase discriminator.
        let written = if let Some(previous) = &mut self.fm_previous {
            for i in 0..written / 2 {
                let mut audio = 0.;
                for k in [2 * i, 2 * i + 1] {
                    let z = Complex32::new(self.output[0][k], self.output[1][k]);
                    audio += (z * previous.conj()).arg();
                    *previous = z;
                }
                self.output[0][i] = audio * 0.5;
            }
            written / 2
        } else {
            self.filter_usb(written);
            written
        };
        for &real in &self.output[0][..written] {
            if self.skip > 0 {
                self.skip -= 1;
            } else if self.next_audio < limit {
                if !real.is_finite() {
                    return Err("nonfinite USB output".into());
                }
                mono.push(real);
                self.next_audio += 1;
            }
        }
        Ok(())
    }

    // Keep the previous FIR_LEN - 1 samples ahead of the input block.
    // Accumulate one tap across adjacent outputs so the compiler can vectorize
    // without changing the order of the floating-point sum for any sample.
    fn filter_usb(&mut self, written: usize) {
        for (history, channel) in self.history.iter_mut().zip(&self.output) {
            history[FIR_LEN - 1..FIR_LEN - 1 + written].copy_from_slice(&channel[..written]);
        }
        let filtered = &mut self.output[0][..written];
        filtered.fill(0.0);
        for (tap, offset) in self.taps.iter().zip((0..FIR_LEN).rev()) {
            let i = &self.history[0][offset..offset + written];
            let q = &self.history[1][offset..offset + written];
            for k in 0..written {
                filtered[k] += tap.re * i[k] - tap.im * q[k];
            }
        }
        for history in &mut self.history {
            history.copy_within(written..written + FIR_LEN - 1, 0);
        }
    }
}

fn make_audio(first_index: u64, mono: Vec<f32>) -> Option<AudioBlock> {
    if mono.is_empty() {
        None
    } else {
        Some(AudioBlock {
            first_index,
            rate_hz: AUDIO_RATE_HZ,
            mono,
        })
    }
}

fn usb_taps() -> [Complex32; FIR_LEN] {
    let mut taps = [Complex32::default(); FIR_LEN];
    let fs = f64::from(AUDIO_RATE_HZ);
    let mut normalization = 0.0;
    for (k, tap) in taps.iter_mut().enumerate() {
        let m = k as f64 - FIR_DELAY as f64;
        let lowpass = if k == FIR_DELAY {
            3200.0 / fs
        } else {
            (TAU * 1600.0 * m / fs).sin() / (PI * m)
        };
        let angle = TAU * k as f64 / (FIR_LEN - 1) as f64;
        let window = 0.42 - 0.50 * angle.cos() + 0.08 * (2.0 * angle).cos();
        normalization += lowpass * window;
        *tap = Complex32::from_polar((lowpass * window) as f32, (TAU * 1700.0 * m / fs) as f32);
    }
    for tap in &mut taps {
        *tap /= normalization as f32;
    }
    taps
}

#[cfg(test)]
mod tests {
    use super::*;

    fn recover(rate: u32, offset: i64, samples: &[Complex32], chunks: &[usize]) -> Vec<f32> {
        let mut slice = UsbSlice::new(rate, offset).unwrap();
        let mut output = Vec::new();
        let mut first = 0;
        for size in chunks.iter().cycle() {
            if first == samples.len() {
                break;
            }
            let end = (first + size).min(samples.len());
            if let Some(block) = slice
                .push(&IqBlock {
                    first_index: first as u64,
                    samples: samples[first..end].to_vec(),
                })
                .unwrap()
            {
                assert_eq!(block.first_index, output.len() as u64);
                assert_eq!(block.rate_hz, AUDIO_RATE_HZ);
                output.extend(block.mono);
            }
            first = end;
        }
        if let Some(block) = slice.finish().unwrap() {
            assert_eq!(block.first_index, output.len() as u64);
            output.extend(block.mono);
        }
        assert!(slice.finish().unwrap().is_none());
        assert_eq!(
            output.len(),
            samples.len() * AUDIO_RATE_HZ as usize / rate as usize
        );
        output
    }

    fn tone(n: usize, rate: u32, hz: i64) -> Complex32 {
        Complex32::from_polar(
            1.0,
            (TAU * ((n as i64 * hz).rem_euclid(i64::from(rate))) as f64 / f64::from(rate)) as f32,
        )
    }

    fn amplitude(audio: &[f32], hz: i64) -> f32 {
        let sum: Complex32 = audio
            .iter()
            .enumerate()
            .map(|(n, value)| *value * tone(n, AUDIO_RATE_HZ, -hz))
            .sum();
        sum.norm() * 2.0 / audio.len() as f32
    }

    #[test]
    fn usb_blocks_match_direct_convolution_across_history_boundaries() {
        let mut slice = UsbSlice::new(AUDIO_RATE_HZ, 0).unwrap();
        let taps = usb_taps();
        let input: Vec<_> = (0..2_000)
            .map(|n| Complex32::new((n * 67 % 157) as f32 - 78.0, (n * 23 % 97) as f32 - 48.0))
            .collect();

        let mut start = 0;
        for size in [1, 17, 240, 2, 239, 13].into_iter().cycle() {
            let end = (start + size).min(input.len());
            for (k, sample) in input[start..end].iter().enumerate() {
                slice.output[0][k] = sample.re;
                slice.output[1][k] = sample.im;
            }
            slice.filter_usb(end - start);
            for n in start..end {
                let expected: f32 = input[..=n]
                    .iter()
                    .rev()
                    .zip(taps.iter())
                    .map(|(sample, tap)| (sample * tap).re)
                    .sum();
                assert_eq!(slice.output[0][n - start], expected, "sample {n}");
            }
            start = end;
            if start == input.len() {
                break;
            }
        }
    }

    #[test]
    fn mixer_resampler_and_usb_reject_images_and_aliases() {
        for rate in [240_000, 2_048_000] {
            for offset in [24_013, -24_013] {
                let samples: Vec<_> = (0..rate as usize / 4 + 17)
                    .map(|n| {
                        (tone(n, rate, offset + 1240)
                            + tone(n, rate, offset - 1760)
                            + tone(n, rate, offset + 14_200))
                            * 0.25
                    })
                    .collect();
                let plain = recover(rate, offset, &samples, &[samples.len()]);
                let fragmented = recover(rate, offset, &samples, &[1, 53, 4_787, 2, 31_017]);
                assert_eq!(plain, fragmented);
                // Ignore startup and EOF transients when measuring coherent tones.
                let middle = &plain[720..1920];
                let wanted = amplitude(middle, 1240);
                let image = amplitude(middle, 1760);
                let alias = amplitude(middle, 2200);
                assert!(
                    (0.223..0.281).contains(&wanted),
                    "{rate} {offset}: {wanted}"
                );
                assert!(
                    image < wanted * 0.003_162_278,
                    "{rate} {offset}: image={image}"
                );
                assert!(
                    alias < wanted * 0.003_162_278,
                    "{rate} {offset}: alias={alias}"
                );
            }
        }
    }

    #[test]
    fn extreme_iq_does_not_advance_the_usb_slice() {
        let mut slice = UsbSlice::new(12_000, 0).unwrap();
        let mut block = IqBlock {
            first_index: 0,
            samples: vec![Complex32::new(1.0, 0.0), Complex32::new(f32::MAX, 0.0)],
        };
        assert!(slice.push(&block).is_err());
        block.samples.fill(Complex32::default());
        assert!(slice.push(&block).unwrap().is_none());
        let audio = slice.finish().unwrap().unwrap();
        assert_eq!(audio.first_index, 0);
        assert_eq!(audio.mono, [0.0, 0.0]);
    }

    #[test]
    fn rejects_bad_rate_and_discontinuity() {
        assert!(UsbSlice::new(240_001, 24_000).is_err());
        assert!(UsbSlice::new(240_000, 119_000).is_err());
        assert!(UsbSlice::new(240_000, i64::MIN).is_err());
        assert!(UsbSlice::new(u32::MAX, 0).is_err());
        let mut slice = UsbSlice::new(240_000, 24_000).unwrap();
        assert!(
            slice
                .push(&IqBlock {
                    first_index: 1,
                    samples: vec![]
                })
                .is_err()
        );
        assert!(
            slice
                .push(&IqBlock {
                    first_index: 0,
                    samples: vec![Complex32::new(f32::NAN, 0.0)],
                })
                .is_err()
        );
        assert!(slice.finish().unwrap().is_none());
        assert!(
            slice
                .push(&IqBlock {
                    first_index: 0,
                    samples: vec![]
                })
                .is_err()
        );
    }

    #[test]
    fn subframe_tail_does_not_round_up() {
        for n in [1, 19, 20, 21, 4799, 4800, 4801] {
            recover(
                240_000,
                24_000,
                &vec![Complex32::default(); n],
                &[1, 13, 99],
            );
        }
    }
}
