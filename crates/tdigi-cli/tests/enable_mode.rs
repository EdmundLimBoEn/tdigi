use std::{fs, process::Command};
use tdigi_core::{
    config::{Source, load_config, load_config_with_mode_overrides},
    decoder::Mode,
    source::multi_kiwi::MultiKiwiSource,
};

const REPLAY: &str = r#"version: 1
swl: true
source: {type: file, path: signal.iq, format: s16le, rate: 12000, freq_hz: 14059300, start_utc: "2026-12-04T12:00:00Z"}
receive_plan:
  kind: explicit
  slices:
    - {name: monitor, mode: RTTY, offset_hz: -4000, decoder: rtty}
    - {name: other, mode: PSK31, offset_hz: -2500, decoder: psk31}
    - {name: morse, mode: CW, offset_hz: 0, decoder: cw}
    - {name: wide, mode: OLIVIA16, offset_hz: -3000, decoder: olivia}
    - {name: slots, mode: FT4, offset_hz: 1500, decoder: jt9}
decode: {hidden_modes: [CW, OLIVIA, OLIVIA16, FT4]}
"#;

#[test]
fn enable_mode_decodes_hidden_cw_for_one_replay() {
    let dir = tempfile::tempdir().unwrap();
    let profile = dir.path().join("profile.yaml");
    fs::write(&profile, REPLAY).unwrap();
    // SOS twice at 20 WPM. Each 60 ms unit contains 42 cycles of a 700 Hz carrier.
    let mut iq = vec![0; 6000 * 4];
    for key in "101010001110111011100010101000".repeat(2).bytes() {
        let level = if key == b'1' { 14000.0 } else { 0.0 };
        for n in 0..720 {
            let phase = std::f64::consts::TAU * 700.0 * f64::from(n) / 12000.0;
            for sample in [phase.cos(), phase.sin()] {
                iq.extend_from_slice(&((level * sample) as i16).to_le_bytes());
            }
        }
    }
    iq.resize(iq.len() + 24000 * 4, 0);
    fs::write(dir.path().join("signal.iq"), iq).unwrap();

    let replay = |args: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_tdigi"))
            .args(["m1", "replay", "--config"])
            .arg(&profile)
            .args(args)
            .output()
            .unwrap();
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert!(output.status.success(), "{stderr}");
        let stdout = String::from_utf8(output.stdout).unwrap();
        let text: String = stdout
            .lines()
            .filter(|line| line.contains(" CW morse 14059300 "))
            .map(|line| line.rsplit(' ').next().unwrap())
            .collect();
        (text, stderr)
    };
    assert!(replay(&[]).0.is_empty());
    let (text, log) = replay(&[
        "--enable-mode=cw",
        "--enable-mode=olivia",
        "--enable-mode=ft8",
        "--disable-mode=psk31",
    ]);
    assert!(text.contains("SOS"), "{text:?}");
    assert!(log.contains("slice: monitor RTTY offset=-4000 Hz"), "{log}");
    assert!(log.contains("slice: wide Olivia offset=-3000 Hz"), "{log}");
    assert_eq!(log.matches("slice: ").count(), 3, "{log}");
    assert_eq!(fs::read_to_string(&profile).unwrap(), REPLAY);
}

#[test]
fn enable_mode_rejects_conflicts_and_invalid_profiles_before_opening() {
    let dir = tempfile::tempdir().unwrap();
    let profile = dir.path().join("profile.yaml");
    for command in ["live", "replay"] {
        let mut cli = Command::new(env!("CARGO_BIN_EXE_tdigi"));
        cli.args(["m1", command, "--enable-mode", "cw"]);
        let missing = cli.output().unwrap();
        assert!(!missing.status.success());
        assert!(String::from_utf8_lossy(&missing.stderr).contains("--config"));
        let conflict = cli
            .arg("--config")
            .arg(&profile)
            .args(["--disable-mode", "cw"])
            .output()
            .unwrap();
        assert!(!conflict.status.success());
        assert!(String::from_utf8_lossy(&conflict.stderr).contains("cannot name the same family"));
    }
    for (yaml, expected) in [
        (
            format!("{REPLAY}station: {{iaru_region: 0}}\n"),
            "IARU Region",
        ),
        (
            REPLAY.replace("[CW,", "[RTTY, PSK31, CW,"),
            "Enable at least one",
        ),
        (
            REPLAY.replace("decoder: cw", "decoder: jt9"),
            "matching decoder",
        ),
    ] {
        fs::write(&profile, yaml).unwrap();
        let output = Command::new(env!("CARGO_BIN_EXE_tdigi"))
            .args(["m1", "replay", "--config"])
            .arg(&profile)
            .args(["--enable-mode", "cw"])
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success());
        assert!(stderr.contains(expected), "{stderr}");
        assert!(!stderr.contains("receiver_profile="), "{stderr}");
    }
}

#[test]
fn enable_mode_checks_explicit_js8_before_opening_the_receiver() {
    let dir = tempfile::tempdir().unwrap();
    let profile = dir.path().join("profile.yaml");
    let yaml = REPLAY
        .replace(
            "mode: CW, offset_hz: 0, decoder: cw",
            "mode: JS8Fast, offset_hz: 0, decoder: js8call",
        )
        .replace("[CW,", "[JS8Fast,");
    fs::write(&profile, &yaml).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_tdigi"))
        .args(["m1", "replay", "--config"])
        .arg(&profile)
        .args(["--enable-mode", "js8call"])
        .env("TDIGI_JS8", dir.path().join("absent-js8"))
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success());
    assert!(stderr.contains("JS8Call needs"), "{stderr}");
    assert!(!stderr.contains("receiver_profile="), "{stderr}");
    assert_eq!(fs::read_to_string(profile).unwrap(), yaml);
}

#[test]
fn enable_mode_preserves_legacy_slices_and_relative_iq_paths() {
    let dir = tempfile::tempdir().unwrap();
    let profile = dir.path().join("file.yaml");
    fs::write(&profile, include_str!("../../../examples/m1-file.yaml")).unwrap();
    let config =
        load_config_with_mode_overrides(&profile, |mode| (mode == Mode::Cw).then_some(true))
            .unwrap();
    assert_eq!(config.slices.len(), 1);
    assert_eq!(config.slices[0].mode, Mode::Ft8);
    let Source::File { path, .. } = config.source else {
        panic!("expected an IQ file");
    };
    assert_eq!(path, dir.path().join("../demo-iq/sample.cf32"));
}

#[test]
fn enable_mode_restores_only_the_requested_kiwi_with_saved_permission() {
    let yaml = r#"version: 1
swl: true
source:
  type: web_sdr
  url: "ws://localhost:8073"
  rate: 12000
  freq_hz: 14083000
  opted_in: true
  extra_slices:
    - url: "ws://localhost:8074"
      center_hz: 14059300
      slices: [{name: cw, mode: CW, offset_hz: 0, decoder: cw}]
    - url: "ws://localhost:8075"
      center_hz: 14070000
      slices: [{name: psk, mode: PSK31, offset_hz: 0, decoder: psk31}]
receive_plan: {kind: kiwi, meters: 20, focus: RTTY}
decode: {hidden_modes: [CW, PSK31]}
"#;
    let dir = tempfile::tempdir().unwrap();
    let profile = dir.path().join("kiwi.yaml");
    let load =
        || load_config_with_mode_overrides(&profile, |mode| (mode == Mode::Cw).then_some(true));
    fs::write(&profile, yaml).unwrap();
    let saved = load_config(&profile).unwrap();
    let primary = MultiKiwiSource::from_config(&saved.source, &saved.slices).unwrap();
    assert_eq!(primary.plans().len(), 1);
    let error = load().unwrap_err().to_string();
    assert!(error.contains("Allow multiple slots"), "{error}");
    let swap = yaml
        .replace("localhost:8073", "127.0.0.1:8073")
        .replace("[CW, PSK31]", "[CW]");
    fs::write(&profile, &swap).unwrap();
    let error = load().unwrap_err().to_string();
    assert!(error.contains("Allow multiple slots"), "{error}");
    let config = load_config_with_mode_overrides(&profile, |mode| match mode {
        Mode::Cw => Some(true),
        Mode::Psk31 => Some(false),
        _ => None,
    })
    .unwrap();
    let live = MultiKiwiSource::from_config(&config.source, &config.slices).unwrap();
    assert_eq!(live.plans().len(), 2);
    assert_eq!(live.plans()[0].slices[0].mode, Mode::Rtty);
    assert_eq!(live.plans()[1].slices[0].mode, Mode::Cw);
    assert_eq!(live.plans()[1].receiver.dial_hz, 14_059_300);
    assert_eq!(fs::read_to_string(&profile).unwrap(), swap);
    let shared = yaml.replace(
        "opted_in: true",
        "opted_in: true\n  allow_shared_receiver: true",
    );
    fs::write(&profile, &shared).unwrap();
    let config = load().unwrap();
    let live = MultiKiwiSource::from_config(&config.source, &config.slices).unwrap();
    assert_eq!(live.plans().len(), 2);
    assert_eq!(live.plans()[0].slices[0].mode, Mode::Rtty);
    assert_eq!(live.plans()[1].slices[0].mode, Mode::Cw);
    assert_eq!(live.plans()[1].receiver.dial_hz, 14_059_300);
    let revoked = shared.replace("opted_in: true", "opted_in: false");
    fs::write(&profile, revoked).unwrap();
    let error = load().unwrap_err().to_string();
    assert!(error.contains("Confirm permission"), "{error}");
}
