use std::process::Command;

fn live() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_tdigi"));
    command.args(["m1", "live"]);
    command
}

#[test]
fn output_discovery_rejects_session_options_before_startup() {
    for args in [
        ["--list-audio-outputs", "--config", "missing.yaml"],
        ["--list-audio-outputs", "--source", "tci"],
        ["--list-serial-ports", "--audio-output-info", "default"],
        ["--audio-output-info", "default", "--dx-info"],
        ["--list-audio-outputs", "--audio-output-info", "default"],
    ] {
        let result = live().args(args).output().unwrap();
        assert_eq!(result.status.code(), Some(2), "{result:?}");
        assert!(result.stdout.is_empty());
        assert!(String::from_utf8_lossy(&result.stderr).contains("cannot be used with"));
    }
}

#[cfg(not(feature = "audio-output"))]
#[test]
fn headless_build_explains_both_output_commands() {
    for args in [
        &["--list-audio-outputs"][..],
        &["--audio-output-info", "default"],
    ] {
        let result = live().args(args).output().unwrap();
        assert_eq!(result.status.code(), Some(1), "{result:?}");
        assert!(result.stdout.is_empty());
        assert!(String::from_utf8_lossy(&result.stderr).contains("--features audio-output"));
    }
}

#[cfg(all(feature = "audio-output", target_os = "linux"))]
#[test]
fn alsa_outputs_are_listed_by_id_and_inspected_only_on_request() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("asound.conf");
    let run = |args: &[&str]| {
        live()
            .env("ALSA_CONFIG_PATH", &path)
            .args(args)
            .output()
            .unwrap()
    };
    let read = |args: &[&str]| -> serde_json::Value {
        let result = run(args);
        assert!(result.status.success(), "{result:?}");
        serde_json::from_slice(&result.stdout).unwrap()
    };
    let fails = |args: &[&str]| {
        let result = run(args);
        assert_eq!(result.status.code(), Some(1), "{result:?}");
        assert!(result.stdout.is_empty());
        let stderr = String::from_utf8_lossy(&result.stderr);
        assert!(
            stderr.contains("tdigi:") && !stderr.contains("panicked"),
            "{stderr}"
        );
    };
    std::fs::write(
        &path,
        r#"
        pcm.!default { type null }
        pcm.a { type null }
        pcm.solo { @args [ CARD ] @args.CARD { type string } type null }
        pcm.mic { type null }
        namehint.pcm.0 'a|Studio "東京"|IOIDOutput'
        namehint.pcm.1 'solo:CARD=USB|Studio "東京"|IOIDOutput'
        namehint.pcm.2 "mic|Input only|IOIDInput"
        namehint.pcm.3 "missing|Offline|IOIDOutput"
    "#,
    )
    .unwrap();

    let list = read(&["--list-audio-outputs"]);
    let outputs = list.as_array().unwrap();
    // CPAL can list physical cards independently of ALSA's virtual device hints.
    assert!(
        !outputs
            .iter()
            .any(|item| item["audio_device"] == "alsa:mic")
    );
    for id in ["alsa:a", "alsa:solo:CARD=USB"] {
        let item = outputs
            .iter()
            .find(|item| item["audio_device"] == id)
            .unwrap();
        assert_eq!(item["name"], "Studio \"東京\"");
        let info = read(&[
            "--audio-output-info",
            item["audio_device"].as_str().unwrap(),
        ]);
        assert_eq!(info["audio_device"], id);
        assert_eq!(info["channels"], 2);
        assert_eq!(info["rate"], 48_000);
        assert_eq!(info["format"], "f32");
    }
    assert_eq!(read(&["--audio-output-info", "default"])["rate"], 48_000);
    assert!(
        outputs
            .iter()
            .any(|item| item["audio_device"] == "alsa:missing")
    );
    for id in [
        "alsa:mic",
        "alsa:missing",
        "alsa:unknown",
        "alsa:solo:CARD=USB,DEV=0",
        "bad-id",
    ] {
        fails(&["--audio-output-info", id]);
    }

    std::fs::write(
        &path,
        r#"
pcm.tdigi_solo { @args [ CARD ] @args.CARD { type string } type null }
pcm.hw {
    @args [ CARD DEV ]
    @args.CARD { type string }
    @args.DEV { type integer }
    type null
}
namehint.pcm.0 "tdigi_solo:CARD=USB|Test output|IOIDOutput"
namehint.pcm.1 "hw:CARD=USB|Test input|IOIDInput"
namehint.pcm.2 "hw:CARD=USB,DEV=0|Test output|IOIDOutput"
namehint.pcm.3 "hw:CARD=OTHER,DEV=0|Another output|IOIDOutput"
namehint.pcm.4 "hw:CARD=DUAL,DEV=0|Microphone|IOIDInput"
namehint.pcm.5 "hw:CARD=DUAL,DEV=0|Speaker|IOIDOutput"
"#,
    )
    .unwrap();
    for id in [
        "alsa:hw:USB,0",
        "alsa:hw:CARD=USB,DEV=0",
        "alsa:hw:CARD=DUAL,DEV=0",
        "alsa:hw:DUAL,0",
    ] {
        assert_eq!(read(&["--audio-output-info", id])["rate"], 48_000);
    }
    // A missing or input-only named device must not turn into a different output.
    for id in [
        "alsa:hw:DUAL",
        "alsa:hw:OTHER",
        "alsa:hw:CARD=USB",
        "ALSA:hw:CARD=USB",
        "alsa:hw:CARD=OTHER",
    ] {
        fails(&["--audio-output-info", id]);
    }

    std::fs::write(&path, "# empty\n").unwrap();
    let cleared = read(&["--list-audio-outputs"]);
    assert!(
        !cleared
            .as_array()
            .unwrap()
            .iter()
            .any(|item| item["audio_device"] == "alsa:a")
    );
    std::fs::write(&path, "pcm.bad {").unwrap();
    fails(&["--list-audio-outputs"]);
    fails(&["--audio-output-info", "default"]);
}

#[cfg(all(feature = "audio-output", target_os = "linux"))]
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
namehint.pcm.0 "plughw:CARD=USB,DEV=0|Device zero|IOIDOutput"
namehint.pcm.1 "plughw:CARD=USB,DEV=1|Device one|IOIDOutput"
namehint.pcm.2 "plughw:CARD=USB,DEV=10|Device ten|IOIDOutput"
pcm.swapped {
    @args [ DEV CARD ]
    @args.DEV { type integer }
    @args.CARD { type string }
    type plug
    slave.pcm { @func concat strings [ "mock_" $CARD "_" $DEV ] }
}
pcm.mock_0_1 { type null }
pcm.mock_1_0 { type null }
namehint.pcm.5 "swapped:CARD=1,DEV=0|Other device|IOIDOutput"
namehint.pcm.6 "swapped:CARD=0,DEV=1|Original device|IOIDOutput"
"#;
    let inspect = |id: &str| {
        live()
            .env("ALSA_CONFIG_PATH", &path)
            .args(["--audio-output-info", id])
            .output()
            .unwrap()
    };
    let hint = r#"namehint.pcm.3 "plughw:USB|Configured default|IOIDOutput"
namehint.pcm.4 "plughw:USB,010|Octal eight|IOIDOutput"
namehint.pcm.7 "swapped:1,0|Device one on card zero|IOIDOutput""#;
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
