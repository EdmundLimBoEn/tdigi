use std::process::Command;

#[test]
fn invalid_depth_is_rejected_before_opening_a_source() {
    for command in ["replay", "live"] {
        let output = Command::new(env!("CARGO_BIN_EXE_tdigi"))
            .args(["m1", command, "--depth", "intense"])
            .output()
            .unwrap();
        let error = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(2), "{error}");
        for word in ["--depth", "intense", "fast", "normal", "deep"] {
            assert!(error.contains(word), "{error}");
        }
    }
}

#[cfg(unix)]
#[test]
fn replay_depth_reaches_jt9_without_changing_the_profile() {
    use std::{fs, os::unix::fs::PermissionsExt};

    let dir = tempfile::tempdir().unwrap();
    let decoder = dir.path().join("jt9");
    let script = r#"#!/bin/sh
printf '%s\n' "$@" > "$JT9_ARGS"
echo '<DecodeFinished> 0 0 0'
"#;
    // The writer must not be inherited by another test's concurrent fork.
    let status = Command::new("/bin/sh")
        .args(["-c", r#"printf '%s' "$2" > "$1""#, "write-fixture"])
        .arg(&decoder)
        .arg(script)
        .status()
        .unwrap();
    assert!(status.success());
    fs::set_permissions(&decoder, fs::Permissions::from_mode(0o700)).unwrap();
    fs::File::create(dir.path().join("slot.iq"))
        .unwrap()
        .set_len(15 * 12_000 * 4)
        .unwrap();
    let profile = dir.path().join("config.yaml");
    let yaml = r#"version: 1
swl: true
source: {type: file, path: slot.iq, format: s16le, rate: 12000, freq_hz: 14074000, start_utc: "2026-12-04T12:00:00Z"}
receive_plan:
  kind: explicit
  slices: [{name: ft8, mode: FT8, offset_hz: 0, decoder: jt9}]
decode: {depth: deep}
"#;
    fs::write(&profile, yaml).unwrap();

    let check = |flags: &str, expected: &str| {
        let log = tempfile::NamedTempFile::new_in(dir.path()).unwrap();
        let output = Command::new(env!("CARGO_BIN_EXE_tdigi"))
            .current_dir(dir.path())
            .args(["m1", "replay", "--jt9"])
            .arg(&decoder)
            .args(flags.split_ascii_whitespace())
            .env("JT9_ARGS", log.path())
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{stderr}");
        let args = fs::read_to_string(log.path()).unwrap();
        assert!(args.contains(&format!("\n-d\n{expected}\n")), "{args}");
        assert_eq!(fs::read_to_string(&profile).unwrap(), yaml);
    };
    let native = "--iq slot.iq --format s16le --rate 12000 --center 14074000 \
                  --offset 0 --start-utc 2026-12-04T12:00:00Z";
    check(native, "2");
    check(&format!("{native} --depth fast"), "1");
    check(&format!("{native} --depth deep"), "3");
    check("--config config.yaml", "3");
    check("--config config.yaml --depth normal", "2");
}
