#[test]
fn disable_mode_rejects_empty_replay_before_opening_iq() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.yaml");
    let yaml = r#"version: 1
swl: true
source:
  type: file
  path: missing.cf32
  format: cf32le
  rate: 12000
  freq_hz: 14078000
  start_utc: "2026-12-04T12:00:00Z"
decode: {hidden_modes: [CW]}
receive_plan:
  kind: explicit
  slices:
    - {name: turbo, mode: JS8Turbo, decoder: js8call, offset_hz: 0}
    - {name: sixteen, mode: OLIVIA16, decoder: olivia, offset_hz: 0}
    - {name: cw, mode: CW, decoder: cw, offset_hz: 0}
"#;
    std::fs::write(&path, yaml).unwrap();
    let result = std::process::Command::new(env!("CARGO_BIN_EXE_tdigi"))
        .current_dir(dir.path())
        .args(["m1", "replay", "--config"])
        .arg(&path)
        .args(["--disable-mode=js8turbo", "--disable-mode=olivia16"])
        .output()
        .unwrap();
    assert!(!result.status.success());
    assert!(result.stdout.is_empty());
    let stderr = String::from_utf8(result.stderr).unwrap();
    assert_eq!(stderr.trim(), "tdigi: No enabled decoder slices remain");
    assert_eq!(std::fs::read_to_string(path).unwrap(), yaml);
}
