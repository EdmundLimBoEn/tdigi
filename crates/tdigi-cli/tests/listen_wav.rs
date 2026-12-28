use num_complex::Complex64;
use std::{
    f64::consts::TAU,
    fs,
    path::Path,
    process::{Command, Output, Stdio},
};

fn listen(dir: &Path, format: &str, rate: u32, offset: i64, mode: &str) -> Command {
    listen_at(dir, format, rate, 14_050_000, offset, mode)
}

fn listen_at(dir: &Path, format: &str, rate: u32, center: i64, offset: i64, mode: &str) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_tdigi"));
    cmd.current_dir(dir)
        .env("PATH", dir)
        .args(["m1", "listen-wav", "--iq", "input.iq", "--format", format])
        .arg("--rate")
        .arg(rate.to_string())
        .arg("--center")
        .arg(center.to_string())
        .arg("--offset")
        .arg(offset.to_string())
        .args(["--mode", mode]);
    cmd
}

fn export(dir: &Path, output: &str) -> Command {
    let mut cmd = listen(dir, "cf32le", 96_000, 0, "am");
    cmd.args(["--output", output]);
    cmd
}

fn failure(result: &Output, message: &str) {
    let error = String::from_utf8_lossy(&result.stderr);
    assert!(!result.status.success(), "{result:?}");
    assert!(result.stdout.is_empty());
    assert!(error.contains(message), "{error}");
}

fn tone_level(audio: &[f32], hz: f64) -> f64 {
    audio[2_400..12_000]
        .iter()
        .enumerate()
        .map(|(n, &x)| Complex64::from_polar(f64::from(x), TAU * hz * n as f64 / 48_000.))
        .sum::<Complex64>()
        .norm()
        / 9_600.
}

#[test]
fn signed_offsets_select_the_right_sideband_and_drain_the_last_block() {
    for (format, mode, offset, wanted, rejected) in [
        ("cf32le", "usb", -8_000, 1_200., 2_000.),
        ("s16le", "lsb", 8_000, 2_000., 1_200.),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let mut iq = Vec::new();
        for n in 0..24_003 {
            let tone = |hz| Complex64::from_polar(0.3, TAU * hz * n as f64 / 96_000.);
            let sample = tone(offset as f64 + 1_200.) + tone(offset as f64 - 2_000.);
            for component in [sample.re, sample.im] {
                if format == "cf32le" {
                    iq.extend((component as f32).to_le_bytes());
                } else {
                    iq.extend(((component * 32768.) as i16).to_le_bytes());
                }
            }
        }
        fs::write(dir.path().join("input.iq"), iq).unwrap();
        let result = listen(dir.path(), format, 96_000, offset, mode)
            .args(["--output", "audio.wav"])
            .output()
            .unwrap();
        assert!(result.status.success(), "{result:?}");
        assert!(result.stdout.is_empty());
        let path = dir.path().join("audio.wav");
        assert_eq!(path.metadata().unwrap().len(), 68 + 4 * 12_001);
        let mut wav = hound::WavReader::open(path).unwrap();
        let spec = wav.spec();
        assert_eq!(spec.channels, 1);
        assert_eq!(spec.sample_rate, 48_000);
        assert_eq!(spec.bits_per_sample, 32);
        assert_eq!(spec.sample_format, hound::SampleFormat::Float);
        assert_eq!(wav.duration(), 12_001);
        let audio: Vec<_> = wav.samples::<f32>().map(Result::unwrap).collect();
        assert_eq!(audio.len(), 12_001);
        assert!(audio.iter().all(|x| x.is_finite() && x.abs() <= 1.0));
        assert!(tone_level(&audio, wanted) > 0.02, "{mode}");
        assert!(
            tone_level(&audio, rejected) < tone_level(&audio, wanted) * 0.01,
            "{mode}"
        );
    }
}

#[test]
fn explicit_edges_change_the_audio_on_both_sidebands() {
    let dir = tempfile::tempdir().unwrap();
    for (mode, sign, low, high) in [("usb", 1., "300", "3300"), ("lsb", -1., "-3300", "-300")] {
        let mut iq = Vec::new();
        for n in 0..24_000 {
            let tone = |hz| Complex64::from_polar(0.2, TAU * sign * hz * f64::from(n) / 96_000.);
            let sample = tone(1_000.) + tone(3_100.);
            iq.extend((sample.re as f32).to_le_bytes());
            iq.extend((sample.im as f32).to_le_bytes());
        }
        fs::write(dir.path().join("input.iq"), iq).unwrap();
        let export = |name: &str, args: &[&str]| {
            let result = listen(dir.path(), "cf32le", 96_000, 0, mode)
                .args(["--output", name])
                .args(args)
                .output()
                .unwrap();
            assert!(result.status.success(), "{result:?}");
            let mut wav = hound::WavReader::open(dir.path().join(name)).unwrap();
            assert_eq!(wav.duration(), 12_000);
            wav.samples::<f32>().map(Result::unwrap).collect::<Vec<_>>()
        };
        let normal = export(&format!("{mode}.wav"), &[]);
        let wide = export(
            &format!("{mode}-wide.wav"),
            &["--low-hz", low, "--high-hz", high],
        );
        assert!(tone_level(&normal, 1_000.) > 0.02);
        assert!(tone_level(&normal, 3_100.) < tone_level(&normal, 1_000.) * 0.01);
        assert!(tone_level(&wide, 1_000.) > 0.02);
        assert!(tone_level(&wide, 3_100.) > tone_level(&wide, 1_000.) * 0.8);
    }
}

#[test]
fn explicit_edges_are_paired_and_never_shift_or_narrow_the_request() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("input.iq"), [0; 800]).unwrap();
    for (mode, rate, offset, edges, message) in [
        ("usb", 96_000, 0, &["--low-hz", "300"][..], "--high-hz"),
        ("lsb", 96_000, 0, &["--high-hz", "-300"], "--low-hz"),
        (
            "am",
            12_000,
            0,
            &["--low-hz", "-2000", "--high-hz", "2001"],
            "invalid listening passband",
        ),
        (
            "am",
            12_000,
            1,
            &["--low-hz", "-4600", "--high-hz", "4600"],
            "outside usable IQ span",
        ),
        (
            "am",
            12_000,
            0,
            &["--low-hz", "-5201", "--high-hz", "5201"],
            "listening passband exceeds available IQ bandwidth",
        ),
        (
            "nfm",
            14_950,
            0,
            &["--low-hz", "-4000", "--high-hz", "4000"],
            "NFM requires",
        ),
        (
            "usb",
            96_000,
            0,
            &["--low-hz", "300", "--high-hz", "599"],
            "invalid listening passband",
        ),
        (
            "usb",
            96_000,
            0,
            &["--low-hz", "-2147483648", "--high-hz", "2147483647"],
            "invalid listening passband",
        ),
    ] {
        let output = listen(dir.path(), "cf32le", rate, offset, mode)
            .args(["--output", "audio.wav"])
            .args(edges)
            .output()
            .unwrap();
        failure(&output, message);
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }
}

#[test]
fn wide_recordings_keep_both_sidebands_inside_the_usable_span() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("input.iq"), [0; 800]).unwrap();
    // The usable half-width is capped at 900 kHz. The outer filter
    // edge is 2,700 Hz from the dial, followed by a 100 Hz transition.
    for (mode, sign) in [("usb", 1_i64), ("lsb", -1)] {
        let run = |offset: i64| {
            listen(dir.path(), "cf32le", 3_200_000, sign * offset, mode)
                .args(["--output", &format!("{mode}.wav")])
                .output()
                .unwrap()
        };
        failure(&run(897_201), "outside usable IQ span");
        let result = run(897_200);
        assert!(result.status.success(), "{result:?}");
    }
}

#[test]
fn lsb_transition_must_stay_above_zero_rf() {
    let dir = tempfile::tempdir().unwrap();
    let mut iq = Vec::new();
    // An 801 Hz station at a 2,801 Hz dial produces a 2 kHz LSB tone.
    for n in 0..24_000 {
        let sample = Complex64::from_polar(0.3, TAU * (801. - 10_000.) * f64::from(n) / 96_000.);
        iq.extend((sample.re as f32).to_le_bytes());
        iq.extend((sample.im as f32).to_le_bytes());
    }
    fs::write(dir.path().join("input.iq"), iq).unwrap();
    let run = |offset| {
        listen_at(dir.path(), "cf32le", 96_000, 10_000, offset, "lsb")
            .args(["--output", "audio.wav"])
            .output()
            .unwrap()
    };
    let wav = dir.path().join("audio.wav");
    for offset in [-7_201, -7_200] {
        failure(&run(offset), "outside usable RF span");
        assert!(!wav.exists());
    }
    let result = run(-7_199);
    assert!(result.status.success(), "{result:?}");
    let audio: Vec<_> = hound::WavReader::open(wav)
        .unwrap()
        .samples::<f32>()
        .map(Result::unwrap)
        .collect();
    assert_eq!(audio.len(), 12_000);
    assert!(tone_level(&audio, 2_000.) > 0.02);
}

fn low_rate_export(rate: u32, mode: &str, modulate: impl Fn(f64) -> Complex64) {
    let dir = tempfile::tempdir().unwrap();
    let mut iq = Vec::new();
    for n in 0..rate / 4 {
        let sample = modulate(TAU * 1_000. * f64::from(n) / f64::from(rate));
        for x in [sample.re, sample.im] {
            iq.extend((x as f32).to_le_bytes());
        }
    }
    fs::write(dir.path().join("input.iq"), iq).unwrap();
    let run = |offset| {
        listen(dir.path(), "cf32le", rate, offset, mode)
            .args(["--output", "audio.wav"])
            .output()
            .unwrap()
    };
    // At the minimum rate, even 1 Hz off center puts one transition outside the capture.
    for offset in [-1, 1] {
        failure(&run(offset), "outside usable IQ span");
    }
    let result = run(0);
    assert!(result.status.success(), "{result:?}");
    let mut wav = hound::WavReader::open(dir.path().join("audio.wav")).unwrap();
    assert_eq!(wav.duration(), 12_000);
    let audio: Vec<_> = wav.samples::<f32>().map(Result::unwrap).collect();
    let wanted = tone_level(&audio, 1_000.);
    assert!(wanted > 0.02, "{mode} tone level {wanted}");
    assert!(tone_level(&audio, 1_700.) < wanted * 0.01);
}

#[test]
fn low_rate_am_recovers_the_envelope() {
    low_rate_export(12_000, "am", |phase| {
        Complex64::new(0.5 + 0.2 * phase.sin(), 0.)
    });
}

#[test]
fn low_rate_nfm_recovers_the_modulation() {
    low_rate_export(15_000, "nfm", |phase| {
        Complex64::from_polar(0.5, -2. * phase.cos())
    });
}

#[test]
fn a_short_recording_can_be_entirely_in_the_filter_tail() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("input.iq"), [0; 5 * 4]).unwrap();
    for mode in ["am", "nfm", "wfm", "cw"] {
        let file = format!("{mode}.wav");
        let result = listen(dir.path(), "s16le", 240_000, 0, mode)
            .args(["--output", &file])
            .output()
            .unwrap();
        assert!(result.status.success(), "{result:?}");
        let wav = hound::WavReader::open(dir.path().join(file)).unwrap();
        assert_eq!(wav.duration(), 1);
    }
}

#[test]
fn no_existing_file_or_alias_is_replaced() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("input.iq");
    fs::write(&input, [0; 80]).unwrap();
    fs::write(dir.path().join("audio.wav"), b"keep").unwrap();
    fs::hard_link(&input, dir.path().join("alias")).unwrap();
    for target in ["input.iq", "audio.wav", "alias"] {
        failure(
            &export(dir.path(), target).output().unwrap(),
            "already exists",
        );
    }
    assert_eq!(fs::read(&input).unwrap(), [0; 80]);
    assert_eq!(fs::read(dir.path().join("audio.wav")).unwrap(), b"keep");
    assert_eq!(fs::read(dir.path().join("alias")).unwrap(), [0; 80]);
}

#[test]
fn only_one_of_two_exports_can_publish_the_same_path() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("input.iq"), vec![0; 24_000 * 8]).unwrap();
    let start = || {
        export(dir.path(), "audio.wav")
            .stderr(Stdio::piped())
            .spawn()
            .unwrap()
    };
    let first = start();
    let second = start();
    let a = first.wait_with_output().unwrap();
    let b = second.wait_with_output().unwrap();
    assert_ne!(a.status.success(), b.status.success(), "{a:?} {b:?}");
    let wav = hound::WavReader::open(dir.path().join("audio.wav")).unwrap();
    assert_eq!(wav.duration(), 12_000);
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
}

#[cfg(target_os = "linux")]
#[test]
fn buffered_write_and_finalize_failures_leave_no_file() {
    let dir = tempfile::tempdir().unwrap();
    // The small WAV stays buffered until finalize. The larger one flushes
    // during write_mono. Limit only the child and let write return EFBIG.
    for samples in [8, 32_768] {
        fs::write(dir.path().join("input.iq"), vec![0; samples * 8]).unwrap();
        let cmd = export(dir.path(), "audio.wav");
        let result = Command::new("sh")
            .current_dir(dir.path())
            .args(["-c", r#"trap '' XFSZ && ulimit -f 0 && exec "$@""#, "sh"])
            .arg(cmd.get_program())
            .args(cmd.get_args())
            .output()
            .unwrap();
        failure(&result, "File too large");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }
}

#[cfg(unix)]
#[test]
fn refuses_output_symlinks_even_when_dangling() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("input.iq"), [0; 80]).unwrap();
    for target in ["input.iq", "missing"] {
        let link = format!("{target}.wav");
        let path = dir.path().join(&link);
        std::os::unix::fs::symlink(target, &path).unwrap();
        failure(
            &export(dir.path(), &link).output().unwrap(),
            "already exists",
        );
        assert_eq!(fs::read_link(path).unwrap(), Path::new(target));
    }
    assert!(!dir.path().join("missing").exists());
    assert_eq!(fs::read(dir.path().join("input.iq")).unwrap(), [0; 80]);
}

#[test]
fn rejects_non_regular_input_before_creating_output() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir(dir.path().join("input.iq")).unwrap();
    let result = export(dir.path(), "audio.wav").output().unwrap();
    failure(&result, "not a regular IQ file");
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[test]
fn invalid_or_incomplete_input_leaves_no_output_or_temporary_file() {
    let dir = tempfile::tempdir().unwrap();
    let mut late_nan = vec![0; 16_384 * 8 + 4];
    late_nan.extend(f32::NAN.to_le_bytes());
    for (bytes, message) in [
        (vec![], "empty"),
        (vec![0; 8], "too short"),
        (vec![0; 17], "partial IQ sample"),
        (late_nan, "nonfinite IQ sample"),
        (f32::MAX.to_le_bytes().repeat(4), "out of range"),
    ] {
        fs::write(dir.path().join("input.iq"), bytes).unwrap();
        failure(&export(dir.path(), "audio.wav").output().unwrap(), message);
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }
}

#[cfg(unix)]
#[test]
fn rejects_riff_overflow_before_reading_the_first_sample() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("input.iq");
    fs::write(&path, f32::NAN.to_le_bytes()).unwrap();
    // At 12 kHz each IQ sample yields 16 audio bytes. Only the last file
    // that fits should reach the NaN at the start of this sparse recording.
    let file = fs::File::options().write(true).open(path).unwrap();
    for (samples, error) in [(268_435_452, "nonfinite IQ sample"), (268_435_453, "RIFF")] {
        file.set_len(samples * 8).unwrap();
        let result = listen(dir.path(), "cf32le", 12_000, 0, "usb")
            .args(["--output", "audio.wav"])
            .output()
            .unwrap();
        failure(&result, error);
    }
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[test]
fn rejects_invalid_tuning() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("input.iq"), [0; 80]).unwrap();
    for (rate, offset, mode, message) in [
        (0, 0, "am", "unsupported IQ rate"),
        (96_000, 0, "wfm", "WFM requires"),
        (14_950, 0, "nfm", "outside usable IQ span"),
        (96_000, i64::MAX, "am", "frequency overflow"),
        (96_000, 42_000, "usb", "outside usable IQ span"),
        (96_000, 0, "ft8", "invalid value"),
    ] {
        let result = listen(dir.path(), "cf32le", rate, offset, mode)
            .args(["--output", "audio.wav"])
            .output()
            .unwrap();
        failure(&result, message);
    }
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[test]
fn listening_requires_explicit_options_and_leaves_replay_on_ft8() {
    let dir = tempfile::tempdir().unwrap();
    let missing = Command::new(env!("CARGO_BIN_EXE_tdigi"))
        .args(["m1", "listen-wav"])
        .output()
        .unwrap();
    for flag in [
        "--iq", "--format", "--rate", "--center", "--offset", "--mode", "--output",
    ] {
        failure(&missing, flag);
    }
    for flag in ["--config", "--jt9", "--start-utc", "--endpoint"] {
        let result = export(dir.path(), "audio.wav")
            .args([flag, "unused"])
            .output()
            .unwrap();
        failure(&result, "unexpected argument");
    }
    for cmd in ["replay", "live"] {
        let help = Command::new(env!("CARGO_BIN_EXE_tdigi"))
            .args(["m1", cmd, "--help"])
            .output()
            .unwrap();
        assert!(help.status.success());
        let help = String::from_utf8_lossy(&help.stdout);
        assert!(help.contains("--jt9"));
        assert!(!help.contains("--output"));
    }
    let replay = Command::new(env!("CARGO_BIN_EXE_tdigi"))
        .current_dir(dir.path())
        .env("PATH", dir.path())
        .args(["m1", "replay", "--iq", "input.iq", "--format", "cf32le"])
        .args(["--rate", "96000", "--center", "14050000", "--offset", "0"])
        .args([
            "--start-utc",
            "2026-12-04T12:00:00Z",
            "--disable-mode",
            "ft8",
        ])
        .output()
        .unwrap();
    failure(&replay, "No enabled decoder slices remain");
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
}

#[cfg(unix)]
#[test]
fn interruption_and_whole_sample_truncation_discard_in_progress_audio() {
    use std::{
        thread,
        time::{Duration, Instant},
    };

    for interrupt in [true, false] {
        let dir = tempfile::tempdir().unwrap();
        let input = fs::File::create(dir.path().join("input.iq")).unwrap();
        input.set_len(32 * 1024 * 1024).unwrap();
        let mut child = export(dir.path(), "audio.wav")
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        // Wait for the actual export to start before injecting the failure.
        let deadline = Instant::now() + Duration::from_secs(15);
        while fs::read_dir(dir.path()).unwrap().count() == 1 {
            if child.try_wait().unwrap().is_some() || Instant::now() >= deadline {
                let _ = child.kill();
                panic!(
                    "WAV export did not start: {:?}",
                    child.wait_with_output().unwrap()
                );
            }
            thread::sleep(Duration::from_millis(2));
        }
        let message = if interrupt {
            assert!(
                Command::new("kill")
                    .arg("-INT")
                    .arg(child.id().to_string())
                    .status()
                    .unwrap()
                    .success()
            );
            "cancelled by operator"
        } else {
            input.set_len(0).unwrap();
            "IQ file ended earlier than expected"
        };
        let output = child.wait_with_output().unwrap();
        failure(&output, message);
        assert_eq!(output.status.code(), Some(1));
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }
}
