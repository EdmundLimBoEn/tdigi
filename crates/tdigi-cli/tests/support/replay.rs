#[path = "mod.rs"]
mod shared;
use num_complex::Complex32;
use rand::SeedableRng;
use rand_chacha::ChaCha8Rng;
use rand_distr::{Distribution, Normal};
use shared::analytic::analytic_audio;
pub use shared::*;
use std::{
    env,
    io::{BufReader, Read},
};
use std::{
    f64::consts::TAU,
    fs::{self, File},
    io::{BufWriter, Write},
    path::{Path, PathBuf},
};

pub fn conjugate(input: &Path, output: &Path) {
    let mut reader = BufReader::new(File::open(input).unwrap());
    let mut writer = BufWriter::new(File::create(output).unwrap());
    let mut bytes = [0_u8; 8];
    for _ in 0..FRAMES {
        reader.read_exact(&mut bytes).unwrap();
        let q = f32::from_le_bytes(bytes[4..].try_into().unwrap());
        bytes[4..].copy_from_slice(&(-q).to_le_bytes());
        writer.write_all(&bytes).unwrap();
    }
    writer.flush().unwrap();
}

pub fn export_fixture(input: &Path) {
    export_fixture_to(input, "TDIGI_FIXTURE_DIR");
}

pub fn export_combined_fixture(input: &Path) {
    export_fixture_to(input, "TDIGI_COMBINED_FIXTURE_DIR");
}

fn export_fixture_to(input: &Path, variable: &str) {
    let Some(dir) = env::var_os(variable) else {
        return;
    };
    let dir = PathBuf::from(dir);
    fs::create_dir_all(&dir).unwrap();
    assert!(
        fs::read_dir(&dir).unwrap().next().is_none(),
        "{variable} must be new or empty: {}",
        dir.display()
    );
    let mut source = File::open(input).unwrap();
    let mut dest = File::create_new(dir.join(input.file_name().unwrap())).unwrap();
    std::io::copy(&mut source, &mut dest).unwrap();
}

/// Convert the saved, normalized CF32 capture to classic rtl_tcp's interleaved CU8.
pub fn quantize(input: &Path) -> Vec<u8> {
    let mut reader = BufReader::new(File::open(input).unwrap());
    let mut quantized = Vec::with_capacity((FRAMES * 2) as usize);
    let mut bytes = [0_u8; 4];
    for _ in 0..(2 * FRAMES) {
        reader.read_exact(&mut bytes).unwrap();
        let x = f32::from_le_bytes(bytes);
        quantized.push((x.clamp(-1.0, 1.0) * 127.5 + 127.5).round() as u8);
    }
    quantized
}

/// A 20 m, 2.048 MS/s recording for the actual spectrum/waterfall smoke.
pub fn wide_spectrum_fixture(root: &Path, output: &Path) {
    let rate = u64::from(tdigi_core::bands::PRESET_RATE);
    let sim = executable("TDIGI_FT8SIM", "ft8sim");
    let mut ft8 = analytic_audio(&sim, &root.join("wide-u1"), "CQ K1ABC FN42", "1200");
    let mut ft8b = analytic_audio(&sim, &root.join("wide-u2"), "K1ABC W9XYZ -12", "2200");
    for (samples, amplitude) in [(&mut ft8, 0.14), (&mut ft8b, 0.09)] {
        let peak = samples.iter().map(|s| s.norm()).fold(0.0_f32, f32::max);
        for sample in samples {
            *sample *= amplitude / peak;
        }
    }
    for (a, b) in ft8.iter_mut().zip(ft8b) {
        *a += b;
    }
    let ft4 = ft4_audio();
    let offset = |n: u64, hz: i64| {
        let phase = TAU * ((n as i64 * hz) % rate as i64) as f64 / rate as f64;
        Complex32::from_polar(1.0, phase as f32)
    };
    let mut rng = ChaCha8Rng::seed_from_u64(20_261_204);
    let noise = Normal::<f32>::new(0.0, 0.035).unwrap();
    let mut writer = BufWriter::new(File::create_new(output).unwrap());
    for n in 0..15 * rate {
        let t = n * 12_000;
        let i = (t / rate) as usize;
        let frac = (t % rate) as f32 / rate as f32;
        let audio = |samples: &[Complex32]| {
            samples[i] * (1.0 - frac) + samples[(i + 1) % samples.len()] * frac
        };
        let a = audio(&ft8);
        let b = audio(&ft4);
        let z = a * offset(n, 24_000)
            + b * 0.7 * offset(n, 30_000)
            + a * 0.45 * offset(n, 104_000)
            + b * 0.4 * offset(n, 200_000)
            + 0.055 * offset(n, 10_000)
            + 0.045 * offset(n, -30_000)
            + 0.075
                * (1.0 + 0.4 * offset(n, 3_000).re + 0.2 * offset(n, 8_000).re)
                * offset(n, 150_000)
            + Complex32::new(noise.sample(&mut rng), noise.sample(&mut rng));
        writer.write_all(&z.re.to_le_bytes()).unwrap();
        writer.write_all(&z.im.to_le_bytes()).unwrap();
    }
    writer.flush().unwrap();
    assert_eq!(fs::metadata(output).unwrap().len(), 15 * rate * 8);
}
