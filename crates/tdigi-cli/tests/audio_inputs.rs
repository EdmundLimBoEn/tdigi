use std::process::Command;

fn audio_inputs() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_tdigi"));
    command.arg("audio-inputs");
    command
}

#[test]
fn discovery_queries_are_standalone() {
    for args in [
        &["--json", "--config", "missing.yaml"][..],
        &["--info", "default", "--dx-info"],
        &["--json", "--info", "default"],
        &["--info"],
    ] {
        let output = audio_inputs().args(args).output().unwrap();
        assert_eq!(output.status.code(), Some(2), "{output:?}");
        assert!(output.stdout.is_empty());
        assert!(!output.stderr.is_empty());
    }
}

#[cfg(target_os = "linux")]
#[test]
fn invalid_alsa_configuration_is_a_reported_error() {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("asound.conf");
    std::fs::write(&config, "pcm.bad {").unwrap();
    for (args, error) in [
        (&[][..], "Could not list audio inputs"),
        (&["--json"], "Could not list audio inputs"),
        (&["--info", "default"], "Could not inspect audio input"),
    ] {
        let result = audio_inputs()
            .env("ALSA_CONFIG_PATH", &config)
            .args(args)
            .output()
            .unwrap();
        assert_eq!(result.status.code(), Some(1), "{result:?}");
        assert!(result.stdout.is_empty());
        let stderr = String::from_utf8_lossy(&result.stderr);
        assert!(
            stderr.contains(error) && !stderr.contains("panicked"),
            "{stderr}"
        );
    }
}

#[cfg(target_os = "linux")]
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
        audio_inputs()
            .env("ALSA_CONFIG_PATH", &config)
            .args(args)
            .output()
            .unwrap()
    };
    let list = inspect(&["--json"]);
    assert!(list.status.success(), "{list:?}");
    let inputs: Vec<serde_json::Value> = serde_json::from_slice(&list.stdout).unwrap();
    let fixture = inputs
        .iter()
        .find(|i| i["name"] == "TDIGI virtual input")
        .unwrap();
    let id = fixture["audio_device"].as_str().unwrap();
    assert_eq!(id, "alsa:tdigi_fixture");
    let tsv = inspect(&[]);
    assert!(tsv.status.success(), "{tsv:?}");
    assert!(
        String::from_utf8(tsv.stdout)
            .unwrap()
            .lines()
            .any(|line| line == "alsa:tdigi_fixture\tTDIGI virtual input")
    );
    let info = inspect(&["--info", id]);
    assert!(info.status.success(), "{info:?}");
    let format: serde_json::Value = serde_json::from_slice(&info.stdout).unwrap();
    assert_eq!(format["audio_device"], id);
    assert_eq!(format["channels"], 2);
    assert_eq!(format["rate"], 48_000);

    let missing = inspect(&["--info", "alsa:tdigi_missing"]);
    assert!(!missing.status.success());
    assert!(missing.stdout.is_empty());
}

#[cfg(target_os = "linux")]
#[test]
fn alsa_inspection_preserves_listed_ids_and_direction() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("asound.conf");
    std::fs::write(
        &path,
        r#"
        pcm.!default { type null }
        pcm.card { @args [ CARD ] @args.CARD { type string } type null }
        pcm.hw { @args [ CARD DEV ] @args.CARD { type string } @args.DEV { type integer } type null }
        pcm.sink { type null }
        namehint.pcm.0 "card:CARD=USB|TDIGI card|IOIDInput"
        namehint.pcm.1 "hw:CARD=USB,DEV=0|TDIGI alias|IOIDInput"
        namehint.pcm.2 "sink|Playback only|IOIDOutput"
        namehint.pcm.3 "hw:CARD=USB|Playback only|IOIDOutput"
        namehint.pcm.4 "hw:CARD=OTHER,DEV=0|Another input|IOIDInput"
        namehint.pcm.5 "hw:CARD=DUAL,DEV=0|Speaker|IOIDOutput"
        namehint.pcm.6 "hw:CARD=DUAL,DEV=0|Microphone|IOIDInput"
        namehint.pcm.7 "hw:CARD=BLOCKED,DEV=0|Explicit input|IOIDInput"
        namehint.pcm.8 "hw:BLOCKED,0|Playback alias|IOIDOutput"
        "#,
    ).unwrap();
    let run = |args: &[&str]| {
        audio_inputs()
            .env("ALSA_CONFIG_PATH", &path)
            .args(args)
            .output()
            .unwrap()
    };
    let list = run(&["--json"]);
    assert!(list.status.success(), "{list:?}");
    let list: Vec<serde_json::Value> = serde_json::from_slice(&list.stdout).unwrap();
    let card = list
        .iter()
        .find(|item| item["name"] == "TDIGI card")
        .unwrap();
    assert!(!list.iter().any(|item| item["audio_device"] == "alsa:sink"));

    for id in [
        card["audio_device"].as_str().unwrap(),
        "alsa:hw:USB,0",
        "alsa:hw:OTHER,0",
        "alsa:hw:CARD=OTHER,DEV=0",
        "alsa:hw:CARD=DUAL,DEV=0",
        "alsa:hw:DUAL,0",
        "alsa:hw:CARD=BLOCKED,DEV=0",
        "default",
    ] {
        let result = run(&["--info", id]);
        assert!(result.status.success(), "{result:?}");
        let info: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
        assert_eq!(info["audio_device"], id);
        assert_eq!(info["rate"], 48_000);
        assert_eq!(info["channels"], 2);
    }
    // Adding DEV=0 can select another input when the named ID is absent or output-only.
    for id in [
        "alsa:sink",
        "alsa:hw:BLOCKED,0",
        "alsa:hw:DUAL",
        "alsa:hw:OTHER",
        "alsa:hw:CARD=USB",
        "alsa:hw:CARD=OTHER",
        "ALSA:hw:CARD=OTHER",
    ] {
        let sink = run(&["--info", id]);
        assert_eq!(sink.status.code(), Some(1), "{sink:?}");
        assert!(sink.stdout.is_empty());
    }
}

#[cfg(target_os = "linux")]
#[test]
fn missing_positional_hint_cannot_redirect_to_another_device() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("asound.conf");
    let config = r#"
pcm.plughw {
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
namehint.pcm.0 "plughw:CARD=USB,DEV=0|Device zero|IOIDInput"
namehint.pcm.1 "plughw:CARD=USB,DEV=1|Device one|IOIDInput"
namehint.pcm.2 "plughw:CARD=USB,DEV=10|Device ten|IOIDInput"
pcm.swapped {
    @args [ DEV CARD ]
    @args.DEV { type integer }
    @args.CARD { type string }
    type plug
    slave.pcm { @func concat strings [ "mock_" $CARD "_" $DEV ] }
}
pcm.mock_0_1 { type null }
pcm.mock_1_0 { type null }
namehint.pcm.5 "swapped:CARD=1,DEV=0|Other device|IOIDInput"
namehint.pcm.6 "swapped:CARD=0,DEV=1|Original device|IOIDInput"
"#;
    let inspect = |id: &str| {
        audio_inputs()
            .env("ALSA_CONFIG_PATH", &path)
            .args(["--info", id])
            .output()
            .unwrap()
    };
    let hint = r#"namehint.pcm.3 "plughw:USB|Configured default|IOIDInput"
namehint.pcm.4 "plughw:USB,010|Octal eight|IOIDInput"
namehint.pcm.7 "swapped:1,0|Device one on card zero|IOIDInput""#;
    std::fs::write(&path, format!("{config}{hint}\n")).unwrap();
    let ids = ["alsa:plughw:USB", "alsa:plughw:USB,010", "alsa:swapped:1,0"];
    for id in ids {
        assert!(inspect(id).status.success(), "{id}");
    }

    // Only the hints disappeared. USB defaults to 1, 010 means 8, and swapped takes DEV first.
    std::fs::write(&path, config).unwrap();
    for id in ids {
        let stale = inspect(id);
        assert_eq!(stale.status.code(), Some(1), "{id}: {stale:?}");
        assert!(stale.stdout.is_empty());
    }
    for id in [
        "alsa:plughw:USB,0",
        "alsa:plughw:USB,1",
        "alsa:plughw:USB,10",
        "alsa:swapped:CARD=0,DEV=1",
        "alsa:swapped:CARD=1,DEV=0",
    ] {
        assert!(inspect(id).status.success(), "{id}");
    }
}
