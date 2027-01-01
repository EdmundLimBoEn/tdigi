use super::{ListenMode, VfoPlan};
use crate::{Result, source::validate_iq_sample};
use num_complex::Complex32;
use rubato::{
    FftFixedInOut, SincFixedIn, SincInterpolationParameters, SincInterpolationType, VecResampler,
    WindowFunction,
};
use std::f64::consts::{PI, TAU};

/// Shared-phase, block-contiguous oscillator. Double precision recurrence avoids
/// per-sample trig while keeping long streams stable at arbitrary RF rates.
struct Oscillator {
    phase: num_complex::Complex64,
    step: num_complex::Complex64,
    count: usize,
}

impl Oscillator {
    fn new(hz: f64, rate: u32) -> Self {
        Self {
            phase: num_complex::Complex64::new(1.0, 0.0),
            step: num_complex::Complex64::from_polar(1.0, TAU * hz / f64::from(rate)),
            count: 0,
        }
    }

    fn next(&mut self) -> Complex32 {
        let result = Complex32::new(self.phase.re as f32, self.phase.im as f32);
        self.phase *= self.step;
        self.count += 1;
        if self.count == 4096 {
            self.phase /= self.phase.norm();
            self.count = 0;
        }
        result
    }
}

/// One synchronous converter clocks all channels together. Always use the
/// actual negotiated input and output rates, including noninteger ratios.
struct RateConverter<const N: usize> {
    resampler: Option<Box<dyn VecResampler<f32>>>,
    input: Vec<Vec<f32>>,
    output: Vec<Vec<f32>>,
    filled: usize,
    chunk_frames: usize,
}

impl<const N: usize> RateConverter<N> {
    fn new(input_hz: u32, output_hz: u32) -> Result<Self> {
        if input_hz == output_hz {
            return Ok(Self {
                resampler: None,
                input: Vec::new(),
                output: Vec::new(),
                filled: 0,
                chunk_frames: 0,
            });
        }
        let mut a = input_hz;
        let mut b = output_hz;
        while b != 0 {
            (a, b) = (b, a % b);
        }
        let chunk = input_hz as usize / 200;
        // FFT fixed-in/out rounds to a legal exact-rational block length.
        // Source rates are multiples of 50, but arbitrary device clocks need
        // not be. A coprime device rate could otherwise require a full second
        // of input in one operation.
        let resampler: Box<dyn VecResampler<f32>> = if input_hz / a > input_hz / 40 {
            Box::new(SincFixedIn::<f32>::new(
                f64::from(output_hz) / f64::from(input_hz),
                1.0,
                SincInterpolationParameters {
                    sinc_len: 256,
                    f_cutoff: 0.92,
                    interpolation: SincInterpolationType::Linear,
                    oversampling_factor: 128,
                    window: WindowFunction::BlackmanHarris2,
                },
                chunk,
                N,
            )?)
        } else {
            Box::new(FftFixedInOut::<f32>::new(
                input_hz as usize,
                output_hz as usize,
                chunk,
                N,
            )?)
        };
        let input = resampler.input_buffer_allocate(true);
        let output = resampler.output_buffer_allocate(true);
        let chunk_frames = resampler.input_frames_next();
        Ok(Self {
            resampler: Some(resampler),
            input,
            output,
            filled: 0,
            chunk_frames,
        })
    }

    fn delay(&self) -> usize {
        self.resampler
            .as_ref()
            .map_or(0, |resampler| resampler.output_delay())
    }

    fn push(&mut self, frame: [f32; N], ready: &mut Vec<[f32; N]>) -> Result<()> {
        let Some(resampler) = &mut self.resampler else {
            ready.push(frame);
            return Ok(());
        };
        for (channel, sample) in self.input.iter_mut().zip(frame) {
            channel[self.filled] = sample;
        }
        self.filled += 1;
        if self.filled == self.chunk_frames {
            let (consumed, written) =
                resampler.process_into_buffer(&self.input, &mut self.output, None)?;
            if consumed != self.filled {
                return Err("unexpected listen rate conversion count".into());
            }
            self.filled = 0;
            ready
                .extend((0..written).map(|frame| std::array::from_fn(|ch| self.output[ch][frame])));
        }
        Ok(())
    }
}

/// Unit-gain Blackman-windowed lowpass, with the requested cutoff halfway
/// through the transition. At odd lengths its group delay is exact.
fn lowpass_taps(length: usize, cutoff: f64, rate: u32) -> Vec<f32> {
    let fs = f64::from(rate);
    let delay = (length / 2) as f64;
    let mut taps: Vec<f32> = (0..length)
        .map(|k| {
            let n = k as f64 - delay;
            let sinc = if n == 0.0 {
                2.0 * cutoff / fs
            } else {
                (TAU * cutoff * n / fs).sin() / (PI * n)
            };
            let angle = TAU * k as f64 / (length - 1) as f64;
            let window = 0.42 - 0.5 * angle.cos() + 0.08 * (2.0 * angle).cos();
            (sinc * window) as f32
        })
        .collect();
    let sum = taps.iter().sum::<f32>();
    for tap in &mut taps {
        *tap /= sum;
    }
    taps
}

struct ChannelFilter {
    taps: Vec<Complex32>,
    history: Vec<[f32; 2]>,
    symmetric: bool,
}

impl ChannelFilter {
    fn new(plan: VfoPlan, rate: u32) -> Self {
        let length = match plan.mode {
            ListenMode::Am => 257,
            ListenMode::Nfm => 257,
            ListenMode::Wfm => 97,
            ListenMode::Usb | ListenMode::Lsb | ListenMode::Cw => 769,
        };
        let center = (f64::from(plan.high_hz) + f64::from(plan.low_hz)) / 2.0;
        let cutoff = f64::from(plan.high_hz - plan.low_hz + plan.mode.transition_hz()) / 2.0;
        let taps = lowpass_taps(length, cutoff, rate)
            .into_iter()
            .enumerate()
            .map(|(k, tap)| {
                let n = k as f64 - (length / 2) as f64;
                Complex32::from_polar(tap, (TAU * center * n / f64::from(rate)) as f32)
            })
            .collect();
        let mut history = Vec::with_capacity(2 * (length - 1));
        history.resize(length - 1, [0.0; 2]);
        Self {
            taps,
            history,
            symmetric: center == 0.0,
        }
    }

    fn delay(&self) -> usize {
        self.taps.len() / 2
    }

    fn process(&mut self, input: &[[f32; 2]], output: &mut [Complex32]) {
        let keep = self.taps.len() - 1;
        if self.history.len() + input.len() > self.history.capacity() {
            let start = self.history.len() - keep;
            self.history.copy_within(start.., 0);
            self.history.truncate(keep);
        }
        self.history.extend_from_slice(input);
        output.fill(Complex32::default());
        // Keep the tap order for each sample, but accumulate adjacent outputs
        // together so the compiler can vectorize the complex multiply-adds.
        let windows = self.history.windows(input.len()).rev();
        for (tap, inputs) in self.taps.iter().zip(windows) {
            if self.symmetric {
                for (out, &[re, im]) in output.iter_mut().zip(inputs) {
                    out.re += tap.re * re;
                    out.im += tap.re * im;
                }
            } else {
                for (out, &[re, im]) in output.iter_mut().zip(inputs) {
                    out.re += tap.re * re - tap.im * im;
                    out.im += tap.re * im + tap.im * re;
                }
            }
        }
    }
}

struct AudioFilter {
    taps: Vec<f32>,
    history: Vec<f32>,
}

impl AudioFilter {
    fn new(plan: VfoPlan, rate: u32) -> Self {
        let (length, cutoff) = match plan.mode {
            ListenMode::Am => (129, f64::from(plan.high_hz.min(5_000)) + 300.0),
            ListenMode::Nfm => (257, 3_400.0),
            ListenMode::Wfm => (385, 16_900.0),
            ListenMode::Usb | ListenMode::Lsb | ListenMode::Cw => (1, 0.0),
        };
        let taps = if length == 1 {
            vec![1.0]
        } else {
            lowpass_taps(length, cutoff, rate)
        };
        let mut history = Vec::with_capacity(2 * (length - 1));
        history.resize(length - 1, 0.0);
        Self { taps, history }
    }

    fn delay(&self) -> usize {
        self.taps.len() / 2
    }

    fn process(&mut self, samples: &mut [f32]) {
        let keep = self.taps.len() - 1;
        if keep == 0 || samples.is_empty() {
            return;
        }
        // Compact only when full, even if the caller supplies one sample at a time.
        if self.history.len() + samples.len() > self.history.capacity() {
            let start = self.history.len() - keep;
            self.history.copy_within(start.., 0);
            self.history.truncate(keep);
        }
        self.history.extend_from_slice(samples);
        // Very short reads have too few adjacent outputs to amortize a loop per tap.
        if samples.len() < 4 {
            let start = self.history.len() - samples.len() - keep;
            for (out, window) in samples
                .iter_mut()
                .zip(self.history[start..].windows(self.taps.len()))
            {
                let mut value = 0.0;
                for (tap, x) in self.taps.iter().zip(window.iter().rev()) {
                    value += tap * x;
                }
                *out = value;
            }
            return;
        }
        samples.fill(0.0);
        // Each earlier window adds one more sample of lag. Adjacent outputs
        // are independent, while each output sums taps in the original order.
        let windows = self.history.windows(samples.len()).rev();
        for (&tap, inputs) in self.taps.iter().zip(windows) {
            for (out, &x) in samples.iter_mut().zip(inputs) {
                *out += tap * x;
            }
        }
    }
}

fn smoothing(rate: u32, seconds: f32) -> f32 {
    1.0 - (-1.0 / (rate as f32 * seconds)).exp()
}

struct Conditioner {
    rate: u32,
    plan: VfoPlan,
    power: f32,
    audio_power: f32,
    gain: f32,
    squelch_open: bool,
    hang: usize,
    fade: f32,
    power_alpha: f32,
    attack: f32,
    decay: f32,
    ramp_step: f32,
    squelch_threshold: Option<(f32, f32)>,
}

impl Conditioner {
    fn new(plan: VfoPlan, rate: u32) -> Self {
        Self {
            rate,
            plan,
            power: 0.0,
            audio_power: 0.0,
            gain: 1.0,
            squelch_open: plan.squelch_db.is_none(),
            hang: 0,
            fade: 0.0,
            power_alpha: smoothing(rate, 0.010),
            attack: smoothing(rate, 0.005),
            decay: smoothing(rate, 0.250),
            ramp_step: 1.0 / (rate as f32 * 0.005),
            squelch_threshold: plan
                .squelch_db
                .map(|db| (10.0_f32.powf(db / 10.0), 10.0_f32.powf((db - 3.0) / 10.0))),
        }
    }

    fn push(&mut self, audio: f32, iq_power: f32) -> f32 {
        self.power += self.power_alpha * (iq_power - self.power);
        if let Some((open, close)) = self.squelch_threshold {
            if self.power >= open || (self.squelch_open && self.power >= close) {
                self.squelch_open = true;
                self.hang = self.rate as usize * 150 / 1000;
            } else if self.hang > 0 {
                self.hang -= 1;
            } else {
                self.squelch_open = false;
            }
        }
        if self.plan.agc {
            self.audio_power += self.power_alpha * (audio * audio - self.audio_power);
            let desired = (0.12589 / self.audio_power.max(1e-10).sqrt()).min(31.6228);
            if desired < self.gain || self.squelch_open {
                let alpha = if desired < self.gain {
                    self.attack
                } else {
                    self.decay
                };
                self.gain += alpha * (desired - self.gain);
            }
        }
        let target = if self.squelch_open {
            self.plan.volume
        } else {
            0.0
        };
        self.fade += (target - self.fade).clamp(-self.ramp_step, self.ramp_step);
        let output = audio * self.gain * self.fade;
        if output.is_finite() {
            output.clamp(-1.0, 1.0)
        } else {
            0.0
        }
    }
}

/// Streaming receiver-only demodulator; recreate at a discontinuity, retune,
/// or DSP plan change. All input samples are already corrected for RF inversion.
pub struct Demodulator {
    plan: VfoPlan,
    rate: u32,
    channel_rate: u32,
    output_rate: u32,
    oscillator: Oscillator,
    bfo: Oscillator,
    iq_rate: RateConverter<2>,
    audio_rate: RateConverter<1>,
    channel_filter: ChannelFilter,
    audio_filter: AudioFilter,
    conditioner: Conditioner,
    dc_alpha: f32,
    dc: f32,
    deemp_alpha: f32,
    deemp: f32,
    previous_fm: Option<Complex32>,
    iq_ready: Vec<[f32; 2]>,
    pcm_ready: Vec<[f32; 1]>,
    captured: u64,
    emitted: u64,
    skip: usize,
    finished: bool,
}

impl Demodulator {
    pub fn new(rate_hz: u32, center_hz: i64, plan: VfoPlan, output_rate_hz: u32) -> Result<Self> {
        plan.validate(rate_hz)?;
        if !plan.fits(center_hz, rate_hz) {
            return Err("listening passband outside usable IQ span".into());
        }
        if !(8_000..=192_000).contains(&output_rate_hz) {
            return Err("unsupported audio output rate".into());
        }
        let offset = plan
            .dial_hz
            .checked_sub(center_hz)
            .ok_or("listening offset overflow")?;
        let channel_rate = plan.mode.channel_rate(rate_hz);
        let iq_rate = RateConverter::new(rate_hz, channel_rate)?;
        let audio_rate = RateConverter::new(channel_rate, output_rate_hz)?;
        let channel_filter = ChannelFilter::new(plan, channel_rate);
        let audio_filter = AudioFilter::new(plan, channel_rate);
        // Convert the known integer channel delays to output frames before
        // compensating the second converter's delay. Round only once.
        let skip = (iq_rate.delay() + channel_filter.delay() + audio_filter.delay())
            * output_rate_hz as usize;
        let skip = (skip + channel_rate as usize / 2) / channel_rate as usize + audio_rate.delay();
        Ok(Self {
            plan,
            rate: rate_hz,
            channel_rate,
            output_rate: output_rate_hz,
            oscillator: Oscillator::new(-(offset as f64), rate_hz),
            bfo: Oscillator::new(f64::from(plan.bfo_hz), channel_rate),
            iq_rate,
            audio_rate,
            channel_filter,
            audio_filter,
            conditioner: Conditioner::new(plan, channel_rate),
            dc_alpha: smoothing(channel_rate, 1.0 / (TAU as f32 * 30.0)),
            dc: 0.0,
            deemp_alpha: smoothing(channel_rate, plan.deemphasis_us as f32 * 1e-6),
            deemp: 0.0,
            previous_fm: None,
            iq_ready: Vec::new(),
            pcm_ready: Vec::new(),
            captured: 0,
            emitted: 0,
            skip,
            finished: false,
        })
    }

    pub fn push(&mut self, samples: &[Complex32]) -> Result<Vec<f32>> {
        if self.finished {
            return Err("cannot feed a finished listener".into());
        }
        samples.iter().try_for_each(validate_iq_sample)?;
        self.captured = self
            .captured
            .checked_add(samples.len() as u64)
            .ok_or("listen timeline overflow")?;
        self.convert(samples.iter().copied())
    }

    /// Drain filter delays only; no synthetic capture time is appended.
    pub fn finish(&mut self) -> Result<Vec<f32>> {
        if self.finished {
            return Ok(Vec::new());
        }
        self.finished = true;
        let mut output = Vec::new();
        while self.emitted < self.limit() {
            output.extend(self.convert(std::iter::repeat_n(
                Complex32::default(),
                self.rate as usize / 100,
            ))?);
        }
        Ok(output)
    }

    fn limit(&self) -> u64 {
        ((u128::from(self.captured) * u128::from(self.output_rate)) / u128::from(self.rate)) as u64
    }

    fn convert(&mut self, samples: impl Iterator<Item = Complex32>) -> Result<Vec<f32>> {
        self.iq_ready.clear();
        for x in samples {
            let mixed = x * self.oscillator.next();
            self.iq_rate
                .push([mixed.re, mixed.im], &mut self.iq_ready)?;
        }
        self.pcm_ready.clear();
        const AUDIO_BLOCK: usize = 64;
        let mut channel_block = [Complex32::default(); AUDIO_BLOCK];
        let mut audio_block = [0.0; AUDIO_BLOCK];
        let mut power_block = [0.0; AUDIO_BLOCK];
        for block in self.iq_ready.chunks(AUDIO_BLOCK) {
            let samples = &mut audio_block[..block.len()];
            let channel = &mut channel_block[..block.len()];
            self.channel_filter.process(block, channel);
            for (i, &z) in channel.iter().enumerate() {
                let detected = match self.plan.mode {
                    ListenMode::Am => z.norm(),
                    ListenMode::Usb | ListenMode::Lsb => z.re,
                    ListenMode::Cw => (z * self.bfo.next()).re,
                    ListenMode::Nfm | ListenMode::Wfm => {
                        let deviation = match self.plan.mode {
                            ListenMode::Wfm => 75_000.0,
                            _ if self.plan.high_hz > 8_000 => 5_000.0,
                            _ => 2_500.0,
                        };
                        let angle = match self.previous_fm.replace(z) {
                            Some(previous)
                                if previous.norm_sqr() > 1e-16 && z.norm_sqr() > 1e-16 =>
                            {
                                let d = z * previous.conj();
                                d.im.atan2(d.re)
                            }
                            _ => 0.0,
                        };
                        angle * self.channel_rate as f32 / (TAU as f32 * deviation)
                    }
                };
                let mut audio = detected;
                if matches!(self.plan.mode, ListenMode::Am | ListenMode::Nfm) {
                    self.dc += self.dc_alpha * (audio - self.dc);
                    audio -= self.dc;
                }
                samples[i] = audio;
                power_block[i] = z.norm_sqr();
            }
            self.audio_filter.process(samples);
            for (mut audio, &power) in samples.iter().copied().zip(&power_block) {
                if self.plan.mode == ListenMode::Wfm {
                    self.deemp += self.deemp_alpha * (audio - self.deemp);
                    audio = self.deemp;
                }
                let conditioned = self.conditioner.push(audio, power);
                self.audio_rate.push([conditioned], &mut self.pcm_ready)?;
            }
        }
        let limit = self.limit();
        let mut output = Vec::with_capacity(self.pcm_ready.len());
        for &[sample] in &self.pcm_ready {
            if self.skip > 0 {
                self.skip -= 1;
            } else if self.emitted < limit {
                // Interpolation can overshoot the input's final limiter.
                let ramp_frames = u64::from(self.output_rate) / 200;
                let ramp = (self.emitted + 1).min(ramp_frames) as f32 / ramp_frames as f32;
                output.push(if sample.is_finite() {
                    sample.clamp(-1.0, 1.0) * ramp
                } else {
                    0.0
                });
                self.emitted += 1;
            }
        }
        Ok(output)
    }
}

#[cfg(test)]
mod filter_tests {
    use super::*;

    #[test]
    fn channel_fir_matches_direct_convolution_for_irregular_reads() {
        for mode in [
            ListenMode::Usb,
            ListenMode::Lsb,
            ListenMode::Cw,
            ListenMode::Am,
            ListenMode::Nfm,
            ListenMode::Wfm,
        ] {
            let mut filter =
                ChannelFilter::new(VfoPlan::new(14_000_000, mode), mode.channel_rate(256_000));
            let len = filter.taps.len();
            let input: Vec<_> = (0..3 * len)
                .map(|n| {
                    [
                        (n * 73 % 997) as f32 / 499.0 - 1.0,
                        (n * 37 % 241) as f32 / 121.0 - 1.0,
                    ]
                })
                .chain(std::iter::repeat_n([0.0; 2], len))
                .collect();
            let mut actual = vec![Complex32::default(); input.len()];
            let mut start = 0;
            for size in [1, 64, 17, 3, 60, 2, 63].into_iter().cycle() {
                let end = (start + size).min(actual.len());
                filter.process(&input[start..end], &mut actual[start..end]);
                if end == actual.len() {
                    break;
                }
                start = end;
            }
            for (n, &out) in actual.iter().enumerate() {
                let mut expected = Complex32::default();
                for (lag, &tap) in filter.taps.iter().take(n + 1).enumerate() {
                    let [re, im] = input[n - lag];
                    expected += tap * Complex32::new(re, im);
                }
                assert_eq!(out, expected, "{mode:?} sample {n}");
            }
        }
    }

    #[test]
    fn audio_fir_matches_causal_convolution_across_blocks() {
        for (mode, rate, length, cutoff) in [
            (ListenMode::Wfm, 240_000, 385, 16_900.0),
            (ListenMode::Wfm, 256_000, 385, 16_900.0),
            (ListenMode::Nfm, 48_000, 257, 3_400.0),
            (ListenMode::Am, 24_000, 129, 5_300.0),
        ] {
            let mut filter = AudioFilter::new(VfoPlan::new(14_000_000, mode), rate);
            let taps = lowpass_taps(length, cutoff, rate);
            let input: Vec<_> = (0..3 * length + 1)
                .map(|i| (i * 73 % 997) as f32 / 499.0 - 1.0)
                .chain(std::iter::repeat_n(0.0, length))
                .collect();
            let mut actual = input.clone();
            let mut start = 0;
            for size in [1, 0, 3, 64, 2, 31, 63].into_iter().cycle() {
                let end = (start + size).min(actual.len());
                filter.process(&mut actual[start..end]);
                if end == actual.len() {
                    break;
                }
                start = end;
            }
            for (n, out) in actual.iter().enumerate() {
                let mut expected = 0.0_f32;
                for (lag, &tap) in taps.iter().take(n + 1).enumerate() {
                    expected += tap * input[n - lag];
                }
                assert_eq!(
                    out.to_bits(),
                    expected.to_bits(),
                    "{mode:?} {rate} Hz at {n}"
                );
            }
        }
    }

    #[test]
    fn audio_fir_bypass_preserves_bits() {
        for mode in [ListenMode::Usb, ListenMode::Lsb, ListenMode::Cw] {
            let mut filter = AudioFilter::new(VfoPlan::new(14_000_000, mode), 12_000);
            let input = [-0.0, 0.5, -1.0, f32::MIN_POSITIVE];
            let mut actual = input;
            filter.process(&mut actual);
            assert_eq!(actual.map(f32::to_bits), input.map(f32::to_bits));
        }
    }

    #[test]
    fn receiver_tone_oracles_reject_three_dsp_mutations() {
        use crate::listen::tests::{peak_hz, plan, recover_using, spectrum, tone};

        let rate = 240_000;
        let output_rate = 48_000;
        let center = 14_050_000;
        let offset = 20_000;
        let sideband_fixture =
            |t: f64| tone(offset as f64, t) * (tone(1_200.0, t) + tone(-2_000.0, t)) * 0.2;
        let mut wrong_sideband =
            Demodulator::new(rate, center, plan(ListenMode::Usb, offset), output_rate).unwrap();
        // Conjugating the FIR taps selects LSB instead of USB.
        for tap in &mut wrong_sideband.channel_filter.taps {
            *tap = tap.conj();
        }
        let mutated = recover_using(wrong_sideband, rate, output_rate, 1.3, sideband_fixture);
        let bins = spectrum(&mutated, output_rate);
        assert_eq!(peak_hz(&bins), 2_000);
        assert!(bins[1_200] < bins[2_000] * 0.00562);

        let mut wrong_bfo =
            Demodulator::new(rate, center, plan(ListenMode::Cw, offset), output_rate).unwrap();
        wrong_bfo.bfo = Oscillator::new(-700.0, wrong_bfo.channel_rate);
        let mutated = recover_using(wrong_bfo, rate, output_rate, 1.3, |t| {
            tone((offset + 100) as f64, t) * 0.4
        });
        assert_eq!(peak_hz(&spectrum(&mutated, output_rate)), 600); // Expected 800 Hz.

        let mut wrong_decimation =
            Demodulator::new(rate, center, plan(ListenMode::Usb, offset), output_rate).unwrap();
        wrong_decimation.iq_rate = RateConverter::new(rate, 6_000).unwrap();
        let mutated = recover_using(wrong_decimation, rate, output_rate, 1.3, sideband_fixture);
        let bins = spectrum(&mutated, output_rate);
        assert!(peak_hz(&bins).abs_diff(2_400) <= 2); // Expected 1200 Hz.
        assert!(bins[1_200] < bins[2_400] * 0.00562);
        eprintln!(
            "Mutation oracles: wrong sign chose 2000 Hz, reversed BFO 600 Hz, wrong decimation 2400 Hz; expected 1200/800/1200 Hz."
        );
    }

    #[test]
    fn channel_fir_passbands_and_transitions() {
        for (mode, rate, low, high) in [
            (ListenMode::Am, 24_000, -2_000, 2_000),
            (ListenMode::Am, 24_000, -8_000, 8_000),
            (ListenMode::Nfm, 48_000, -4_000, 4_000),
            (ListenMode::Nfm, 48_000, -10_000, 10_000),
            (ListenMode::Wfm, 240_000, -90_000, 90_000),
            (ListenMode::Wfm, 256_000, -70_000, 70_000),
            (ListenMode::Wfm, 256_000, -90_000, 90_000),
            (ListenMode::Usb, 12_000, 100, 400),
            (ListenMode::Usb, 12_000, 100, 3_600),
            (ListenMode::Lsb, 12_000, -3_600, -100),
            (ListenMode::Cw, 12_000, -50, 50),
            (ListenMode::Cw, 12_000, -500, 500),
        ] {
            let mut plan = VfoPlan::new(14_000_000, mode);
            plan.low_hz = low;
            plan.high_hz = high;
            let filter = ChannelFilter::new(plan, rate);
            let gain_db = |hz: f64| {
                let amplitude: num_complex::Complex64 = filter
                    .taps
                    .iter()
                    .enumerate()
                    .map(|(n, tap)| {
                        num_complex::Complex64::new(f64::from(tap.re), f64::from(tap.im))
                            * num_complex::Complex64::from_polar(
                                1.0,
                                -TAU * hz * n as f64 / f64::from(rate),
                            )
                    })
                    .sum();
                20.0 * amplitude.norm().log10()
            };
            for fraction in 0..=64 {
                let f = fraction as f64 / 64.0;
                let hz = f64::from(low) + f64::from(high - low) * f;
                let pass = gain_db(hz);
                assert!(pass.abs() < 1.0, "{mode:?} {hz} Hz: {pass} dB");
                let lower = f64::from(low - mode.transition_hz());
                let upper = f64::from(high + mode.transition_hz());
                let nyquist = f64::from(rate) / 2.0;
                for stop_hz in [lower - (lower + nyquist) * f, upper + (nyquist - upper) * f] {
                    let stop = gain_db(stop_hz);
                    assert!(stop < -55.0, "{mode:?} {stop_hz} Hz: {stop} dB");
                }
            }
        }
    }
}
