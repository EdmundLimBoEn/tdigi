use std::process::Command;

fn live() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_tdigi"));
    command.args(["m1", "live"]);
    command
}

#[test]
fn discovery_cannot_accidentally_start_a_session() {
    for args in [
        ["--list-audio-inputs", "--config", "missing.yaml"],
        ["--audio-input-info", "default", "--dx-info"],
        ["--list-audio-inputs", "--audio-input-info", "default"],
    ] {
        let output = live().args(args).output().unwrap();
        assert_eq!(output.status.code(), Some(2), "{output:?}");
        assert!(output.stdout.is_empty());
        assert!(String::from_utf8_lossy(&output.stderr).contains("cannot be used with"));
    }
}

#[cfg(not(feature = "audio-input"))]
#[test]
fn headless_build_explains_how_to_enable_discovery() {
    let output = live().arg("--list-audio-inputs").output().unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    assert!(String::from_utf8_lossy(&output.stderr).contains("--features audio-input"));
}

#[cfg(all(feature = "audio-input", target_os = "linux"))]
#[test]
fn invalid_alsa_configuration_is_a_reported_error() {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("asound.conf");
    std::fs::write(&config, "pcm.bad {").unwrap();
    for args in [
        &["--list-audio-inputs"][..],
        &["--audio-input-info", "default"],
    ] {
        let result = live()
            .env("ALSA_CONFIG_PATH", &config)
            .args(args)
            .output()
            .unwrap();
        assert_eq!(result.status.code(), Some(1), "{result:?}");
        assert!(result.stdout.is_empty());
        let stderr = String::from_utf8_lossy(&result.stderr);
        assert!(
            stderr.contains("tdigi:") && !stderr.contains("panicked"),
            "{stderr}"
        );
    }
}

#[cfg(all(feature = "audio-input", target_os = "linux"))]
#[test]
fn virtual_input_id_can_be_used_to_query_the_actual_stream_format() {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("asound.conf");
    std::fs::write(
        &config,
        r#"pcm.tdigi_fixture {
            type null
            hint { show on description "TDIGI virtual input" }
        }"#,
    )
    .unwrap();
    let inspect = |args: &[&str]| {
        live()
            .env("ALSA_CONFIG_PATH", &config)
            .args(args)
            .output()
            .unwrap()
    };
    let list = inspect(&["--list-audio-inputs"]);
    assert!(list.status.success(), "{list:?}");
    let inputs: Vec<serde_json::Value> = serde_json::from_slice(&list.stdout).unwrap();
    let fixture = inputs
        .iter()
        .find(|i| i["name"] == "TDIGI virtual input")
        .unwrap();
    let id = fixture["audio_device"].as_str().unwrap();
    let info = inspect(&["--audio-input-info", id]);
    assert!(info.status.success(), "{info:?}");
    let format: serde_json::Value = serde_json::from_slice(&info.stdout).unwrap();
    assert_eq!(format["audio_device"], id);
    assert_eq!(format["channels"], 2);
    assert_eq!(format["rate"], 48_000);

    let missing = inspect(&["--audio-input-info", "alsa:tdigi_missing"]);
    assert!(!missing.status.success());
    assert!(missing.stdout.is_empty());
}
