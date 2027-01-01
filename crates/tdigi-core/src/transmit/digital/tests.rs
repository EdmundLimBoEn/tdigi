use super::*;
use std::{io::Cursor, process::Command};

fn station() -> Settings {
    let mut settings = Settings::default();
    settings.station.call = "K1ABC".into();
    settings.transmit.enabled = true;
    settings.transmit.watchdog_seconds = 60;
    settings
}
fn request(profile: Profile, message: &str) -> Request {
    Request {
        profile,
        message: message.into(),
        dial_hz: 14_078_000,
        max_seconds: 45,
        reply_to_utc: None,
    }
}

// A ramp in resampling ratio introduces both sample-clock error and a
// changing carrier offset. Preserve slot lengths and add a fractional delay.
fn fuzz(pcm: &[i16], seed: u32) -> Vec<i16> {
    let mut state = seed;
    let mut noise = || {
        state = state.wrapping_mul(1664525).wrapping_add(1013904223);
        (state as f64 / u32::MAX as f64 - 0.5) * 360.
    };
    let n = pcm.len() as f64;
    let sign = if seed % 2 == 1 { 1. } else { -1. };
    (0..pcm.len())
        .map(|i| {
            let t = i as f64;
            let at = t - (seed % 173) as f64 - 0.25 + sign * 0.0002 * t * t / n;
            let sample = if at < 0. || at >= n - 1. {
                0.
            } else {
                let j = at as usize;
                f64::from(pcm[j]) * (1. - at.fract()) + f64::from(pcm[j + 1]) * at.fract()
            };
            (sample + noise()) as i16
        })
        .collect()
}

fn verify(profile: Profile, message: &str, expected: &str) -> Waveform {
    let cancel = Cancel::new();
    let wave = request(profile, message)
        .generate(&station(), &cancel)
        .unwrap_or_else(|e| panic!("{profile:?} {message}: {e}"));
    let mut writer = Cursor::new(Vec::new());
    wave.write_wav(&mut writer).unwrap();
    writer.rewind().unwrap();
    let mut wav = hound::WavReader::new(writer).unwrap();
    assert_eq!(wav.spec().channels, 1);
    assert_eq!(wav.spec().sample_rate, 12000);
    let pcm: Vec<_> = wav.samples::<i16>().map(|s| s.unwrap()).collect();
    for seed in [43, 156] {
        let decoded = wave
            .decode(&fuzz(&pcm, seed), &cancel)
            .unwrap_or_else(|e| panic!("{profile:?} seed {seed}: {e}"));
        assert_eq!(decoded, expected, "{profile:?} seed {seed}");
    }
    eprintln!(
        "{profile:?} {} samples, {} frames: {:?}",
        pcm.len(),
        wave.frames.len(),
        wave.decoded
    );
    wave
}

#[test]
fn continuous_text_tolerates_noise_drift_and_timing() {
    let rtty = verify(
        Profile::Rtty,
        "CQ K1ABC 599 73 DE K1ABC",
        "CQ K1ABC 599 73 DE K1ABC",
    );
    let frame = rtty.first_frame();
    // 10 idle bits, five diddles, seven shifts, 24 printable characters.
    assert_eq!(frame.len(), 10 * 264 + (5 + 7 + 24) * 1980);
    for profile in [
        Profile::Olivia8Narrow,
        Profile::Olivia8,
        Profile::Olivia16,
        Profile::Olivia32,
    ] {
        let wave = verify(profile, "CQ Test 73", "CQ Test 73");
        let audio = super::super::resample::for_device(wave.first_frame(), 48000).unwrap();
        assert_eq!(audio.len(), wave.first_frame().len() * 4);
    }
}

#[test]
fn guards_reject_before_controller_or_output() {
    let mut profile = station();
    let cancel = Cancel::new();
    let mut req = request(Profile::Rtty, "CQ TEST");
    let send = |r: &Request, s: &Settings, armed| {
        r.simulate(s, armed, &cancel, |_| panic!("unexpected output"))
    };
    assert!(send(&req, &profile, false).is_err());
    profile.transmit.enabled = false;
    assert!(send(&req, &profile, true).is_err());
    profile.transmit.enabled = true;
    req.max_seconds = 1;
    assert!(send(&req, &profile, true).is_err());
    req.max_seconds = 60;
    req.message = "INVALID _".into();
    assert!(send(&req, &profile, true).is_err());
    req = request(Profile::Olivia32, "CQ");
    req.dial_hz = 14_348_000;
    assert!(send(&req, &profile, true).is_err());
    req.dial_hz = 14_078_000;
    profile.transmit.watchdog_seconds = 15;
    assert!(send(&req, &profile, true).is_err());
    profile.station.call.clear();
    assert!(send(&req, &profile, true).is_err());
    cancel.cancel();
    assert!(send(&req, &station(), true).is_err());
}

#[test]
fn observed_js8_period_overrides_personal_cq_setting() {
    let mut settings = station();
    let mut req = request(Profile::Js8Fast, "K2ABC MSG HELLO");
    req.reply_to_utc = Some("2026-12-04T12:00:00Z".into());
    assert_eq!(req.first_odd(&settings).unwrap(), Some(true));
    settings.transmit.parity = crate::settings::TransmitParity::Odd;
    req.reply_to_utc = Some("2026-12-04T12:00:10Z".into());
    assert_eq!(req.first_odd(&settings).unwrap(), Some(false));
    req.reply_to_utc = Some("2026-12-04T12:00:15Z".into());
    assert!(req.first_odd(&settings).is_err());
    req.reply_to_utc = None;
    assert_eq!(req.first_odd(&settings).unwrap(), None);
    req.message = "CQ DX FN42".into();
    assert_eq!(req.first_odd(&settings).unwrap(), Some(true));
}

#[test]
#[ignore = "requires JS8Call 2.2 receive and encode adapters"]
fn js8_text_and_directed_at_all_speeds() {
    for (profile, nsps, timeout) in [
        (Profile::Js8, 1920, 14),
        (Profile::Js8Fast, 1200, 9),
        (Profile::Js8Turbo, 600, 5),
        (Profile::Js8Slow, 3840, 28),
    ] {
        let wave = verify(profile, "HELLO WORLD", "HELLO WORLD");
        assert_eq!(wave.first_frame().len(), 79 * nsps);
        assert_eq!(wave.watchdog(), Duration::from_secs(timeout));
        let directed = verify(
            profile,
            "K2ABC MSG RECEIVE ONLY TEST",
            "K1ABC: K2ABC MSG RECEIVE ONLY TEST",
        );
        assert!(directed.frames.len() > 1);
        assert_eq!(
            directed.pcm().len(),
            directed.frames.len() * profile.mode().frames_per_slot()
        );
    }
}

#[test]
#[ignore = "requires minimodem"]
fn independent_ita2_reference() {
    let wave = request(Profile::Rtty, "CQ K1ABC 599 73 DE K2ABC")
        .generate(&station(), &Cancel::new())
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("rtty.wav");
    for seed in [0, 43, 156] {
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: 12_000,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut wav = hound::WavWriter::create(&path, spec).unwrap();
        let pcm = wave.pcm();
        let pcm = if seed == 0 { pcm } else { fuzz(&pcm, seed) };
        for sample in pcm {
            wav.write_sample(sample).unwrap();
        }
        wav.finalize().unwrap();
        let output =
            Command::new(std::env::var_os("TDIGI_MINIMODEM").unwrap_or_else(|| "minimodem".into()))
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
                .arg(&path)
                .arg("rtty")
                .output()
                .unwrap();
        assert!(output.status.success());
        assert_eq!(output.stdout, b"CQ K1ABC 599 73 DE K2ABC");
    }
}

#[test]
#[ignore = "requires scripts/olivia-reference.cpp built against upstream fldigi"]
fn upstream_olivia_reference() {
    let helper =
        std::env::var_os("TDIGI_OLIVIA_REFERENCE").expect("set the standalone reference path");
    for (profile, tones, width) in [
        (Profile::Olivia8Narrow, "8", "250"),
        (Profile::Olivia8, "8", "500"),
        (Profile::Olivia16, "16", "500"),
        (Profile::Olivia32, "32", "1000"),
    ] {
        let wave = request(profile, "CQ Test 73")
            .generate(&station(), &Cancel::new())
            .unwrap();
        for seed in [43, 156] {
            let mut pcm = tempfile::tempfile().unwrap();
            for sample in fuzz(&wave.pcm(), seed) {
                pcm.write_all(&sample.to_le_bytes()).unwrap();
            }
            pcm.rewind().unwrap();
            let output = Command::new(&helper)
                .args([tones, width])
                .stdin(pcm)
                .output()
                .unwrap();
            assert!(output.status.success());
            assert_eq!(output.stdout, b"CQ Test 73", "{profile:?} seed {seed}");
        }
    }
}
