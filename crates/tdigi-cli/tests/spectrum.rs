use num_complex::Complex32;
use std::{
    f64::consts::TAU,
    fs,
    path::Path,
    process::{Command, Output},
};

fn spectrum(path: &Path, format: &str, rate: i64, center: i64, view: i64, span: i64) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_tdigi"));
    cmd.args(["m1", "spectrum", "--iq"]).arg(path).args([
        "--format",
        format,
        &format!("--rate={rate}"),
        &format!("--center={center}"),
        &format!("--view-center={view}"),
        &format!("--span={span}"),
    ]);
    cmd
}

fn bins(mut cmd: Command, rows: u64) -> Vec<(f64, u8)> {
    let output = cmd.output().unwrap();
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(output.status.success(), "{stderr}");
    assert_eq!(stderr, format!("spectrum: rows={rows}\n"));
    let csv = String::from_utf8(output.stdout).unwrap();
    let mut lines = csv.lines();
    assert_eq!(lines.next(), Some("frequency_hz,level"));
    lines
        .map(|line| {
            let (hz, level) = line.split_once(',').unwrap();
            (hz.parse().unwrap(), level.parse().unwrap())
        })
        .collect()
}

fn failure(output: &Output, message: &str) {
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "{stderr}");
    assert!(output.stdout.is_empty(), "unexpected CSV on failure");
    assert!(stderr.contains(message), "{stderr}");
    assert!(!stderr.contains("panicked"), "{stderr}");
}

#[test]
fn spectrum_requires_explicit_file_and_view_options_only() {
    let missing = Command::new(env!("CARGO_BIN_EXE_tdigi"))
        .args(["m1", "spectrum"])
        .output()
        .unwrap();
    for flag in [
        "--iq",
        "--format",
        "--rate",
        "--center",
        "--view-center",
        "--span",
    ] {
        failure(&missing, flag);
    }
    for flag in [
        "--config",
        "--jt9",
        "--start-utc",
        "--endpoint",
        "--dx-info",
    ] {
        let output = spectrum(Path::new("unused"), "cf32le", 12_000, 10_000, 10_000, 1000)
            .arg(flag)
            .output()
            .unwrap();
        failure(&output, "unexpected argument");
    }
}

#[test]
fn zoom_resolves_two_tones_in_one_full_band_bin_and_rejects_alias() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tones.cf32");
    let center = 14_050_000;
    for offset in [-25_000, 25_000] {
        let view = center + offset;
        let mut iq = Vec::new();
        for n in 0..70_000 {
            let tone = |amplitude, hz: f64| {
                let phase = TAU * (offset as f64 + hz) * f64::from(n) / 256_000.0;
                Complex32::from_polar(amplitude, phase.rem_euclid(TAU) as f32)
            };
            // At 8 kHz after decimation, the blocker would fold to +125 Hz.
            let z = tone(0.3, 19.53125) + tone(0.25, 50.78125) + tone(0.4, 8125.0);
            iq.extend(z.re.to_le_bytes());
            iq.extend(z.im.to_le_bytes());
        }
        fs::write(&path, iq).unwrap();
        let wide = bins(
            spectrum(&path, "cf32le", 256_000, center, center, 256_000),
            3,
        );
        let coarse = (1024 + offset / 125) as usize;
        assert_eq!(wide[coarse].0, view as f64);
        assert!(wide[coarse].1 > wide[coarse - 1].1);
        assert!(wide[coarse].1 > wide[coarse + 1].1);

        let narrow = bins(spectrum(&path, "cf32le", 256_000, center, view, 4000), 1);
        assert_eq!(narrow.len(), 1024);
        for (i, &(hz, _)) in narrow.iter().enumerate() {
            assert_eq!(hz, view as f64 - 2000.0 + i as f64 * 3.90625);
        }
        for i in [512 + 5, 512 + 13] {
            let (hz, level) = narrow[i];
            assert!((hz - wide[coarse].0).abs() < 125.0 / 2.0);
            assert!(level > 220 && level > narrow[i - 1].1 && level > narrow[i + 1].1);
        }
        assert!(narrow[512 + 9].1 < 100, "unresolved tones");
        assert!(narrow[512 + 32].1 < 100, "aliased blocker");
    }
}

#[test]
fn peak_hold_keeps_earlier_and_later_levels_and_discards_the_tail() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("peaks.s16");
    let mut iq = [0_u8, 128, 0, 0].repeat(2048);
    for n in 0..2048 {
        let (i, q) = [(24576_i16, 0_i16), (0, 24576), (-24576, 0), (0, -24576)][n % 4];
        iq.extend(i.to_le_bytes());
        iq.extend(q.to_le_bytes());
    }
    iq.extend([0, 128, 0, 0, 0, 0, 0, 0].repeat(1023));
    fs::write(&path, iq).unwrap();
    let held = bins(spectrum(&path, "s16le", 12_000, 6001, 6001, 12_000), 2);
    assert_eq!(held.len(), 2048);
    assert_eq!(held[0], (1.0, 0));
    assert_eq!(held[1024], (6001.0, 255));
    // The scope smooths the second tone's power to 0.35 * 0.75^2.
    assert_eq!(held[1536], (9001.0, 239));
    assert_eq!(held[2047].0, 12_001.0 - 12_000.0 / 2048.0);
    let cropped = bins(spectrum(&path, "s16le", 12_000, 6001, 7501, 6000), 2);
    assert_eq!(cropped, held[768..1792]);
}

#[test]
fn silent_zoom_waits_for_a_row_and_trims_edge_bins() {
    let file = tempfile::NamedTempFile::new().unwrap();
    let view = |span| spectrum(file.path(), "s16le", 12_050, 400, 501, span);
    for samples in [0, 2474] {
        file.as_file().set_len(samples * 4).unwrap();
        failure(&view(1000).output().unwrap(), "rows=0");
    }
    // Three half-band filters consume 434 input samples before the first
    // retained sample. The first 256-point FFT ends at input index 2474.
    file.as_file().set_len(2475 * 4).unwrap();
    for (span, last) in [(1000, 84), (1001, 85)] {
        let expected: Vec<_> = (-last..=last)
            .map(|k| (501.0 + f64::from(k) * 12_050.0 / 2048.0, 0))
            .collect();
        assert_eq!(bins(view(span), 1), expected);
    }
}

#[test]
fn rejects_invalid_rates_clamped_views_and_imprecise_rf() {
    let file = tempfile::NamedTempFile::new().unwrap();
    file.as_file().set_len(4096 * 4).unwrap();
    let limit = (1_i64 << 35) - 6000;
    for (rate, center, view, span, error) in [
        (-1, 10_000, 10_000, 1000, "invalid value"),
        (0, 10_000, 10_000, 1000, "unsupported IQ rate"),
        (11_950, 10_000, 10_000, 1000, "unsupported IQ rate"),
        (12_001, 10_000, 10_000, 1000, "unsupported IQ rate"),
        (3_200_050, 10_000, 10_000, 1000, "unsupported IQ rate"),
        (12_000, 0, 10_000, 1000, "RF center must be positive"),
        (12_000, -1, 10_000, 1000, "RF center must be positive"),
        (12_000, 500, 0, 1000, "above 0 Hz"),
        (12_000, 500, -1, 1000, "above 0 Hz"),
        (12_000, 500, 500, 1000, "above 0 Hz"),
        (12_000, 10_000, 10_000, -1, "invalid value"),
        (12_000, 10_000, 10_000, 0, "at least 1000"),
        (12_000, 10_000, 10_000, 999, "at least 1000"),
        (12_000, 10_000, 10_000, 12_001, "fit the recording"),
        (12_000, 10_000, 4500, 1001, "fit the recording"),
        (12_000, 10_000, 15_501, 1000, "fit the recording"),
        (12_000, 10_000, i64::MAX, 1000, "fit the recording"),
        (12_000, limit + 1, limit + 1, 1000, "precision"),
        (12_000, i64::MAX, i64::MAX, 1000, "precision"),
    ] {
        let result = spectrum(file.path(), "s16le", rate, center, view, span)
            .output()
            .unwrap();
        failure(&result, error);
    }
    for (center, view) in [(10_000, 4500), (10_000, 15_500), (limit, limit)] {
        let valid = bins(
            spectrum(file.path(), "s16le", 12_000, center, view, 1000),
            1,
        );
        assert!(valid.contains(&(view as f64, 0)));
    }
}

#[test]
fn malformed_input_after_complete_rows_never_publishes_csv() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("bad.cf32");
    for (tail, error) in [
        (vec![0], "trailing partial IQ sample"),
        (f32::NAN.to_le_bytes().repeat(2), "nonfinite IQ sample"),
        (
            f32::MAX.to_le_bytes().repeat(2),
            "IQ sample is out of range",
        ),
    ] {
        let mut iq = vec![0; 16_384 * 8];
        iq.extend(tail);
        fs::write(&path, iq).unwrap();
        let output = spectrum(&path, "cf32le", 12_000, 10_000, 10_000, 12_000)
            .output()
            .unwrap();
        failure(&output, error);
    }
}

#[test]
fn closed_output_pipes_fail_without_panicking() {
    let file = tempfile::NamedTempFile::new().unwrap();
    file.as_file().set_len(2048 * 4).unwrap();
    for stdout in [true, false] {
        let mut cmd = spectrum(file.path(), "s16le", 12_000, 10_000, 10_000, 12_000);
        let (reader, writer) = std::io::pipe().unwrap();
        drop(reader);
        if stdout {
            cmd.stdout(writer);
        } else {
            cmd.stderr(writer);
        }
        let output = cmd.output().unwrap();
        assert_eq!(output.status.code(), Some(1));
        failure(&output, if stdout { "tdigi:" } else { "" });
    }
}

#[cfg(target_os = "linux")]
#[test]
fn interruption_and_whole_sample_truncation_discard_observed_rows() {
    use std::{
        path::PathBuf,
        process::Stdio,
        thread,
        time::{Duration, Instant},
    };

    let file = tempfile::NamedTempFile::new().unwrap();
    let path = file.path().canonicalize().unwrap();
    for interrupt in [true, false] {
        file.as_file().set_len(64 * 1024 * 1024).unwrap();
        let mut child = spectrum(&path, "s16le", 12_000, 10_000, 10_000, 1000)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        // Wait for a second block read so CSV would already have data to lose.
        let proc = PathBuf::from(format!("/proc/{}", child.id()));
        let position = || {
            let fd = fs::read_dir(proc.join("fd"))
                .ok()?
                .flatten()
                .find(|fd| fs::read_link(fd.path()).is_ok_and(|p| p == path))?;
            let info = fs::read_to_string(proc.join("fdinfo").join(fd.file_name())).ok()?;
            info.lines()
                .find_map(|s| s.strip_prefix("pos:"))?
                .trim()
                .parse::<u64>()
                .ok()
        };
        let deadline = Instant::now() + Duration::from_secs(10);
        while position().is_none_or(|pos| pos <= 16_384 * 4) {
            if child.try_wait().unwrap().is_some() || Instant::now() >= deadline {
                let _ = child.kill();
                panic!(
                    "IQ read did not start: {:?}",
                    child.wait_with_output().unwrap()
                );
            }
            thread::sleep(Duration::from_millis(2));
        }
        if interrupt {
            assert!(
                Command::new("kill")
                    .arg("-INT")
                    .arg(child.id().to_string())
                    .status()
                    .unwrap()
                    .success()
            );
            use std::os::unix::process::ExitStatusExt;
            let output = child.wait_with_output().unwrap();
            assert_eq!(output.status.signal(), Some(2), "{output:?}");
            assert!(output.stdout.is_empty());
        } else {
            file.as_file().set_len(0).unwrap();
            let output = child.wait_with_output().unwrap();
            assert_eq!(output.status.code(), Some(1));
            failure(&output, "IQ file ended earlier than expected");
        }
    }
}
