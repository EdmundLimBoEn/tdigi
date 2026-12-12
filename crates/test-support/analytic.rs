use num_complex::Complex32;
use rustfft::FftPlanner;
use std::{fs, io::Read, path::Path, process::Command};

pub fn analytic_audio(
    simulator: &Path,
    folder: &Path,
    message: &str,
    tone: &str,
) -> Vec<Complex32> {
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

pub fn analytic_wav(mut wav: hound::WavReader<impl Read>, slot_frames: usize) -> Vec<Complex32> {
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
