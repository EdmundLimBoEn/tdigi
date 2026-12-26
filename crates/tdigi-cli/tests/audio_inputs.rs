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

#[cfg(all(feature = "audio-input", target_os = "linux"))]
#[test]
fn alsa_inspection_preserves_listed_ids_and_direction() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("asound.conf");
    std::fs::write(
        &path,
        r#"
        pcm.!default { type null }
        pcm.card { @args [ CARD ] @args.CARD { type string } type null }
        pcm.alias { @args [ CARD DEV ] @args.CARD { type string } @args.DEV { type integer } type null }
        pcm.sink { type null }
        namehint.pcm.0 "card:CARD=USB|TDIGI card|IOIDInput"
        namehint.pcm.1 "alias:CARD=USB,DEV=0|TDIGI alias|IOIDInput"
        namehint.pcm.2 "sink|Playback only|IOIDOutput"
        namehint.pcm.3 "alias:CARD=USB|Playback only|IOIDOutput"
        namehint.pcm.4 "alias:CARD=OTHER,DEV=0|Another input|IOIDInput"
        namehint.pcm.5 "alias:CARD=DUAL,DEV=0|Speaker|IOIDOutput"
        namehint.pcm.6 "alias:CARD=DUAL,DEV=0|Microphone|IOIDInput"
        "#,
    ).unwrap();
    let run = |args: &[&str]| {
        live()
            .env("ALSA_CONFIG_PATH", &path)
            .args(args)
            .output()
            .unwrap()
    };
    let list = run(&["--list-audio-inputs"]);
    assert!(list.status.success(), "{list:?}");
    let list: Vec<serde_json::Value> = serde_json::from_slice(&list.stdout).unwrap();
    let card = list
        .iter()
        .find(|item| item["name"] == "TDIGI card")
        .unwrap();
    assert!(!list.iter().any(|item| item["audio_device"] == "alsa:sink"));

    for id in [
        card["audio_device"].as_str().unwrap(),
        "alsa:alias:USB,0",
        "alsa:alias:OTHER,0",
        "alsa:alias:CARD=OTHER,DEV=0",
        "alsa:alias:CARD=DUAL,DEV=0",
        "alsa:alias:DUAL,0",
        "default",
    ] {
        let result = run(&["--audio-input-info", id]);
        assert!(result.status.success(), "{result:?}");
        let info: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
        assert_eq!(info["audio_device"], id);
        assert_eq!(info["rate"], 48_000);
        assert_eq!(info["channels"], 2);
    }
    // Adding DEV=0 can select another input when the named ID is absent or output-only.
    for id in [
        "alsa:sink",
        "alsa:alias:DUAL",
        "alsa:alias:OTHER",
        "alsa:alias:CARD=USB",
        "alsa:alias:CARD=OTHER",
        "ALSA:alias:CARD=OTHER",
    ] {
        let sink = run(&["--audio-input-info", id]);
        assert_eq!(sink.status.code(), Some(1), "{sink:?}");
        assert!(sink.stdout.is_empty());
    }
}

#[cfg(all(feature = "audio-input", target_os = "linux"))]
#[test]
fn missing_positional_hint_cannot_redirect_to_another_device() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("asound.conf");
    let config = r#"
pcm.radio {
    @args [ CARD DEV ]
    @args.CARD { type string }
    @args.DEV { type integer default 1 }
    type plug
    slave.pcm { @func concat strings [ "mock_" $CARD "_" $DEV ] }
}
pcm.mock_USB_0 { type null }
pcm.mock_USB_1 { type null }
pcm.mock_USB_8 { type null }
pcm.mock_USB_10 { type null }
namehint.pcm.0 "radio:CARD=USB,DEV=0|Device zero|IOIDInput"
namehint.pcm.1 "radio:CARD=USB,DEV=1|Device one|IOIDInput"
namehint.pcm.2 "radio:CARD=USB,DEV=10|Device ten|IOIDInput"
"#;
    let inspect = |id: &str| {
        live()
            .env("ALSA_CONFIG_PATH", &path)
            .args(["--audio-input-info", id])
            .output()
            .unwrap()
    };
    let hint = r#"namehint.pcm.3 "radio:USB|Configured default|IOIDInput"
namehint.pcm.4 "radio:USB,010|Octal eight|IOIDInput""#;
    std::fs::write(&path, format!("{config}{hint}\n")).unwrap();
    let ids = ["alsa:radio:USB", "alsa:radio:USB,010"];
    for id in ids {
        assert!(inspect(id).status.success(), "{id}");
    }

    // Only the hints disappeared. USB still defaults to 1 and 010 means 8.
    std::fs::write(&path, config).unwrap();
    for id in ids {
        let stale = inspect(id);
        assert_eq!(stale.status.code(), Some(1), "{id}: {stale:?}");
        assert!(stale.stdout.is_empty());
    }
    for id in ["alsa:radio:USB,0", "alsa:radio:USB,1", "alsa:radio:USB,10"] {
        assert!(inspect(id).status.success(), "{id}");
    }
}
