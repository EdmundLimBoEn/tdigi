use std::{fs, path::Path, process::Command};
use tempfile::tempdir;

fn waterfall(dir: &Path, format: &str, rate: &str, center: &str) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_tdigi"));
    cmd.current_dir(dir)
        .args(["m1", "waterfall", "--iq", "samples", "--format", format])
        .args(["--rate", rate, "--center", center, "--output", "image.pgm"]);
    cmd
}

fn render(iq: &[u8], format: &str, rate: &str, rows: usize, stride: usize) -> Vec<u8> {
    let dir = tempdir().unwrap();
    fs::write(dir.path().join("samples"), iq).unwrap();
    let output = waterfall(dir.path(), format, rate, "14050000")
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    assert!(output.stdout.is_empty());
    let summary = format!(
        "waterfall: 2048x{rows} center_hz=14050000 rate_hz={rate} stride_samples={stride}\n"
    );
    assert_eq!(String::from_utf8(output.stderr).unwrap(), summary);
    let image = fs::read(dir.path().join("image.pgm")).unwrap();
    let header = format!("P5\n2048 {rows}\n255\n");
    assert!(image.starts_with(header.as_bytes()));
    assert_eq!(image.len(), header.len() + rows * 2048);
    image[header.len()..].to_vec()
}

#[test]
fn successive_tones_keep_time_order_and_smoothed_power_without_padding() {
    let mut iq = Vec::new();
    // A quarter turn per IQ pair puts the tones exactly 512 bins either side of center.
    for (mut i, sign, count) in [(0.25_f32, -1., 2048), (1., 1., 2048), (1., -1., 2047)] {
        let mut q = 0.0_f32;
        for _ in 0..count {
            iq.extend(i.to_le_bytes());
            iq.extend(q.to_le_bytes());
            (i, q) = (-sign * q, sign * i);
        }
    }
    let pixels = render(&iq, "cf32le", "12000", 2, 2048);
    let (first, second) = pixels.split_at(2048);
    assert_eq!((first[512], first[1536]), (227, 0));
    assert_eq!((second[512], second[1536]), (223, 244));
}

#[test]
fn signed_iq_skips_the_gap_and_finishes_a_window_across_file_blocks() {
    // floor(128050 / 8) = 16006. DC in the gap must never reach the image.
    let mut iq = vec![0; 2048 * 4];
    iq.extend([0, 128, 0, 0].repeat(16006 - 2048));
    iq.extend([0, 64, 0, 0, 0, 192, 0, 0].repeat(1024));
    let short = render(&iq[..iq.len() - 4], "s16le", "128050", 1, 16006);
    assert_eq!(short, vec![0; 2048]);
    let pixels = render(&iq, "s16le", "128050", 2, 16006);
    assert_eq!(&pixels[..2048], short);
    assert_eq!((pixels[2048], pixels[2048 + 1024]), (230, 0));
}

fn fails(mut cmd: Command, message: &str) {
    let output = cmd.output().unwrap();
    assert!(!output.status.success() && output.stdout.is_empty());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains(message),
        "{output:?}"
    );
}

#[test]
fn short_partial_and_invalid_tail_leave_no_files_behind() {
    let dir = tempdir().unwrap();
    let path = dir.path();
    let reject = |bytes: &[u8], message| {
        fs::write(path.join("samples"), bytes).unwrap();
        fails(waterfall(path, "cf32le", "12000", "14050000"), message);
        assert_eq!(fs::read_dir(path).unwrap().count(), 1);
    };
    reject(&[], "at least 2048");
    reject(&vec![0; 2047 * 8], "at least 2048");
    reject(&vec![0; 2048 * 8 + 1], "partial IQ sample");
    for (bad, message) in [
        (f32::NAN, "nonfinite"),
        (f32::MAX, "IQ sample is out of range"),
    ] {
        let mut iq = vec![0; 16384 * 8 + 4];
        iq.extend(bad.to_le_bytes());
        reject(&iq, message);
    }
}

#[test]
fn requires_valid_geometry_and_a_new_destination() {
    let dir = tempdir().unwrap();
    let path = dir.path();
    fs::write(path.join("samples"), [0; 2048 * 4]).unwrap();
    let cmd = |rate, center| waterfall(path, "s16le", rate, center);
    fails(waterfall(path, "raw", "12000", "14050000"), "cf32le");
    fails(cmd("12001", "14050000"), "unsupported IQ rate");
    fails(cmd("12000", "6000"), "RF span");
    fails(cmd("12000", "9223372036854775807"), "RF span");
    let mut replay_flag = cmd("12000", "14050000");
    replay_flag.args(["--offset", "0"]);
    fails(replay_flag, "--offset");
    let out = path.join("image.pgm");
    fs::write(&out, b"keep").unwrap();
    fails(cmd("12000", "14050000"), "already exists");
    assert_eq!(fs::read(&out).unwrap(), b"keep");
    assert_eq!(fs::read_dir(path).unwrap().count(), 2);
}

#[cfg(unix)]
#[test]
fn interrupt_during_export_fails_and_leaves_only_the_recording() {
    use std::{
        process::Stdio,
        thread,
        time::{Duration, Instant},
    };

    let dir = tempdir().unwrap();
    fs::File::create(dir.path().join("samples"))
        .unwrap()
        .set_len(64 * 1024 * 1024)
        .unwrap();
    let mut child = waterfall(dir.path(), "s16le", "12000", "14050000")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(15);
    while fs::read_dir(dir.path()).unwrap().count() == 1 {
        if child.try_wait().unwrap().is_some() || Instant::now() >= deadline {
            let _ = child.kill();
            panic!(
                "Waterfall export did not start: {:?}",
                child.wait_with_output().unwrap()
            );
        }
        thread::sleep(Duration::from_millis(2));
    }
    assert!(
        Command::new("kill")
            .arg("-INT")
            .arg(child.id().to_string())
            .status()
            .unwrap()
            .success()
    );
    let output = child.wait_with_output().unwrap();
    assert_eq!(output.status.code(), Some(130), "{output:?}");
    assert!(output.stdout.is_empty() && output.stderr.is_empty());
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
}
