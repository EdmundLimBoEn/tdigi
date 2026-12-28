use super::*;
use num_complex::Complex32;
use rustfft::FftPlanner;
use std::f64::consts::TAU;

const CENTER: i64 = 14_050_000;

pub(super) fn tone(hz: f64, t: f64) -> Complex32 {
    Complex32::from_polar(1.0, (TAU * hz * t).rem_euclid(TAU) as f32)
}

// Independent deterministic IQ fixture noise, indexed by captured sample.
fn noise(n: u64) -> Complex32 {
    let uniform = |phase: u64| {
        let mut x = n.wrapping_add(phase).wrapping_add(0x9e3779b97f4a7c15);
        x = (x ^ (x >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
        x = (x ^ (x >> 27)).wrapping_mul(0x94d049bb133111eb);
        x ^= x >> 31;
        ((x >> 40) as f32 / 16_777_216.0) * 2.0 - 1.0
    };
    Complex32::new(uniform(0), uniform(7_913_117))
}

pub(super) fn plan(mode: ListenMode, offset: i64) -> VfoPlan {
    let mut plan = VfoPlan::new(CENTER + offset, mode);
    plan.agc = false;
    plan.volume = 1.0;
    plan
}

fn recover(
    rate: u32,
    plan: VfoPlan,
    output_rate: u32,
    duration: f64,
    samples: impl Fn(f64) -> Complex32,
) -> Vec<f32> {
    recover_using(
        Demodulator::new(rate, CENTER, plan, output_rate).unwrap(),
        rate,
        output_rate,
        duration,
        samples,
    )
}

pub(super) fn recover_using(
    mut dsp: Demodulator,
    rate: u32,
    output_rate: u32,
    duration: f64,
    samples: impl Fn(f64) -> Complex32,
) -> Vec<f32> {
    let count = (duration * f64::from(rate)) as usize;
    let mut output = Vec::new();
    let mut n = 0;
    for size in [1, 721, 14_015, 453, 16_384, 33].into_iter().cycle() {
        if n == count {
            break;
        }
        let end = (n + size).min(count);
        let block: Vec<_> = (n..end)
            .map(|k| samples(k as f64 / f64::from(rate)))
            .collect();
        output.extend(dsp.push(&block).unwrap());
        n = end;
    }
    output.extend(dsp.finish().unwrap());
    assert_eq!(output.len(), count * output_rate as usize / rate as usize);
    assert!(dsp.finish().unwrap().is_empty());
    assert!(output.iter().all(|x| x.is_finite() && x.abs() <= 1.0));
    output
}

/// Hann-windowed one-second FFT; bin index equals frequency in integer Hz.
pub(super) fn spectrum(audio: &[f32], rate: u32) -> Vec<f32> {
    let audio = &audio[rate as usize / 5..rate as usize * 6 / 5];
    let mut bins: Vec<_> = audio
        .iter()
        .enumerate()
        .map(|(n, x)| {
            let weight = 0.5 - 0.5 * (TAU * n as f64 / audio.len() as f64).cos() as f32;
            Complex32::new(x * weight, 0.0)
        })
        .collect();
    FftPlanner::new()
        .plan_fft_forward(bins.len())
        .process(&mut bins);
    let n = bins.len();
    bins[..n / 2]
        .iter()
        .map(|z| z.norm() * 4.0 / n as f32)
        .collect()
}

pub(super) fn peak_hz(bins: &[f32]) -> usize {
    bins.iter()
        .enumerate()
        .max_by(|a, b| a.1.total_cmp(b.1))
        .unwrap()
        .0
}

fn assert_tone(bins: &[f32], expected_hz: usize, amplitude: std::ops::Range<f32>) {
    let peak = peak_hz(bins);
    assert!(
        peak.abs_diff(expected_hz) <= 2,
        "expected {expected_hz}, observed peak {peak}"
    );
    assert!(
        amplitude.contains(&bins[peak]),
        "peak {peak} amplitude {} outside {amplitude:?}",
        bins[peak]
    );
}

#[test]
fn signed_sidebands_and_aliases() {
    for (rate, output_rate, offset) in [
        (240_000, 48_000, 24_013),
        (2_048_000, 48_000, -24_013),
        (250_050, 44_100, 24_013),
    ] {
        for (mode, expected, rejected) in [
            (ListenMode::Usb, 1_200, 2_000),
            (ListenMode::Lsb, 2_000, 1_200),
        ] {
            let audio = recover(rate, plan(mode, offset), output_rate, 1.3, |t| {
                tone(offset as f64, t)
                    * (tone(1_200.0, t) + tone(-2_000.0, t) + tone(14_200.0, t))
                    * 0.22
                    + noise((t * f64::from(rate)).round() as u64) * 0.001
            });
            let bins = spectrum(&audio, output_rate);
            assert_tone(&bins, expected, 0.18..0.25);
            eprintln!(
                "{mode:?}: IQ {rate}, PCM {output_rate}, peak {} Hz, desired {:.6}, unwanted {:.1} dBc, alias {:.1} dBc",
                peak_hz(&bins),
                bins[expected],
                20.0 * (bins[rejected] / bins[expected]).log10(),
                20.0 * (bins[2_200] / bins[expected]).log10(),
            );
            assert!(
                bins[rejected] < bins[expected] * 0.00562,
                "{mode:?} at {rate}: unwanted {} dBc",
                20.0 * (bins[rejected] / bins[expected]).log10()
            );
            assert!(
                bins[2_200] < bins[expected] * 0.00562,
                "{mode:?}: alias {}",
                bins[2_200]
            );
        }
    }
    let mut narrowed = plan(ListenMode::Usb, -15_000);
    narrowed.high_hz = 1_000;
    let audio = recover(240_000, narrowed, 48_000, 1.3, |t| {
        tone(-15_000.0, t) * (tone(800.0, t) + tone(1_800.0, t)) * 0.3
    });
    let bins = spectrum(&audio, 48_000);
    assert_tone(&bins, 800, 0.27..0.33);
    assert!(bins[1_800] < bins[800] * 0.00562);
}

#[test]
fn am_recovers_envelope_and_rejects_blocker() {
    for (rate, offset) in [(240_000, -17_000), (2_048_000, 17_000)] {
        let audio = recover(rate, plan(ListenMode::Am, offset), 48_000, 1.3, |t| {
            tone(offset as f64, t)
                * Complex32::from_polar(0.5, 0.934)
                * (1.0 + 0.4 * (TAU * 1_000.0 * t).sin() as f32)
                + tone((offset + 8_000) as f64, t) * 0.2
        });
        let bins = spectrum(&audio, 48_000);
        assert_tone(&bins, 1_000, 0.18..0.22);
        eprintln!(
            "AM: IQ {rate}, peak {} Hz, amplitude {:.6}, residual DC {:.6}",
            peak_hz(&bins),
            bins[1000],
            bins[0]
        );
        assert!(bins[0] < 0.001);
        assert!(bins[8_000] < bins[1_000] * 0.00562);
    }
}

#[test]
fn fm_tones_have_correct_peak_polarity_and_deviation_scale() {
    for (mode, rate, offset, deviation, half_width) in [
        (ListenMode::Nfm, 240_000, 17_000, 2_500.0, 6_250),
        (ListenMode::Nfm, 2_048_000, -17_000, 5_000.0, 9_000),
        (ListenMode::Wfm, 240_000, 0, 75_000.0, 90_000),
        (ListenMode::Wfm, 2_048_000, -20_000, 75_000.0, 90_000),
    ] {
        let mut p = plan(mode, offset);
        p.low_hz = -half_width;
        p.high_hz = half_width;
        let audio = recover(rate, p, 48_000, 1.3, |t| {
            tone(offset as f64, t)
                * Complex32::from_polar(
                    0.7,
                    (-deviation / 1_000.0 * (TAU * 1_000.0 * t).cos()) as f32,
                )
        });
        let bins = spectrum(&audio, 48_000);
        assert_tone(&bins, 1_000, 0.87..1.06);
        let signed = audio
            .iter()
            .enumerate()
            .skip(9_600)
            .take(48_000)
            .map(|(n, x)| x * (TAU * 1_000.0 * n as f64 / 48_000.0).sin() as f32)
            .sum::<f32>()
            / 24_000.0;
        eprintln!(
            "{mode:?}: IQ {rate}, peak {} Hz, deviation scale {:.6}, signed correlation {signed:.6}",
            peak_hz(&bins),
            bins[1000]
        );
        assert!(signed > 0.7, "{mode:?} {rate}: signed correlation {signed}");
    }
}

#[test]
fn wfm_mono_pilot_rejection_and_deemphasis() {
    let mut p = plan(ListenMode::Wfm, 0);
    let fixture = |t: f64| {
        let phase = -75_000.0
            * (0.45 / 1_000.0 * (TAU * 1_000.0 * t).cos()
                + 0.2 / 10_000.0 * (TAU * 10_000.0 * t).cos()
                + 0.1 / 19_000.0 * (TAU * 19_000.0 * t).cos());
        Complex32::from_polar(0.8, phase as f32)
    };
    let audio = recover(240_000, p, 48_000, 1.3, fixture);
    let a = spectrum(&audio, 48_000);
    p.deemphasis_us = 75;
    let audio = recover(240_000, p, 48_000, 1.3, fixture);
    let b = spectrum(&audio, 48_000);
    assert_tone(&a, 1_000, 0.39..0.46);
    assert!(
        a[19_000] < 0.1 * 0.001778,
        "pilot dBc {}",
        20.0 * (a[19_000] / 0.1).log10()
    );
    assert!(b[19_000] < 0.1 * 0.001778);
    eprintln!(
        "WFM: pilot attenuation {:.1} dB (50 us), {:.1} dB (75 us)",
        20.0 * (a[19_000] / 0.1).log10(),
        20.0 * (b[19_000] / 0.1).log10()
    );
    let expected_ratio = |hz: f64| {
        let gain = |tau: f64| {
            let alpha = 1.0 - (-1.0 / (240_000.0 * tau)).exp();
            alpha
                / (1.0 + (1.0 - alpha).powi(2) - 2.0 * (1.0 - alpha) * (TAU * hz / 240_000.0).cos())
                    .sqrt()
        };
        gain(75e-6) / gain(50e-6)
    };
    for hz in [1_000, 10_000] {
        let measured = f64::from(b[hz] / a[hz]);
        eprintln!(
            "WFM deemphasis: {hz} Hz 75/50 us gain ratio {measured:.5}, expected {:.5}",
            expected_ratio(hz as f64)
        );
        assert!(
            (measured - expected_ratio(hz as f64)).abs() < 0.03,
            "{hz}: {measured}"
        );
    }
}

#[test]
fn cw_bfo_sign_and_squelch() {
    for (rate, offset, expected) in [(240_000, 100, 800), (2_048_000, -100, 600)] {
        let audio = recover(rate, plan(ListenMode::Cw, -16_000), 48_000, 1.6, |t| {
            if t > 1.3 {
                Complex32::default()
            } else {
                tone((-16_000 + offset) as f64, t) * 0.4
            }
        });
        let bins = spectrum(&audio, 48_000);
        assert_tone(&bins, expected, 0.37..0.43);
        eprintln!(
            "CW: IQ {rate}, RF relative {offset} Hz, BFO 700 Hz, peak {} Hz",
            peak_hz(&bins)
        );
        assert!(audio[71_999..].iter().all(|x| x.abs() < 0.0001));
    }
    let mut p = plan(ListenMode::Cw, 0);
    p.squelch_db = Some(-25.0);
    let audio = recover(240_000, p, 48_000, 2.0, |t| {
        let amplitude = if (0.4..0.8).contains(&t) { 0.2 } else { 0.01 };
        tone(100.0, t) * amplitude
    });
    let rms = |start: f64, end: f64| {
        let frames = &audio[(start * 48_000.0) as usize..(end * 48_000.0) as usize];
        (frames.iter().map(|x| x * x).sum::<f32>() / frames.len() as f32).sqrt()
    };
    assert!(rms(0.1, 0.3) < 0.0001);
    assert!(rms(0.5, 0.7) > 0.12);
    assert!(rms(0.87, 0.9) > 0.005, "squelch hang lost");
    assert!(rms(1.1, 1.3) < 0.0001);
}

#[test]
fn widening_usb_passband_admits_the_previously_rejected_tone() {
    let mut p = plan(ListenMode::Usb, 21_000);
    let fixture = |t| tone(22_000.0, t) * 0.08 + tone(24_100.0, t) * 0.45;
    let narrow = spectrum(&recover(240_000, p, 48_000, 1.3, fixture), 48_000);
    p.high_hz = 3_300;
    let wide = spectrum(&recover(240_000, p, 48_000, 1.3, fixture), 48_000);
    assert!((0.07..0.09).contains(&narrow[1000]));
    assert!((0.07..0.09).contains(&wide[1000]));
    assert!((0.40..0.49).contains(&wide[3100]));
    assert!(narrow[3100] < wide[3100] * 10f32.powf(-45.0 / 20.0));
}

#[test]
fn volume_mute_agc_and_short_tail() {
    let mut p = plan(ListenMode::Usb, 0);
    let fixture = |t| tone(1_200.0, t) * 0.25;
    let audio = recover(240_000, p, 48_000, 1.3, fixture);
    p.volume = 0.5;
    let half = recover(240_000, p, 48_000, 1.3, fixture);
    let reference = spectrum(&audio, 48_000)[1200];
    assert!((spectrum(&half, 48_000)[1200] / reference - 0.5).abs() < 0.001);
    p.volume = 0.0;
    let muted = recover(240_000, p, 48_000, 0.1, fixture);
    assert!(muted.iter().all(|&x| x == 0.0));
    p.volume = 1.0;
    p.agc = true;
    let agc = recover(240_000, p, 48_000, 3.0, |t| {
        tone(1_200.0, t) * if t < 1.5 { 0.6 } else { 0.04 }
    });
    let rms = |start: f64, end: f64| {
        let frames = &agc[(start * 48_000.0) as usize..(end * 48_000.0) as usize];
        (frames.iter().map(|x| x * x).sum::<f32>() / frames.len() as f32).sqrt()
    };
    assert!((0.105..0.15).contains(&rms(1.1, 1.4)));
    assert!((0.08..0.15).contains(&rms(2.7, 2.9)));
    for n in [1, 19, 20, 21, 4_801] {
        let mut dsp = Demodulator::new(250_050, CENTER, p, 44_100).unwrap();
        let mut out = dsp.push(&vec![Complex32::default(); n]).unwrap();
        out.extend(dsp.finish().unwrap());
        assert_eq!(out.len(), n * 44_100 / 250_050);
        assert!(out.iter().all(|&x| x == 0.0));
    }
}

#[test]
fn cancelling_the_tail_still_finalizes_only_the_wav_already_written() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("cancelled.wav");
    let mut output = WavSink::new(&path, 48_000).unwrap();
    output.write_mono(u64::MAX, &[0.125, -0.25]).unwrap();
    let cancel = crate::Cancel::new();
    cancel.cancel();
    output.finish_with_tail(u64::MAX, &[0.5], &cancel).unwrap();
    let mut wav = hound::WavReader::open(path).unwrap();
    let frames = wav
        .samples::<f32>()
        .collect::<std::result::Result<Vec<_>, _>>()
        .unwrap();
    assert_eq!(frames, [0.125, -0.25]);
}

#[test]
fn null_and_wav_match_captured_pcm_and_reject_stale_generation() {
    let pcm = recover(240_000, plan(ListenMode::Usb, 10_000), 48_000, 0.1, |t| {
        tone(11_200.0, t) * 0.4
    });
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("listen.wav");
    let mut null = NullSink::new(48_000);
    let mut wav = WavSink::new(&path, 48_000).unwrap();
    for sink in [
        &mut null as &mut dyn AudioSink,
        &mut wav as &mut dyn AudioSink,
    ] {
        sink.invalidate(3);
        assert_eq!(sink.write_mono(2, &pcm).unwrap().dropped, pcm.len());
        for chunk in pcm.chunks(113) {
            assert_eq!(sink.write_mono(3, chunk).unwrap().written, chunk.len());
        }
        sink.finish().unwrap();
    }
    let mut wav = hound::WavReader::open(path).unwrap();
    assert_eq!(wav.spec().sample_rate, 48_000);
    assert_eq!(wav.spec().channels, 1);
    let saved = wav
        .samples::<f32>()
        .collect::<std::result::Result<Vec<_>, _>>()
        .unwrap();
    assert_eq!(saved, pcm);
    assert_eq!(null.frames(), pcm.len() as u64);
    assert!(null.peak() > 0.35);
}

#[test]
fn odd_pcm_rate_uses_bounded_sinc_chunks() {
    let output_rate = 47_999;
    let p = plan(ListenMode::Usb, -5_000);
    let mut dsp = Demodulator::new(240_000, CENTER, p, output_rate).unwrap();
    // A coprime rate would take a full second of capture with exact-rational
    // FFT conversion. It must produce real audio after a short initial delay.
    let first: Vec<_> = (0..24_000)
        .map(|n| tone(-3_800.0, n as f64 / 240_000.0) * 0.3)
        .collect();
    let audio = dsp.push(&first).unwrap();
    assert!(audio.len() > output_rate as usize / 25);
    let audio = recover(240_000, p, output_rate, 1.3, |t| tone(-3_800.0, t) * 0.3);
    assert_tone(&spectrum(&audio, output_rate), 1_200, 0.27..0.33);
}

#[test]
fn extreme_iq_does_not_advance_listening_audio() {
    let mut dsp = Demodulator::new(240_000, CENTER, plan(ListenMode::Usb, 10_000), 48_000).unwrap();
    let mut invalid = [Complex32::new(0.0, 1.0); 50];
    invalid[49].im = f32::MIN;
    assert!(dsp.push(&invalid).is_err());
    let mut audio = dsp.push(&[Complex32::default(); 50]).unwrap();
    audio.extend(dsp.finish().unwrap());
    assert_eq!(audio, [0.0; 10]);
}

#[test]
fn validate_mode_rate_and_edges() {
    let wfm = plan(ListenMode::Wfm, 0);
    assert!(!wfm.fits(CENTER, 239_950));
    assert!(wfm.fits(CENTER, 240_000));
    assert!(!plan(ListenMode::Wfm, 2_000).fits(CENTER, 240_000));
    assert!(plan(ListenMode::Usb, 100_000).fits(CENTER, 240_000));
    assert!(!plan(ListenMode::Usb, 106_000).fits(CENTER, 240_000));
    let mut usb = plan(ListenMode::Usb, 0);
    usb.low_hz = -100;
    assert!(usb.validate(240_000).is_err());
    usb = VfoPlan::new(i64::MAX, ListenMode::Usb);
    assert!(usb.validate(240_000).is_err());
    usb.volume = f32::NAN;
    assert!(usb.validate(240_000).is_err());
}

#[test]
fn listening_dial_and_guarded_rf_must_both_be_positive() {
    use crate::radio::{RfFootprint, TuningCapability, plan_center, usable_half_width};

    let rate = 240_000;
    let center = 108_000;
    for (mode, first) in [
        (ListenMode::Usb, 1),
        (ListenMode::Lsb, 2_801),
        (ListenMode::Cw, 351),
        (ListenMode::Am, 5_801),
        (ListenMode::Nfm, 7_451),
        (ListenMode::Wfm, 107_001),
    ] {
        for dial in [first - 1, first] {
            let plan = VfoPlan::new(dial, mode);
            let (low_hz, high_hz) = plan.footprint().unwrap();
            let placement = plan_center(
                &TuningCapability::Fixed,
                center,
                usable_half_width(rate),
                RfFootprint { low_hz, high_hz },
                &[],
            );
            let valid = dial == first;
            assert_eq!(dial > 0 && placement.is_ok(), valid, "{plan:?}");
            assert_eq!(plan.validate(rate).is_ok(), valid, "{plan:?}");
            assert_eq!(plan.fits(center, rate), valid, "{plan:?}");
        }
    }
}
