//! Tuned US Baudot 45.45 bit/s receiver, 170 Hz shift (USB mark high).
const BIT: usize = 264;
const HOP: usize = 22;
pub(crate) const LTRS: &[u8; 32] = b"\0E\nA SIU\rDRJNFCKTZLWHYPQOBG\0MXV\0";
pub(crate) const FIGS: &[u8; 32] = b"\x003\n- \x0787\r$4',!:(5\x22)2#6019?&\x00./;\x00";

fn kernels(hz: f64) -> [(f64, f64); BIT] {
    std::array::from_fn(|j| (std::f64::consts::TAU * hz * j as f64 / 12000.0).sin_cos())
}

fn energy(history: &[f64; BIT], head: usize, kernel: &[(f64, f64); BIT]) -> f64 {
    let (mut i, mut q) = (0.0, 0.0);
    for (x, (sn, cs)) in history[head..].iter().chain(&history[..head]).zip(kernel) {
        i += x * cs;
        q += x * sn;
    }
    i * i + q * q
}

pub struct Rtty {
    mark: [(f64, f64); BIT],
    space: [(f64, f64); BIT],
    history: [f64; BIT],
    head: usize,
    hop: usize,
    tick: u64,
    high_ticks: u32,
    idle_ticks: u32,
    start: Option<u64>,
    byte: usize,
    figures: bool,
}

impl Rtty {
    pub fn new() -> Self {
        Self {
            mark: kernels(1585.0),
            space: kernels(1415.0),
            history: [0.0; BIT],
            head: 0,
            hop: 0,
            tick: 0,
            high_ticks: 0,
            idle_ticks: 0,
            start: None,
            byte: 0,
            figures: false,
        }
    }

    pub fn push(&mut self, sample: f32) -> Option<char> {
        self.history[self.head] = f64::from(sample);
        self.head = (self.head + 1) % BIT;
        self.hop += 1;
        if self.hop != HOP {
            return None;
        }
        self.hop = 0;
        self.tick += 1;
        let m = energy(&self.history, self.head, &self.mark);
        let s = energy(&self.history, self.head, &self.space);
        let total = self.history.iter().map(|x| x * x).sum::<f64>() * BIT as f64;
        // Both sides scale with gain squared. Strict comparison rejects silence.
        let present = m + s > total * 0.12;
        let high = m > s;
        let mut result = None;
        if !present {
            self.idle_ticks = self.idle_ticks.saturating_add(1);
            if self.idle_ticks >= 24 {
                self.start = None;
                self.figures = false;
            }
        } else {
            self.idle_ticks = 0;
        }
        if let Some(t0) = self.start {
            let age = self.tick - t0;
            if age % 12 == 6 {
                let pos = age / 12;
                if !present || m.max(s) < 1.6 * m.min(s) || (pos == 0 && high) {
                    self.start = None;
                } else if (1..=5).contains(&pos) {
                    self.byte |= usize::from(high) << (pos - 1);
                } else if pos == 6 {
                    if high {
                        match self.byte {
                            0 => (),
                            27 => self.figures = true,
                            31 => self.figures = false,
                            v => {
                                let ch = if self.figures { FIGS[v] } else { LTRS[v] };
                                if ch.is_ascii_graphic() || matches!(ch, b' ' | b'\r' | b'\n') {
                                    result = Some(char::from(ch));
                                }
                            }
                        }
                    }
                    self.start = None;
                }
            }
        } else if !high && self.high_ticks >= 6 && present {
            self.start = Some(self.tick);
            self.byte = 0;
        }
        self.high_ticks = if high && present {
            self.high_ticks.saturating_add(1)
        } else {
            0
        };
        result
    }
}

impl Default for Rtty {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::{FIGS, LTRS};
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

    struct Fixture {
        samples: Vec<Complex32>,
        index: usize,
        rate: u32,
        lower: bool,
    }
    impl IqSource for Fixture {
        fn info(&self) -> SourceInfo {
            SourceInfo {
                rate_hz: self.rate,
                rf_center_hz: 14_076_000,
                start_utc: datetime!(2026-12-04 12:00 UTC),
            }
        }
        fn lower_sideband(&self) -> bool {
            self.lower
        }
        fn read_block(&mut self, _: &Cancel) -> Result<Option<IqBlock>> {
            if self.index == self.samples.len() {
                return Ok(None);
            }
            let end = (self.index + 1637).min(self.samples.len());
            let block = IqBlock {
                first_index: self.index as u64,
                samples: self.samples[self.index..end].to_vec(),
            };
            self.index = end;
            Ok(Some(block))
        }
    }

    fn signal(text: &str, baud: f64, shift: f64, noise_only: bool) -> Vec<Complex32> {
        signal_at(RATE, OFFSET, text, baud, shift, noise_only)
    }

    fn signal_at(
        rate: u32,
        offset: i64,
        text: &str,
        baud: f64,
        shift: f64,
        noise_only: bool,
    ) -> Vec<Complex32> {
        let mut figures = false;
        let mut symbols = vec![31];
        for ch in text.bytes() {
            if ch != b' ' && ch.is_ascii_digit() != figures {
                figures = ch.is_ascii_digit();
                symbols.push(if figures { 27 } else { 31 });
            }
            symbols.push(
                (if figures { FIGS } else { LTRS })
                    .iter()
                    .position(|c| *c == ch)
                    .unwrap(),
            );
        }
        let mut bits = vec![(true, 14.0)];
        for byte in symbols {
            bits.push((false, 1.0));
            bits.extend((0..5).map(|i| ((byte >> i) & 1 != 0, 1.0)));
            bits.push((true, 1.5));
        }
        bits.push((true, 14.0));
        let mut phase = 0.0_f64;
        let mut ticks = 0.0_f64;
        let mut iq = Vec::new();
        let mut seed = 373u32;
        for (mark, duration) in bits {
            ticks += duration;
            let end = (ticks * f64::from(rate) / baud).round() as usize;
            let hz = offset as f64 + 1500.0 + if mark { shift / 2.0 } else { -shift / 2.0 };
            while iq.len() < end {
                phase = (phase + std::f64::consts::TAU * hz / f64::from(rate))
                    .rem_euclid(std::f64::consts::TAU);
                let mut noise = || {
                    seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                    (seed as f32 / u32::MAX as f32 - 0.5) * 0.2
                };
                let z = if noise_only {
                    Complex32::default()
                } else {
                    Complex32::from_polar(0.5, phase as f32)
                };
                iq.push(z + Complex32::new(noise(), noise()));
            }
        }
        iq
    }

    fn replay(samples: Vec<Complex32>, offset: i64) -> String {
        replay_at(RATE, offset, samples)
    }

    fn replay_at(rate: u32, offset: i64, samples: Vec<Complex32>) -> String {
        replay_sideband(rate, offset, samples, false).unwrap()
    }

    fn replay_sideband(
        rate: u32,
        offset: i64,
        samples: Vec<Complex32>,
        lower: bool,
    ) -> Result<String> {
        let slice = Slice {
            name: "rtty".into(),
            mode: Mode::Rtty,
            offset_hz: offset,
            decoder: "rtty".into(),
        };
        let session = Session::new_multi(
            Box::new(Fixture {
                samples,
                index: 0,
                rate,
                lower,
            }),
            &[slice],
            Path::new("unused"),
        )?;
        let start = std::time::Instant::now();
        let mut text = String::new();
        session.run_received(
            &Cancel::new(),
            |record| {
                let ReceiveRecord::Text(record) = record else {
                    panic!("not text")
                };
                assert_eq!(record.slice, "rtty");
                assert_eq!(record.lower_sideband, lower);
                assert_eq!(record.dial_hz, 14_076_000 + offset);
                assert_eq!(record.event.audio_hz, 1500);
                text.push_str(&record.event.text);
            },
            |_| {},
            None,
        )?;
        eprintln!("RTTY replay: {:.2?} {text:?}", start.elapsed());
        Ok(text)
    }

    #[test]
    fn stereo_iq_recovers_lower_sideband_near_the_positive_nyquist_edge() {
        // Mirror an upper-sideband signal at -22 kHz to obtain LSB at +22 kHz.
        let iq = signal_at(48_000, -22_000, "CQ TEST 73", 45.45, 170.0, false);
        let mirrored = iq.iter().map(|z| z.conj()).collect();
        assert_eq!(
            replay_sideband(48_000, 22_000, mirrored, true).unwrap(),
            "CQ TEST 73"
        );
        assert_eq!(replay_at(48_000, -22_000, iq), "CQ TEST 73");
        for (offset, lower) in [(22_000, false), (-22_000, true), (i64::MIN, true)] {
            assert!(replay_sideband(48_000, offset, Vec::new(), lower).is_err());
        }
    }

    #[test]
    fn captured_stop_bits_reach_rtty_before_a_gap_or_read_error() {
        use crate::source::{CaptureInvalidated, GapKind, ReadOutcome};

        struct Interrupted(Option<Vec<Complex32>>, Option<Result<ReadOutcome>>);
        impl IqSource for Interrupted {
            fn info(&self) -> SourceInfo {
                SourceInfo {
                    rate_hz: RATE,
                    rf_center_hz: 7_035_000,
                    start_utc: datetime!(2026-12-04 09:15 UTC),
                }
            }
            fn is_live(&self) -> bool {
                true
            }
            fn read_block(&mut self, _: &Cancel) -> Result<Option<IqBlock>> {
                Ok(self.0.take().map(|samples| IqBlock {
                    first_index: 0,
                    samples,
                }))
            }
            fn read_next(&mut self, cancel: &Cancel) -> Result<ReadOutcome> {
                match self.read_block(cancel)? {
                    Some(block) => Ok(ReadOutcome::Block(block)),
                    None => self.1.take().unwrap_or(Ok(ReadOutcome::End)),
                }
            }
        }

        let mut samples = signal("CQ TEST 73", 45.45, 170.0, false);
        // End at the last 1.5 stop bits, removing only the trailing mark interval.
        samples.truncate(samples.len() - (14.0 * f64::from(RATE) / 45.45).round() as usize);
        let receive = |boundary| {
            let slice = Slice {
                name: "rtty".into(),
                mode: Mode::Rtty,
                offset_hz: OFFSET,
                decoder: "rtty".into(),
            };
            let source = Interrupted(Some(samples.clone()), Some(boundary));
            let start = source.info().start_utc;
            let end = start + time::Duration::seconds_f64(samples.len() as f64 / f64::from(RATE));
            let session =
                Session::new_multi(Box::new(source), &[slice], Path::new("unused")).unwrap();
            let mut text = String::new();
            let error = session
                .run_received(
                    &Cancel::new(),
                    |record| {
                        let ReceiveRecord::Text(record) = record else {
                            panic!("expected RTTY")
                        };
                        assert_eq!(record.segment, 1);
                        assert_eq!(record.dial_hz, 7_042_000);
                        assert!((start..end).contains(&record.event.utc));
                        text.push_str(&record.event.text);
                    },
                    |diagnostic| panic!("{diagnostic}"),
                    None,
                )
                .unwrap_err();
            (text, error)
        };
        let (text, _) = receive(Ok(ReadOutcome::Gap {
            kind: GapKind::Overflow,
            missing_samples: Some(42),
        }));
        assert_eq!(text, "CQ TEST 73");
        let (text, error) = receive(Err(std::io::Error::other("input ended").into()));
        assert!(error.is::<std::io::Error>());
        assert_eq!(text, "CQ TEST 73");
        let (text, error) = receive(Err(CaptureInvalidated::new("dial changed").into()));
        assert!(error.is::<CaptureInvalidated>());
        assert_eq!(text, "CQ TEST 7");
    }

    #[test]
    fn baudot_iq_known_text_and_negative_controls() {
        assert_eq!(
            replay(signal("CQ TEST 73", 45.45, 170.0, false), OFFSET),
            "CQ TEST 73"
        );
        assert_eq!(
            replay(signal("73 CQ 73 TEST", 45.45, 170.0, false), OFFSET),
            "73 CQ 73 TEST"
        );
        assert!(replay(signal("CQ TEST 73", 45.45, 170.0, true), OFFSET).is_empty());
        assert_ne!(
            replay(signal("CQ TEST 73", 60.0, 170.0, false), OFFSET),
            "CQ TEST 73"
        );
        assert_ne!(
            replay(signal("CQ TEST 73", 45.45, 400.0, false), OFFSET),
            "CQ TEST 73"
        );
        assert!(replay(signal("CQ TEST 73", 45.45, 170.0, false), OFFSET - 1500).is_empty());
    }

    #[test]
    fn quiet_baudot_iq_and_negative_controls() {
        let rate = 12_000;
        let offset = 1_000;
        let iq = signal_at(rate, offset, "CQ TEST 73", 45.45, 170.0, false);
        let noise = signal_at(rate, offset, "CQ TEST 73", 45.45, 170.0, true);
        let decode = |samples: &[Complex32], gain: f32, dial| {
            replay_at(rate, dial, samples.iter().map(|z| z * gain).collect())
        };
        for gain in [1.0, 0.01, 0.0001] {
            assert_eq!(decode(&iq, gain, offset), "CQ TEST 73", "gain {gain}");
        }
        assert!(decode(&iq, 0.0, offset).is_empty());
        assert!(decode(&noise, 0.01, offset).is_empty());
        for dial in [offset + 45, offset - 1500] {
            assert!(decode(&iq, 0.01, dial).is_empty(), "dial {dial}");
        }
    }

    #[test]
    #[ignore = "requires minimodem, a test-only independent reference"]
    fn minimodem_agrees_on_the_real_usb_slice() {
        use crate::slice::UsbSlice;
        let mut slice = UsbSlice::new(RATE, OFFSET).unwrap();
        let audio = signal("CQ TEST 73", 45.45, 170.0, false);
        let temp = tempfile::tempdir().unwrap();
        let wav = temp.path().join("rtty.wav");
        let mut writer = hound::WavWriter::create(
            &wav,
            hound::WavSpec {
                channels: 1,
                sample_rate: 12_000,
                bits_per_sample: 16,
                sample_format: hound::SampleFormat::Int,
            },
        )
        .unwrap();
        let mut write = |block: crate::slice::AudioBlock| {
            for value in block.mono {
                writer
                    .write_sample((value.clamp(-1.0, 1.0) * 32767.0).round() as i16)
                    .unwrap();
            }
        };
        for (i, samples) in audio.chunks(1637).enumerate() {
            if let Some(block) = slice
                .push(&IqBlock {
                    first_index: (i * 1637) as u64,
                    samples: samples.to_vec(),
                })
                .unwrap()
            {
                write(block);
            }
        }
        if let Some(block) = slice.finish().unwrap() {
            write(block);
        }
        writer.finalize().unwrap();
        let minimodem = std::env::var_os("TDIGI_MINIMODEM").unwrap_or_else(|| "minimodem".into());
        let output = std::process::Command::new(minimodem)
            .args([
                "--rx",
                "--quiet",
                "--confidence",
                "3",
                "--mark",
                "1585",
                "--space",
                "1415",
                "--file",
            ])
            .arg(&wav)
            .arg("rtty")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(output.stdout, b"CQ TEST 73");
    }
}
