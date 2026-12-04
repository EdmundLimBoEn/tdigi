use num_complex::Complex32;
use rand::SeedableRng;
use rand_chacha::ChaCha8Rng;
use rand_distr::{Distribution, Normal};
use rustfft::FftPlanner;
use std::{
    env,
    f64::consts::TAU,
    fs::{self, File},
    io::{BufReader, BufWriter, Cursor, Read, Write},
    path::{Path, PathBuf},
    process::Command,
};

pub const RATE: u32 = 240_000;
pub const CENTER: i64 = 14_050_000;
pub const OFFSET: i64 = 24_000;
pub const FT4_OFFSET: i64 = 30_000;
pub const START: &str = "2026-12-04T12:00:00Z";
pub const FRAMES: u64 = 15 * RATE as u64;

pub fn executable(env_var: &str, name: &str) -> PathBuf {
    let filename = format!("{name}{}", env::consts::EXE_SUFFIX);
    let candidate = env::var_os(env_var)
        .map(PathBuf::from)
        .or_else(|| {
            env::var_os("PATH").and_then(|path| {
                env::split_paths(&path)
                    .map(|dir| dir.join(&filename))
                    .find(|p| p.is_file())
            })
        })
        .unwrap_or_else(|| panic!("install WSJT-X or set {env_var} to the {filename} executable"));
    fs::canonicalize(&candidate)
        .unwrap_or_else(|e| panic!("cannot resolve {}: {e}", candidate.display()))
}

fn analytic_audio(simulator: &Path, folder: &Path, message: &str, tone: &str) -> Vec<Complex32> {
    fs::create_dir(folder).unwrap();
    let output = Command::new(simulator)
        .current_dir(folder)
        .env("LC_ALL", "C")
        .args([message, tone, "0", "0", "0", "1", "99"])
        .output()
        .expect("start ft8sim");
    assert!(
        output.status.success(),
        "ft8sim failed: {} {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );

    let wav =
        hound::WavReader::open(folder.join("000000_000001.wav")).expect("ft8sim produces slot WAV");
    assert_eq!(wav.duration(), 180_000);
    analytic_wav(wav, 180_000)
}

fn analytic_wav(mut wav: hound::WavReader<impl Read>, slot_frames: usize) -> Vec<Complex32> {
    let spec = wav.spec();
    assert_eq!(spec.channels, 1);
    assert_eq!(spec.sample_rate, 12_000);
    assert_eq!(spec.bits_per_sample, 16);
    assert_eq!(spec.sample_format, hound::SampleFormat::Int);

    let mut samples: Vec<_> = wav
        .samples::<i16>()
        .map(|x| Complex32::new(x.unwrap() as f32 / 32_768.0, 0.0))
        .collect();
    assert!(samples.len() <= slot_frames);
    samples.resize(slot_frames, Complex32::default());
    let n = samples.len();

    // Test-only signal construction, independent of the receiver's mixer, resampler and FIR.
    let mut plan = FftPlanner::new();
    plan.plan_fft_forward(n).process(&mut samples);
    for bin in &mut samples[1..n / 2] {
        *bin *= 2.0;
    }
    samples[n / 2 + 1..].fill(Complex32::default());
    plan.plan_fft_inverse(n).process(&mut samples);
    for value in &mut samples {
        *value /= n as f32;
    }
    samples
}

/// Build the on-disk capture exclusively from the three independent ft8sim files.
pub fn fixture(root: &Path) -> PathBuf {
    fixture_with_ft4(root, false)
}

/// The two reference WAVs are outputs of ft4sim_mult (see data/regenerate-ft4.sh).
/// Each contains just over six seconds of audio, padded to a 7.5 s UTC period.
pub fn combined_fixture(root: &Path) -> PathBuf {
    fixture_with_ft4(root, true)
}

fn ft4_audio() -> Vec<Complex32> {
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

fn fixture_with_ft4(root: &Path, include_ft4: bool) -> PathBuf {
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
