use std::{f64::consts::TAU, fs, process::Command};

#[test]
fn replay_decodes_rtty_at_the_requested_offset_without_jt9() {
    const SAMPLES_PER_BIT: usize = 528;
    let dir = tempfile::tempdir().unwrap();
    let mut iq = Vec::new();
    let mut phase = 0.0_f64;
    let mut tone = |mark, samples| {
        let hz = -7000.0 + if mark { 1585.0 } else { 1415.0 };
        for _ in 0..samples {
            phase += TAU * hz / 24_000.0;
            iq.extend_from_slice(&((phase.cos() * 16000.0) as i16).to_le_bytes());
            iq.extend_from_slice(&((phase.sin() * 16000.0) as i16).to_le_bytes());
        }
    };
    // Baudot CQ at 45.45 baud, with a start bit and 1.5 stop bits per letter.
    tone(true, SAMPLES_PER_BIT * 14);
    for code in [14, 23] {
        tone(false, SAMPLES_PER_BIT);
        for bit in 0..5 {
            tone(code & (1 << bit) != 0, SAMPLES_PER_BIT);
        }
        tone(true, SAMPLES_PER_BIT * 3 / 2);
    }
    tone(true, SAMPLES_PER_BIT * 14);
    fs::write(dir.path().join("cq.iq"), iq).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_tdigi"))
        .current_dir(dir.path())
        .args(["m1", "replay", "--iq", "cq.iq", "--format", "s16le"])
        .args(["--rate=24000", "--center=14090000", "--offset", "-7000"])
        .args(["--start-utc", "2026-12-04T12:00:00Z", "--jt9", "./missing"])
        .args(["--mode", "rTtY", "--disable-mode", "ft8"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8(output.stdout).unwrap();
    let text: String = stdout
        .lines()
        .map(|line| line.split_once(" RTTY rtty 14083000 1500 Hz ").unwrap().1)
        .collect();
    assert_eq!(text, "CQ");
}

#[test]
fn live_filters_the_default_and_profile_families_before_connecting() {
    for flags in [
        &["--disable-mode", "ft8"][..],
        &["--mode", "ft4", "--disable-mode", "ft4"],
        &["--mode", "JS8Fast", "--disable-mode", "js8call"],
        &["--mode", "Olivia16", "--disable-mode", "olivia"],
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_tdigi"))
            .args(["m1", "live", "--source=rtl_tcp", "--endpoint=127.0.0.1:0"])
            .args(["--profile=tuner", "--rate=240000", "--center=14050000"])
            .arg("--offset=30000")
            .args(flags)
            .output()
            .unwrap();
        assert!(!output.status.success());
        let error = String::from_utf8(output.stderr).unwrap();
        assert!(
            error.contains("No enabled decoder slices remain"),
            "{error}"
        );
    }
}

#[test]
fn both_commands_reject_invalid_or_ambiguous_modes() {
    for command in ["replay", "live"] {
        for (flags, expected) in [
            (&["--mode"][..], "value"),
            (&["--mode", "cw"], "--offset"),
            (&["--mode", "cw", "--config", "missing.yaml"], "--config"),
            (&["--mode", "badmode", "--offset", "0"], "badmode"),
            (&["--mode=ft8", "--mode=cw", "--offset=0"], "multiple"),
        ] {
            let output = Command::new(env!("CARGO_BIN_EXE_tdigi"))
                .args(["m1", command])
                .args(flags)
                .output()
                .unwrap();
            assert_eq!(output.status.code(), Some(2));
            let error = String::from_utf8(output.stderr).unwrap();
            assert!(
                error.contains("--mode") && error.contains(expected),
                "{error}"
            );
        }
    }
}
