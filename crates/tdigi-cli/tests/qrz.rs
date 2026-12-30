#![cfg(target_os = "linux")]
use std::{fs, process::Command};

#[test]
fn only_opted_in_logs_enter_the_outbox_and_failed_uploads_survive() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_tdigi"))
            .args(args)
            .current_dir(dir)
            .env("XDG_DATA_HOME", dir)
            .env("XDG_CONFIG_HOME", dir)
            .env(
                "DBUS_SESSION_BUS_ADDRESS",
                format!("unix:path={}/no-bus", dir.display()),
            )
            .output()
            .unwrap()
    };
    let profile = "version: 1\nswl: true\nstation: {call: K1XYZ, grid: FN42}\n";
    fs::write(dir.join("settings.yaml"), profile).unwrap();
    fs::write(dir.join("contact.json"),r#"{"dxCall":"K1ABC","mode":"FT4","txFrequencyHz":14081000,"timeOn":"2026-12-09T12:34:00Z","timeOff":"2026-12-09T12:34:30Z"}"#).unwrap();
    let log = [
        "log-qso",
        "--settings",
        "settings.yaml",
        "contact.json",
        "log.adi",
    ];
    assert!(run(&log).status.success());
    assert!(!dir.join("org.tdigi.desktop").exists());
    fs::write(
        dir.join("settings.yaml"),
        format!("{profile}reporting: {{qrz_upload: true}}\n"),
    )
    .unwrap();
    assert!(!run(&log).status.success());
    assert!(!run(&["qrz", "upload", "log.adi"]).status.success());
    for args in [&["qrz", "outbox"][..], &["qrz", "outbox", "--retry"]] {
        let output = run(args);
        let text = String::from_utf8(output.stdout).unwrap();
        assert_eq!(text.lines().count(), 1);
        assert!(text.contains("K1ABC 20261209 123400 20M failed"), "{text}");
    }
    assert!(!run(&["qrz", "status"]).status.success());
}
