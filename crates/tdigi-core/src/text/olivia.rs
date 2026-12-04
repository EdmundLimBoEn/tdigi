//! RX-only FFI adapter. The upstream decoder is persistent per tuned slice.
use crate::Result;
use std::{ffi::c_void, ptr::NonNull};

const BLOCK: usize = 497;

unsafe extern "C" {
    fn tdigi_olivia_new(tones: u32) -> *mut c_void;
    fn tdigi_olivia_free(rx: *mut c_void);
    fn tdigi_olivia_push(
        rx: *mut c_void,
        input: *const f32,
        len: u32,
        output: *mut u8,
        capacity: u32,
    ) -> i32;
}

pub struct Olivia {
    rx: NonNull<c_void>,
    input: [f32; BLOCK],
    fill: usize,
}

// SAFETY: each handle owns independent C++ state, exclusively operated through &mut self.
unsafe impl Send for Olivia {}

impl Olivia {
    pub fn new(tones: u32) -> Result<Self> {
        // SAFETY: the C ABI returns a unique owned handle or null on failure.
        let rx = NonNull::new(unsafe { tdigi_olivia_new(tones) })
            .ok_or("Olivia receiver initialization failed")?;
        Ok(Self {
            rx,
            input: [0.0; BLOCK],
            fill: 0,
        })
    }

    pub fn push(&mut self, sample: f32) -> Result<Option<String>> {
        self.input[self.fill] = sample;
        self.fill += 1;
        if self.fill != BLOCK {
            return Ok(None);
        }
        self.fill = 0;
        let mut bytes = [0; 128];
        // SAFETY: the handle is alive; both buffers are valid for the supplied lengths.
        let count = unsafe {
            tdigi_olivia_push(
                self.rx.as_ptr(),
                self.input.as_ptr(),
                BLOCK as u32,
                bytes.as_mut_ptr(),
                bytes.len() as u32,
            )
        };
        if !(0..=bytes.len() as i32).contains(&count) {
            return Err("Olivia receiver processing failed".into());
        }
        let text: String = bytes[..count as usize]
            .iter()
            .copied()
            .filter(|ch| ch.is_ascii_graphic() || matches!(ch, b' ' | b'\r' | b'\n'))
            .map(char::from)
            .collect();
        Ok((!text.is_empty()).then_some(text))
    }
}

impl Drop for Olivia {
    fn drop(&mut self) {
        // SAFETY: ownership is unique and the handle is destroyed exactly once.
        unsafe { tdigi_olivia_free(self.rx.as_ptr()) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Cancel, Session,
        config::Slice,
        decoder::Mode,
        session::ReceiveRecord,
        source::{IqBlock, IqSource, SourceInfo},
    };
    use num_complex::Complex32;
    use std::{path::Path, process::Command};
    use time::macros::datetime;

    const RATE: u32 = 24_000;
    const OFFSET: i64 = 7000;

    struct Fixture(Vec<Complex32>, usize);
    impl IqSource for Fixture {
        fn info(&self) -> SourceInfo {
            SourceInfo {
                rate_hz: RATE,
                rf_center_hz: 14_100_000,
                start_utc: datetime!(2026-12-04 12:00 UTC),
            }
        }
        fn read_block(&mut self, _: &Cancel) -> Result<Option<IqBlock>> {
            if self.1 == self.0.len() {
                return Ok(None);
            }
            let end = (self.1 + 4093).min(self.0.len());
            let block = IqBlock {
                first_index: self.1 as u64,
                samples: self.0[self.1..end].to_vec(),
            };
            self.1 = end;
            Ok(Some(block))
        }
    }

    fn signal(generator: &Path, tones: u32, message: &str, noise_only: bool) -> Vec<Complex32> {
        let generated = Command::new(generator)
            .args([tones.to_string(), message.to_owned()])
            .output()
            .unwrap();
        assert!(generated.status.success());
        let pcm: Vec<f32> = generated
            .stdout
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| f32::from_le_bytes(*b))
            .collect();
        let peak = pcm.iter().copied().map(f32::abs).fold(0.0, f32::max);
        let mut seed = 99173u32;
        (0..pcm.len() * 3)
            .map(|i| {
                let a = pcm[i / 3];
                let b = pcm.get(i / 3 + 1).copied().unwrap_or(0.0);
                let interpolated = (a + (b - a) * (i % 3) as f32 / 3.0) * 0.9 / peak;
                let phase =
                    std::f64::consts::TAU * (OFFSET as f64 * i as f64 / f64::from(RATE)).fract();
                let mut noise = || {
                    seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                    (seed as f32 / u32::MAX as f32 - 0.5) * 0.04
                };
                let z = if noise_only {
                    Complex32::default()
                } else {
                    Complex32::from_polar(interpolated, phase as f32)
                };
                z + Complex32::new(noise(), noise())
            })
            .collect()
    }

    fn replay(samples: Vec<Complex32>, mode: Mode, offset: i64) -> String {
        let slice = Slice {
            name: "olivia".into(),
            mode,
            offset_hz: offset,
            decoder: "olivia".into(),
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
                    assert_eq!(record.slice, "olivia");
                    text.push_str(&record.event.text);
                },
                |_| {},
                None,
            )
            .unwrap();
        eprintln!("{mode:?} replay: {:.2?} {text:?}", start.elapsed());
        text
    }

    #[test]
    #[ignore = "requires test-only standalone fldigi Olivia waveform generator"]
    fn exact_olivia_8_and_16_through_iq() {
        let path = std::env::var_os("TDIGI_OLIVIA_FIXTURE").expect("set fixture generator");
        let generator = Path::new(&path);
        for (tones, mode) in [(8, Mode::Olivia), (16, Mode::Olivia16)] {
            assert_eq!(
                replay(signal(generator, tones, "CQ TEST 73", false), mode, OFFSET),
                "CQ TEST 73"
            );
            assert_eq!(
                replay(
                    signal(generator, tones, "Radio A2 test.", false),
                    mode,
                    OFFSET
                ),
                "Radio A2 test."
            );
            assert!(replay(signal(generator, tones, "CQ TEST 73", true), mode, OFFSET).is_empty());
            assert_ne!(
                replay(
                    signal(generator, tones, "CQ TEST 73", false),
                    mode,
                    OFFSET - 2000
                ),
                "CQ TEST 73"
            );
        }
    }

    #[test]
    fn silence_produces_no_olivia_text() {
        for tones in [8, 16] {
            let mut decoder = Olivia::new(tones).unwrap();
            for _ in 0..360_000 {
                assert!(decoder.push(0.0).unwrap().is_none());
            }
        }
    }
}
