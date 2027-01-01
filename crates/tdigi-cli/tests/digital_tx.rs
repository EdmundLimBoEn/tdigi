use std::{fs, process::Command};

const SETTINGS: &str = "version: 1\nswl: true\nstation: {call: K1ABC, iaru_region: 2}\ntransmit: {enabled: true, watchdog_seconds: 45}\n";

#[test]
fn file_generation_preserves_message_and_never_replaces_an_existing_file() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("settings.yaml"), SETTINGS).unwrap();
    let run = || {
        Command::new(env!("CARGO_BIN_EXE_tdigi"))
            .current_dir(dir.path())
            .args([
                "digital-tx",
                "--settings",
                "settings.yaml",
                "--mode",
                "olivia-8-250",
                "--dial-hz",
                "14107000",
                "--message",
                "CQ Test 73",
                "--wav",
                "message.wav",
            ])
            .output()
            .unwrap()
    };
    let first = run();
    assert!(first.status.success(), "{first:?}");
    assert!(String::from_utf8_lossy(&first.stderr).contains("CQ Test 73"));
    let wav = hound::WavReader::open(dir.path().join("message.wav")).unwrap();
    assert_eq!(wav.spec().sample_rate, 12000);
    assert_eq!(wav.spec().channels, 1);
    assert!(wav.duration() > 30 * 12000);
    fs::write(dir.path().join("message.wav"), b"preserve").unwrap();
    assert!(!run().status.success());
    assert_eq!(
        fs::read(dir.path().join("message.wav")).unwrap(),
        b"preserve"
    );
}

#[test]
#[cfg(target_os = "linux")]
fn simulated_send_requires_arm_and_enforces_duty_across_invocations() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("settings.yaml"), SETTINGS).unwrap();
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_tdigi"))
            .current_dir(dir.path())
            .env("XDG_DATA_HOME", dir.path())
            .args([
                "digital-tx",
                "--settings",
                "settings.yaml",
                "--mode",
                "rtty",
                "--dial-hz",
                "14080000",
                "--message",
                "DE K1ABC",
                "--simulate",
            ])
            .args(args)
            .output()
            .unwrap()
    };
    assert!(!run(&[]).status.success());
    let ok = run(&["--arm"]);
    assert!(ok.status.success(), "{ok:?}");
    assert!(String::from_utf8_lossy(&ok.stderr).contains("PTT released"));
    let blocked = run(&["--arm"]);
    assert!(!blocked.status.success(), "{blocked:?}");
    assert!(
        String::from_utf8_lossy(&blocked.stderr).contains("cooling down"),
        "{blocked:?}"
    );
}
