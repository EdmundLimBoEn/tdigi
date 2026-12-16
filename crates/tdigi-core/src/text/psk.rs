//! Tuned differential BPSK31 receiver. Varicode table from fldigi (GPL-3.0-or-later).
use num_complex::Complex64;

const SYMBOL: usize = 384;
const PHASES: usize = 16;
const HOP: usize = SYMBOL / PHASES;
const VARICODE: &str = include_str!("varicode.txt");

pub struct Psk31 {
    oscillator: Complex64,
    oscillator_step: Complex64,
    carrier_correction: f64,
    history: [Complex64; SYMBOL],
    sum: Complex64,
    energy: f64,
    scores: [f64; PHASES],
    index: u64,
    good_windows: usize,
    next_symbol: Option<u64>,
    previous: Option<Complex64>,
    word: u16,
    length: u8,
    aligned: bool,
    zero: bool,
    missed: usize,
    codes: Vec<u16>,
}

impl Default for Psk31 {
    fn default() -> Self {
        Self {
            oscillator: Complex64::new(1.0, 0.0),
            oscillator_step: Complex64::from_polar(1.0, std::f64::consts::TAU / 8.0),
            carrier_correction: 0.0,
            history: [Complex64::default(); SYMBOL],
            sum: Complex64::default(),
            energy: 0.0,
            scores: [0.0; PHASES],
            index: 0,
            good_windows: 0,
            next_symbol: None,
            previous: None,
            word: 0,
            length: 0,
            aligned: false,
            zero: false,
            missed: 0,
            codes: VARICODE
                .lines()
                .map(|s| u16::from_str_radix(s, 2).expect("valid varicode"))
                .collect(),
        }
    }
}

impl Psk31 {
    fn reset_lock(&mut self) {
        self.next_symbol = None;
        self.carrier_correction = 0.0;
        self.oscillator_step = Complex64::from_polar(1.0, std::f64::consts::TAU / 8.0);
        self.good_windows = 0;
        self.previous = None;
        self.scores.fill(0.0);
        self.word = 0;
        self.length = 0;
        self.aligned = false;
        self.zero = false;
        self.missed = 0;
    }

    fn bit(&mut self, same: bool) -> Option<char> {
        if !same && self.zero {
            let code = self.word >> 1;
            let was_aligned = self.aligned;
            self.aligned = true;
            self.word = 0;
            self.length = 0;
            if was_aligned && code != 0 {
                let ch = self.codes.iter().position(|&v| v == code)? as u8;
                if ch.is_ascii_graphic() || matches!(ch, b' ' | b'\r' | b'\n') {
                    return Some(char::from(ch));
                }
            }
            return None;
        }
        self.zero = !same;
        if same || self.length > 0 {
            self.length += 1;
            self.word = (self.word << 1) | u16::from(same);
            if self.length > 13 {
                self.word = 0;
                self.length = 0;
                self.aligned = false;
            }
        }
        None
    }

    fn strongest_phase(&self) -> usize {
        (0..PHASES)
            .max_by(|&a, &b| self.scores[a].total_cmp(&self.scores[b]))
            .unwrap()
    }

    pub fn push(&mut self, sample: f32) -> Option<char> {
        let z = self.oscillator * f64::from(sample);
        self.oscillator *= self.oscillator_step;
        let cell = &mut self.history[self.index as usize % SYMBOL];
        self.sum += z - *cell;
        self.energy += z.norm_sqr() - cell.norm_sqr();
        *cell = z;
        self.index += 1;
        // The gain cancels in this ratio. Sliding energy can round below zero in silence.
        let coherence = if self.energy > 0.0 {
            self.sum.norm_sqr() / (self.energy * SYMBOL as f64)
        } else {
            0.0
        };
        let present = coherence > 0.13;

        if self.index.is_multiple_of(HOP as u64) {
            let lane = self.index as usize / HOP % PHASES;
            self.scores[lane] = self.scores[lane] * 0.95 + coherence * 0.05;
            if self.next_symbol.is_none() {
                if present {
                    self.good_windows = self.good_windows.saturating_add(1);
                    self.missed = 0;
                } else {
                    self.missed += 1;
                    if self.missed >= PHASES * 8 {
                        self.good_windows = 0;
                    }
                }
            }
            if self.next_symbol.is_none() && self.good_windows >= 16 * PHASES {
                let target = self.strongest_phase() * HOP;
                let current = self.index as usize % SYMBOL;
                let delay = (target + SYMBOL - current) % SYMBOL;
                self.next_symbol =
                    Some(self.index + if delay == 0 { SYMBOL } else { delay } as u64);
            }
        }
        if self.next_symbol != Some(self.index) {
            return None;
        }

        let best = (self.strongest_phase() * HOP) as i64;
        let here = (self.index % SYMBOL as u64) as i64;
        let error = (best - here + SYMBOL as i64 / 2).rem_euclid(SYMBOL as i64) - SYMBOL as i64 / 2;
        let spread = self.scores.iter().copied().fold(f64::INFINITY, f64::min);
        let maximum = self.scores[self.strongest_phase()];
        let adjustment = if maximum - spread > 0.015 && error.abs() > HOP as i64 / 2 {
            error.signum()
        } else {
            0
        };
        self.next_symbol = Some(self.index + (SYMBOL as i64 + adjustment) as u64);
        if !present {
            self.missed += 1;
            self.previous = None;
            self.aligned = false;
            self.word = 0;
            self.length = 0;
            self.zero = false;
            if self.missed >= 8 {
                self.reset_lock();
            }
            return None;
        }
        self.missed = 0;
        let prev = self.previous.replace(self.sum)?;
        let change = prev.conj() * self.sum;
        let same = change.re > 0.0;
        // Differential BPSK removes the data-dependent pi rotation. The
        // residual phase advances the mixer towards the carrier each symbol.
        let residual = if same { change } else { -change }.arg();
        self.carrier_correction =
            (self.carrier_correction - 0.18 * residual / SYMBOL as f64).clamp(-0.012, 0.012);
        self.oscillator_step =
            Complex64::from_polar(1.0, std::f64::consts::TAU / 8.0 + self.carrier_correction);
        self.bit(same)
    }
}

#[cfg(test)]
mod tests {
    use super::VARICODE;
    use crate::{
        Cancel, Result, Session,
        config::Slice,
        decoder::Mode,
        session::ReceiveRecord,
        source::{IqBlock, IqSource, SourceInfo},
    };
    use num_complex::Complex32;
    use std::path::Path;
    use time::macros::datetime;

    const RATE: u32 = 24000;
    const OFFSET: i64 = 7000;
    struct Fixture(Vec<Complex32>, usize);
    impl IqSource for Fixture {
        fn info(&self) -> SourceInfo {
            SourceInfo {
                rate_hz: RATE,
                rf_center_hz: 14_063_000,
                start_utc: datetime!(2026-12-04 12:00 UTC),
            }
        }
        fn read_block(&mut self, _: &Cancel) -> Result<Option<IqBlock>> {
            if self.1 == self.0.len() {
                return Ok(None);
            }
            let end = (self.1 + 2213).min(self.0.len());
            let block = IqBlock {
                first_index: self.1 as u64,
                samples: self.0[self.1..end].to_vec(),
            };
            self.1 = end;
            Ok(Some(block))
        }
    }

    fn signal(
        text: &str,
        preamble: usize,
        tone: f64,
        ppm: f64,
        noise_only: bool,
        drift_hz: f64,
    ) -> Vec<Complex32> {
        let table: Vec<_> = VARICODE.lines().collect();
        let bits = "0".repeat(preamble)
            + &text
                .bytes()
                .map(|b| format!("{}00", table[b as usize]))
                .collect::<String>()
            + &"0".repeat(40);
        let nsps = f64::from(RATE) / (31.25 * (1.0 + ppm * 1e-6));
        let mut level = 1.0f32;
        let mut iq = vec![Complex32::default(); 4137];
        let mut seed = 12345u32;
        let start = iq.len();
        for (i, bit) in bits.bytes().enumerate() {
            let next = if bit == b'0' { -level } else { level };
            let begin = (i as f64 * nsps).round() as usize;
            let end = ((i + 1) as f64 * nsps).round() as usize;
            for j in begin..end {
                let ramp = (1.0
                    - (std::f32::consts::PI * (j - begin) as f32 / (end - begin) as f32).cos())
                    * 0.5;
                let amp = 0.6 * (level + (next - level) * ramp);
                let elapsed = (j + start) as f64 / f64::from(RATE);
                let duration = bits.len() as f64 * nsps / f64::from(RATE);
                let phase = (std::f64::consts::TAU
                    * ((OFFSET as f64 + tone) * elapsed
                        + drift_hz * elapsed * elapsed / (2.0 * duration)))
                    .rem_euclid(std::f64::consts::TAU);
                let mut noise = || {
                    seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                    (seed as f32 / u32::MAX as f32 - 0.5) * 0.18
                };
                let z = if noise_only {
                    Complex32::default()
                } else {
                    Complex32::from_polar(amp, phase as f32)
                };
                iq.push(z + Complex32::new(noise(), noise()));
            }
            level = next;
        }
        iq.extend(vec![Complex32::default(); RATE as usize / 2]);
        iq
    }

    fn replay(samples: Vec<Complex32>, offset: i64) -> String {
        let slice = Slice {
            name: "psk".into(),
            mode: Mode::Psk31,
            offset_hz: offset,
            decoder: "psk31".into(),
        };
        let session =
            Session::new_multi(Box::new(Fixture(samples, 0)), &[slice], Path::new("unused"))
                .unwrap();
        let start = std::time::Instant::now();
        let mut text = String::new();
        session
            .run_received(
                &Cancel::new(),
                |record| {
                    let ReceiveRecord::Text(record) = record else {
                        panic!("not text")
                    };
                    assert_eq!(record.slice, "psk");
                    text.push_str(&record.event.text);
                },
                |_| {},
                None,
            )
            .unwrap();
        eprintln!("PSK31 replay: {:.2?} {text:?}", start.elapsed());
        text
    }

    #[test]
    fn exact_psk31_and_negative_controls() {
        assert_eq!(
            replay(signal("CQ TEST 73", 80, 1502.5, 0.0, false, 0.0), OFFSET),
            "CQ TEST 73"
        );
        assert_eq!(
            replay(
                signal("Cq 73, radio!", 80, 1497.5, 500.0, false, 0.0),
                OFFSET
            ),
            "Cq 73, radio!"
        );
        assert!(replay(signal("CQ TEST 73", 80, 1502.5, 0.0, true, 0.0), OFFSET).is_empty());
        assert!(
            replay(
                signal("CQ TEST 73", 80, 1502.5, 0.0, false, 0.0),
                OFFSET - 400
            )
            .is_empty()
        );
    }

    #[test]
    fn decodes_quiet_iq_at_the_same_signal_to_noise_ratio() {
        let iq = signal("CQ TEST 73", 80, 1502.5, 0.0, false, 0.0);
        for gain in [0.01, 0.001] {
            let samples = iq.iter().map(|sample| *sample * gain).collect();
            assert_eq!(replay(samples, OFFSET), "CQ TEST 73", "gain {gain}");
        }
    }

    #[test]
    fn silence_clears_carrier_lock() {
        let mut rx = super::Psk31::default();
        for _ in 0..super::SYMBOL {
            assert!(rx.push(0.0).is_none());
        }
        assert_eq!(rx.scores, [0.0; super::PHASES]);
        for i in 0..32 * super::SYMBOL {
            let phase = std::f32::consts::TAU * (i % 8) as f32 / 8.0;
            assert!(rx.push(phase.cos()).is_none());
        }
        assert!(rx.next_symbol.is_some());
        for _ in 0..32 * super::SYMBOL {
            assert!(rx.push(0.0).is_none());
        }
        assert!(rx.next_symbol.is_none());
        assert_eq!(rx.good_windows, 0);
    }

    #[test]
    fn tracks_gradual_carrier_drift() {
        for drift in [-12.0, 12.0] {
            assert_eq!(
                replay(signal("CQ TEST 73", 80, 1500.0, 0.0, false, drift), OFFSET),
                "CQ TEST 73"
            );
        }
    }

    #[test]
    fn midstream_acquisition_and_clock_drift() {
        let payload = "Cq test 73. ".repeat(6) + "Exact tail!";
        let iq = signal(&payload, 0, 1501.0, 750.0, false, 0.0);
        let text = replay(iq, OFFSET);
        assert!(text.ends_with("Cq test 73. Exact tail!"), "{text:?}");
    }
}
