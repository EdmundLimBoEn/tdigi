use std::{fs, io, path::Path, process::Command};

// Three dots at 20 WPM, followed by enough silence to release the character.
fn replay(dir: &Path) -> Command {
    let mut iq = Vec::new();
    for n in 0..24_000 {
        let on = (6_000..10_320).contains(&n) && (n - 6_000) % 1_440 < 720;
        let phase = std::f64::consts::TAU * 700.0 * f64::from(n) / 12_000.0;
        let amplitude = if on { 12_000.0 } else { 0.0 };
        for sample in [phase.cos(), phase.sin()] {
            iq.extend_from_slice(&((amplitude * sample) as i16).to_le_bytes());
        }
    }
    fs::write(dir.join("cw.iq"), iq).unwrap();
    fs::write(dir.join("cw.yaml"), r#"
swl: true
source: {type: file, path: cw.iq, format: s16le, rate: 12000, freq_hz: 14074000, start_utc: "2026-12-04T12:00:00Z"}
slices: [{name: cw, mode: CW, decoder: cw, offset_hz: 0}]
"#).unwrap();
    let mut cli = Command::new(env!("CARGO_BIN_EXE_tdigi"));
    cli.args(["m1", "replay", "--config"])
        .arg(dir.join("cw.yaml"));
    cli
}

fn closed_pipe() -> io::PipeWriter {
    let (read, write) = io::pipe().unwrap();
    drop(read);
    write
}

#[test]
fn closing_either_reader_does_not_panic() {
    let dir = tempfile::tempdir().unwrap();
    let output = replay(dir.path()).stderr(closed_pipe()).output().unwrap();
    assert!(output.status.success(), "{:?}", output.status);
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(
        text.contains(" CW ") && text.trim_end().ends_with(" S"),
        "{text:?}"
    );

    let output = replay(dir.path()).stdout(closed_pipe()).output().unwrap();
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(output.status.success(), "{stderr}");
    assert!(!stderr.contains("panicked"), "{stderr}");
}

#[cfg(target_os = "linux")]
#[test]
fn a_full_output_device_still_fails_the_command() {
    let dir = tempfile::tempdir().unwrap();
    let full = fs::OpenOptions::new()
        .write(true)
        .open("/dev/full")
        .unwrap();
    let output = replay(dir.path()).stdout(full).output().unwrap();
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert_eq!(output.status.code(), Some(1), "{stderr}");
    assert!(
        stderr.contains("Could not write decoded output"),
        "{stderr}"
    );
}
