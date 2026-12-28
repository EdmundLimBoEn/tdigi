use std::{f32::consts::TAU, fs, process::Command};

const TDIGI: &str = env!("CARGO_BIN_EXE_tdigi");

fn check_replay(format: &str, iq: &[u8], expected: &str) {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("samples.iq"), iq).unwrap();
    let mut command = Command::new(TDIGI);
    command.current_dir(dir.path()).args([
        "m1",
        "replay",
        "--iq",
        "samples.iq",
        "--format",
        format,
        "--rate",
        "24000",
        "--center",
        "14074000",
        "--offset",
        "0",
        "--start-utc",
        "2026-12-04T12:00:00Z",
        // These recordings never complete an FT8 slot. Only executable resolution runs.
        "--jt9",
        TDIGI,
    ]);
    let run = |command: &mut Command| {
        let output = command.output().unwrap();
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert!(output.status.success(), "{stderr}");
        assert!(output.stdout.is_empty());
        stderr
    };
    let default = run(&mut command);
    assert!(!default.contains("spectrum:"));
    let enabled = run(command.arg("--spectrum-summary"));
    let line = format!("spectrum: receiver=1 {expected}\n");
    assert!(enabled.contains(&line), "{enabled}");
    assert_eq!(enabled.replacen(&line, "", 1), default);
}

#[test]
fn reports_both_sides_of_the_iq_center() {
    for (hz, bin, rf) in [(1500, 1152, 14_075_500), (-1500, 896, 14_072_500)] {
        let mut iq = Vec::new();
        for n in 0..2048 {
            let phase = TAU * (hz * n) as f32 / 24_000.0;
            let (q, i) = phase.sin_cos();
            iq.extend(i.to_le_bytes());
            iq.extend(q.to_le_bytes());
        }
        check_replay(
            "cf32le",
            &iq,
            &format!("rows=1 bin={bin} level=255 rf_hz={rf} center_hz=14074000 rate_hz=24000"),
        );
    }
}

#[test]
fn distinguishes_the_display_floor_from_an_incomplete_row() {
    check_replay(
        "s16le",
        &[0; 2048 * 4],
        "rows=1 level=0 (all bins at the display floor) center_hz=14074000 rate_hz=24000",
    );
    check_replay("s16le", &[0; 2047 * 4], "rows=0 (no complete IQ rows)");
}
