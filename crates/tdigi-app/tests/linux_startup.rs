#![cfg(target_os = "linux")]

#[test]
fn missing_display_reports_a_startup_error_before_session_recovery() {
    let home = tempfile::tempdir().unwrap();
    let dir = home.path().join("Downloads/TDIGI Sessions/test");
    std::fs::create_dir_all(&dir).unwrap();
    let marker = dir.join(".recording");
    std::fs::write(&marker, []).unwrap();
    std::fs::write(
        dir.join("session.json"),
        r#"{"application":"TDIGI","start_utc":"2026-01-01T00:00:00Z","last_flush_utc":"2026-01-01T00:00:01Z","end_utc":null,"audio":{}}"#,
    )
    .unwrap();
    let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_tdigi-desktop"));
    command
        .env("HOME", home.path())
        .env("XDG_CONFIG_HOME", home.path())
        .env("GDK_BACKEND", "x11")
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY");
    let output = command.output().unwrap();
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    assert!(String::from_utf8_lossy(&output.stderr).contains("graphical display"));
    assert!(command.arg("--help").output().unwrap().status.success());
    assert!(marker.exists());
}
