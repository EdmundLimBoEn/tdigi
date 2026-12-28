use num_complex::Complex32;
use rand::SeedableRng;
use rand_chacha::ChaCha8Rng;
use rand_distr::{Distribution, Normal};
#[path = "../../../test-support/analytic.rs"]
pub(super) mod analytic;
use analytic::{analytic_audio, analytic_wav};
use std::{
    f64::consts::TAU,
    fs::{self, File},
    io::{BufWriter, Cursor, Write},
    path::{Path, PathBuf},
};

pub const RATE: u32 = 240_000;
pub const CENTER: i64 = 14_050_000;
pub const OFFSET: i64 = 24_000;
pub const FT4_OFFSET: i64 = 30_000;
pub const START: &str = "2026-12-04T12:00:00Z";
pub const FRAMES: u64 = 15 * RATE as u64;

mod tool;
pub use tool::executable;

pub fn ft4_audio() -> Vec<Complex32> {
    [
        include_bytes!("../data/ft4-first.wav"),
        include_bytes!("../data/ft4-second.wav"),
    ]
    .into_iter()
    .flat_map(|bytes| {
        let wav = hound::WavReader::new(Cursor::new(bytes)).unwrap();
        assert_eq!(wav.duration(), 72_576);
        let mut audio = analytic_wav(wav, 90_000);
        let peak = audio.iter().map(|s| s.norm()).fold(0.0_f32, f32::max);
        for sample in &mut audio {
            *sample *= 0.18 / peak;
        }
        audio
    })
    .collect()
}

pub fn fixture(root: &Path, include_ft4: bool) -> PathBuf {
    let sim = executable("TDIGI_FT8SIM", "ft8sim");
    let mut upper = analytic_audio(&sim, &root.join("u1"), "CQ K1ABC FN42", "1200");
    let upper2 = analytic_audio(&sim, &root.join("u2"), "K1ABC W9XYZ -12", "2200");
    let lower = analytic_audio(&sim, &root.join("lower"), "CQ W9XYZ EN37", "1750");
    for ((sample, u2), l) in upper.iter_mut().zip(upper2).zip(lower) {
        *sample = *sample * 0.22 + u2 * 0.16 + l.conj() * 0.20;
    }
    let ft4 = include_ft4.then(ft4_audio);

    let path = root.join(if include_ft4 {
        "combined.cf32"
    } else {
        "sample.cf32"
    });
    let mut writer = BufWriter::new(File::create(&path).unwrap());
    let mut rng = ChaCha8Rng::seed_from_u64(20_261_204);
    let noise = Normal::<f32>::new(0.0, 0.06).unwrap();
    for n in 0..FRAMES {
        let t = n * 12_000;
        let i = (t / u64::from(RATE)) as usize;
        let frac = (t % u64::from(RATE)) as f32 / RATE as f32;
        let baseband = upper[i] * (1.0 - frac) + upper[(i + 1) % upper.len()] * frac;
        let phase = TAU * ((n * OFFSET as u64) % u64::from(RATE)) as f64 / f64::from(RATE);
        let mut z = baseband * Complex32::from_polar(1.0, phase as f32)
            + Complex32::new(noise.sample(&mut rng), noise.sample(&mut rng));
        if let Some(ft4) = &ft4 {
            let baseband = ft4[i] * (1.0 - frac) + ft4[(i + 1) % ft4.len()] * frac;
            let phase = TAU * ((n * FT4_OFFSET as u64) % u64::from(RATE)) as f64 / f64::from(RATE);
            z += baseband * Complex32::from_polar(1.0, phase as f32);
        }
        writer.write_all(&z.re.to_le_bytes()).unwrap();
        writer.write_all(&z.im.to_le_bytes()).unwrap();
    }
    writer.flush().unwrap();
    assert_eq!(fs::metadata(&path).unwrap().len(), FRAMES * 8);
    path
}
