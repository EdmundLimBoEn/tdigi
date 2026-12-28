//! Streaming IQ conversion from the measured Kiwi sample clock to audio_rate.
//! Keep the time cursor independent of the filter's lookahead. Packet boundaries
//! and subsequent clock corrections must not move already scheduled samples.

use std::{collections::VecDeque, f64::consts::PI, sync::OnceLock};

use num_complex::Complex32;

const PHASES: usize = 256;
const MAX_RADIUS: usize = 96;
const WIDTH: usize = 4;
const _: () = assert!(MAX_RADIUS.is_multiple_of(WIDTH));

struct Kernel {
    radius: usize,
    weights: Vec<f32>,
}

impl Kernel {
    fn for_step(step: f64) -> &'static Self {
        // Quantize only the anti-alias cutoff, not the measured sample clock.
        // All upsampling ratios share the input Nyquist cutoff. Use the shorter
        // filter for small clock drift around unity. Even a changing clock can
        // only request this bounded set of immutable tables.
        static BANKS: [OnceLock<Kernel>; 34] = [const { OnceLock::new() }; 34];
        let bin = ((step * 32.0).round() as usize).clamp(31, 64);
        BANKS[bin - 31].get_or_init(|| {
            let radius = if bin == 32 {
                MAX_RADIUS / 2
            } else {
                MAX_RADIUS
            };
            Self::new(radius, 32.0 / bin.max(32) as f64)
        })
    }

    fn new(radius: usize, cutoff: f64) -> Self {
        let mut weights = vec![0.0; (PHASES + 1) * 2 * radius];
        for (phase, row) in weights.chunks_exact_mut(2 * radius).enumerate() {
            let centre = (radius - 1) as f64 + phase as f64 / PHASES as f64;
            let mut sum = 0.0;
            for (i, tap) in row.iter_mut().enumerate() {
                let t = i as f64 - centre;
                let x = PI * cutoff * t;
                let sinc = if x == 0.0 { 1.0 } else { x.sin() / x };
                // Four-term Blackman-Harris window centered on the requested instant.
                let a = PI * t / radius as f64;
                let window = 0.35875
                    + 0.48829 * a.cos()
                    + 0.14128 * (2.0 * a).cos()
                    + 0.01168 * (3.0 * a).cos();
                sum += sinc * window;
                *tap = (sinc * window) as f32;
            }
            for tap in row {
                *tap /= sum as f32;
            }
        }
        Self { radius, weights }
    }

    fn apply(&self, samples: &[Complex32], fraction: f64) -> Complex32 {
        let phase = fraction * PHASES as f64;
        let mix = phase.fract() as f32;
        let len = 2 * self.radius;
        let (lo, hi) = self.weights[phase as usize * len..].split_at(len);
        // Four independent sums let LLVM vectorize both IQ and phase interpolation.
        // Keeping the reduction outside the inner loop matters at high IQ rates.
        #[inline(never)]
        fn accumulate(
            samples: &[Complex32],
            lo: &[f32],
            hi: &[f32],
            mix: f32,
        ) -> [Complex32; WIDTH] {
            let mut sums = [Complex32::default(); WIDTH];
            if mix == 0.0 {
                for (x, a) in samples
                    .as_chunks::<WIDTH>()
                    .0
                    .iter()
                    .zip(lo.as_chunks::<WIDTH>().0)
                {
                    for i in 0..WIDTH {
                        sums[i] += x[i] * a[i];
                    }
                }
            } else {
                for ((x, a), b) in samples
                    .as_chunks::<WIDTH>()
                    .0
                    .iter()
                    .zip(lo.as_chunks::<WIDTH>().0)
                    .zip(hi.as_chunks::<WIDTH>().0)
                {
                    for i in 0..WIDTH {
                        sums[i] += x[i] * (a[i] + (b[i] - a[i]) * mix);
                    }
                }
            }
            sums
        }
        let sums = accumulate(samples, lo, hi, mix);
        sums.into_iter().sum()
    }
}

#[derive(Clone, Copy)]
struct Point {
    position: f64,
    kernel: Option<&'static Kernel>,
}

impl Point {
    fn render(self, held: &[Complex32], origin: f64, end: bool) -> Option<Complex32> {
        let x = self.position - origin;
        let index = x as usize;
        let fraction = x.fract();
        if let Some(kernel) = self.kernel
            && index + 1 >= kernel.radius
        {
            let start = index + 1 - kernel.radius;
            if let Some(window) = held.get(start..start + 2 * kernel.radius) {
                return Some(kernel.apply(window, fraction));
            }
            if !end {
                return None;
            }
        }
        // At a real stream edge use only captured neighbours. A short first
        // frame must still confirm tuning even if no further input arrives.
        let left = held[index];
        Some(if fraction < 1e-12 {
            left
        } else {
            left + (held[index + 1] - left) * fraction as f32
        })
    }
}

#[derive(Default)]
pub(super) struct Resampler {
    position: f64,
    roundoff: f64,
    origin: f64,
    held: Vec<Complex32>,
    pending: VecDeque<Point>,
}

impl Resampler {
    pub(super) fn pending(&self) -> usize {
        self.pending.len()
    }

    pub(super) fn has_overlap(&self) -> bool {
        !self.held.is_empty()
    }

    pub(super) fn finish(&mut self) -> Vec<Complex32> {
        let mut out = Vec::with_capacity(self.pending.len());
        self.render_pending(true, &mut out);
        out
    }

    fn render_pending(&mut self, end: bool, out: &mut Vec<Complex32>) {
        while let Some(point) = self.pending.front()
            && let Some(iq) = point.render(&self.held, self.origin, end)
        {
            out.push(iq);
            self.pending.pop_front();
        }
    }

    fn advance(&mut self, step: f64) {
        // Compensated addition keeps the last real point eligible at a gap
        // or EOF, even after millions of fractional clock steps.
        let delta = step - self.roundoff;
        let next = self.position + delta;
        self.roundoff = (next - self.position) - delta;
        self.position = next;
    }

    fn sample_position(&self) -> f64 {
        // Division can round the step itself. Snap only the point we render,
        // never the running clock, when it is within one ulp of a wire sample.
        let nearest = self.position.round();
        if (self.position - nearest).abs() <= self.position * f64::EPSILON {
            nearest
        } else {
            self.position
        }
    }

    pub(super) fn push(&mut self, samples: &[Complex32], step: f64) -> Vec<Complex32> {
        if step == 1.0
            && self.pending.is_empty()
            && self.sample_position() == self.origin + self.held.len() as f64
        {
            // Preserve history in case the next frame reports a new clock.
            if samples.len() >= MAX_RADIUS {
                self.held.clear();
                self.held
                    .extend_from_slice(&samples[samples.len() - MAX_RADIUS..]);
            } else {
                self.held.extend_from_slice(samples);
                self.held
                    .drain(..self.held.len().saturating_sub(MAX_RADIUS));
            }
            self.advance(samples.len() as f64);
            self.origin = self.sample_position() - self.held.len() as f64;
            return samples.to_vec();
        }
        self.held.extend_from_slice(samples);
        let mut out = Vec::with_capacity(samples.len());
        self.render_pending(false, &mut out);
        let kernel = (step != 1.0 || self.sample_position().fract() >= 1e-12)
            .then(|| Kernel::for_step(step));
        // A fractional position needs the next input sample even at EOF.
        // Only positions waiting for the right half of the FIR stay queued.
        for _ in 0..2 * (samples.len() + 1) {
            let position = self.sample_position();
            let x = position - self.origin;
            let right = x as usize + usize::from(x.fract() >= 1e-12);
            if right >= self.held.len() {
                break;
            }
            let point = Point { position, kernel };
            if self.pending.is_empty()
                && let Some(iq) = point.render(&self.held, self.origin, false)
            {
                out.push(iq);
            } else {
                self.pending.push_back(point);
            }
            self.advance(step);
        }
        let oldest = self
            .pending
            .front()
            .map_or_else(|| self.sample_position(), |point| point.position);
        let drop = ((oldest - self.origin) as usize).saturating_sub(MAX_RADIUS);
        self.held.drain(..drop);
        self.origin += drop as f64;
        out
    }
}
