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
    for (enabled, disabled) in [
        ("js8call", "js8slow"),
        ("js8fast", "js8call"),
        ("olivia", "olivia16"),
        ("olivia16", "olivia"),
    ] {
        let result = Command::new(env!("CARGO_BIN_EXE_tdigi"))
            .args(["m1", "replay", "--config"])
            .arg(&profile)
            .args(["--enable-mode", enabled, "--disable-mode", disabled])
            .output()
            .unwrap();
        assert!(!result.status.success());
        assert!(String::from_utf8_lossy(&result.stderr).contains("cannot name the same family"));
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
    let error = load_config(&profile).unwrap_err().to_string();
    assert!(error.contains("Allow multiple slots"), "{error}");
    let error = load().unwrap_err().to_string();
    assert!(error.contains("Allow multiple slots"), "{error}");
    let swap = yaml
        .replace("localhost:8073", "127.0.0.1:8073")
        .replace("[CW, PSK31]", "[CW]");
    fs::write(&profile, &swap).unwrap();
    let error = load().unwrap_err().to_string();
    assert!(error.contains("Allow multiple slots"), "{error}");
    let separate = swap.replace("localhost:8075", "127.0.0.2:8075");
    fs::write(&profile, &separate).unwrap();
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
    assert_eq!(fs::read_to_string(&profile).unwrap(), separate);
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

#[test]
fn enable_mode_leaves_visible_js8_and_legacy_loading_unchanged() {
    let dir = tempfile::tempdir().unwrap();
    let profile = dir.path().join("profile.yaml");
    let visible = REPLAY.replace(
        "mode: CW, offset_hz: 0, decoder: cw",
        "mode: JS8Fast, offset_hz: 0, decoder: js8call",
    );
    let legacy = include_str!("../../../examples/m1-file.yaml")
        .replace("../demo-iq/sample.cf32", "missing.cf32")
        .replace("mode: FT8", "mode: JS8Call")
        .replace("decoder: jt9", "decoder: js8call");
    for yaml in [legacy, visible] {
        fs::write(&profile, yaml).unwrap();
        let mut cli = Command::new(env!("CARGO_BIN_EXE_tdigi"));
        cli.args(["m1", "replay", "--config"])
            .arg(&profile)
            .env("TDIGI_JS8", dir.path().join("missing-js8"));
        let plain = cli.output().unwrap();
        assert!(!plain.status.success());
        let error = String::from_utf8_lossy(&plain.stderr);
        assert!(error.contains("receiver_profile="), "{error}");
        let enabled = cli.arg("--enable-mode=js8call").output().unwrap();
        assert_eq!(enabled.status, plain.status);
        assert_eq!(String::from_utf8_lossy(&enabled.stderr), error);
    }
}

// The JS8 helper qualification is cached for the lifetime of the process.
fn run_with_js8(test: &str, helper: &std::path::Path) {
    let child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", test])
        .env("TDIGI_TEST_MODE_PLAN", "1")
        .env("TDIGI_JS8", helper)
        .env("TDIGI_JS8_TEXT", helper)
        .output()
        .unwrap();
    assert!(
        child.status.success() && String::from_utf8_lossy(&child.stdout).contains("1 passed"),
        "{child:?}"
    );
}

#[test]
fn enable_mode_requires_helpers_for_an_in_band_kiwi_js8_companion() {
    let dir = tempfile::tempdir().unwrap();
    if std::env::var_os("TDIGI_TEST_MODE_PLAN").is_none() {
        return run_with_js8(
            "enable_mode_requires_helpers_for_an_in_band_kiwi_js8_companion",
            &dir.path().join("missing-js8"),
        );
    }
    let profile = dir.path().join("kiwi.yaml");
    let yaml = r#"version: 1
swl: true
source:
  type: web_sdr
  url: "ws://127.0.0.1:8073"
  rate: 12000
  freq_hz: 7077000
  opted_in: true
receive_plan: {kind: kiwi, meters: 40, focus: FT8}
decode: {hidden_modes: [JS8Call]}
"#;
    let dials = |config: tdigi_core::config::Config| {
        let (_, center) = config.source.rate_and_center();
        config
            .slices
            .iter()
            .map(|s| (s.mode, center + s.offset_hz))
            .collect::<Vec<_>>()
    };
    fs::write(&profile, yaml).unwrap();
    assert_eq!(
        dials(load_config(&profile).unwrap()),
        [(Mode::Ft8, 7_074_000)]
    );
    let restore = |disable_ft8| {
        load_config_with_mode_overrides(&profile, |mode| match mode {
            Mode::Js8 => Some(true),
            Mode::Ft8 if disable_ft8 => Some(false),
            _ => None,
        })
    };
    for disable_ft8 in [false, true] {
        let error = restore(disable_ft8).unwrap_err().to_string();
        assert!(error.contains("JS8Call needs"), "{error}");
    }
    assert_eq!(fs::read_to_string(&profile).unwrap(), yaml);

    // On 80 m JS8 only fits after a wider handshake. Its missing helpers
    // must not force a new tune or lose either confirmed FT decoder.
    struct Wide;
    impl tdigi_core::source::IqSource for Wide {
        fn info(&self) -> tdigi_core::source::SourceInfo {
            tdigi_core::source::SourceInfo {
                rate_hz: 24_000,
                rf_center_hz: 3_572_000,
                start_utc: time::OffsetDateTime::UNIX_EPOCH,
            }
        }

        fn read_block(
            &mut self,
            _: &tdigi_core::Cancel,
        ) -> tdigi_core::Result<Option<tdigi_core::source::IqBlock>> {
            panic!("planning must not read audio")
        }
    }
    let wider = yaml
        .replace("meters: 40", "meters: 80")
        .replace("7077000", "3572000");
    fs::write(&profile, wider).unwrap();
    let mut plan = restore(false).unwrap();
    let initial = [(Mode::Ft8, 3_573_000), (Mode::Ft4, 3_568_000)];
    assert_eq!(dials(plan.clone()), initial);
    assert!(
        plan.apply_kiwi_rate(
            &mut Wide,
            &std::env::current_exe().unwrap(),
            &tdigi_core::Cancel::new()
        )
        .unwrap()
    );
    assert_eq!(dials(plan), initial);

    // The 60 m preset has no JS8 dial to restore.
    let no_js8 = yaml
        .replace("meters: 40", "meters: 60")
        .replace("7077000", "5358500");
    fs::write(&profile, &no_js8).unwrap();
    assert_eq!(
        dials(restore(false).unwrap()),
        [(Mode::Ft8, 5_357_000), (Mode::Ft4, 5_357_000)]
    );
    assert_eq!(fs::read_to_string(profile).unwrap(), no_js8);
}

#[cfg(unix)]
fn run_with_qualified_js8(test: &str) {
    let dir = tempfile::tempdir().unwrap();
    let helper = dir.path().join("probe");
    assert!(Command::new("/bin/sh")
            .args(["-ec", r#"printf '%s\n' "$2" > "$1"; chmod 700 "$1""#, "write"])
            .arg(&helper).arg(r#"#!/bin/sh
case "$1" in
  --version) echo 'tdigi-js8-text 2.2.0 protocol 2' ;;
  -h) echo 'Reads data from *.wav files. --js8 --sub-mode --syncStats' ;;
  -8) echo '120000  12  0.0 1500 A  tYuMzodwMXfN         1   '
      echo '<DecodeFinished>   1' ;;
  1) echo '{"kind":4,"message":"HELLO WORLD THIS IS A ","compound":"","from":"","to":"","command":"","extra":"","checksum":0,"cq":false}' ;;
  *) exit 1 ;;
esac"#).status().unwrap().success());
    run_with_js8(test, &helper);
}

#[cfg(unix)]
const KIWI_80M: &str = r#"version: 1
swl: true
source:
  type: web_sdr
  url: "ws://127.0.0.1:8073"
  rate: 12000
  freq_hz: 3583000
  opted_in: true
  extra_slices:
    - url: "ws://127.0.0.2:8073"
      center_hz: 3578000
      slices: [{name: other, mode: JS8Call, offset_hz: 0, decoder: js8call}]
receive_plan: {kind: kiwi, meters: 80, focus: RTTY}
decode: {hidden_modes: [JS8Call, CW]}
"#;

#[cfg(unix)]
#[test]
fn enable_mode_preserves_the_saved_kiwi_focus_and_its_visible_companion() {
    if std::env::var_os("TDIGI_TEST_MODE_PLAN").is_none() {
        return run_with_qualified_js8(
            "enable_mode_preserves_the_saved_kiwi_focus_and_its_visible_companion",
        );
    }
    let dir = tempfile::tempdir().unwrap();
    let profile = dir.path().join("kiwi.yaml");
    fs::write(&profile, KIWI_80M).unwrap();
    let dials = |config: tdigi_core::config::Config| {
        let Source::WebSdr { extra_slices, .. } = config.source else {
            panic!("expected a KiwiSDR source")
        };
        let [secondary] = extra_slices.as_slice() else {
            panic!("expected one secondary receiver")
        };
        secondary
            .slices
            .iter()
            .map(|s| (s.mode, secondary.center_hz + s.offset_hz))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        dials(load_config(&profile).unwrap()),
        [(Mode::Ft8, 3_573_000)]
    );
    let restore = |disabled| {
        load_config_with_mode_overrides(&profile, |mode| match mode {
            Mode::Js8 => Some(true),
            _ if Some(mode) == disabled => Some(false),
            _ => None,
        })
    };
    assert_eq!(
        dials(restore(None).unwrap()),
        [(Mode::Js8, 3_578_000), (Mode::Ft8, 3_573_000)]
    );
    assert_eq!(
        dials(restore(Some(Mode::Ft8)).unwrap()),
        [(Mode::Js8, 3_578_000)]
    );
    assert_eq!(
        dials(restore(Some(Mode::Ft4)).unwrap()),
        [(Mode::Js8, 3_578_000), (Mode::Ft8, 3_573_000)]
    );
    assert_eq!(fs::read_to_string(profile).unwrap(), KIWI_80M);
}

#[cfg(unix)]
#[test]
fn enable_mode_keeps_other_kiwi_receivers_on_their_saved_plan() {
    if std::env::var_os("TDIGI_TEST_MODE_PLAN").is_none() {
        return run_with_qualified_js8(
            "enable_mode_keeps_other_kiwi_receivers_on_their_saved_plan",
        );
    }
    let dir = tempfile::tempdir().unwrap();
    let profile = dir.path().join("kiwi.yaml");
    let yaml = KIWI_80M;
    let other = |config: tdigi_core::config::Config| {
        let Source::WebSdr { extra_slices, .. } = config.source else {
            panic!()
        };
        let first = &extra_slices[0];
        (
            first.center_hz,
            first
                .slices
                .iter()
                .map(|s| (s.mode, s.offset_hz))
                .collect::<Vec<_>>(),
        )
    };
    fs::write(&profile, yaml).unwrap();
    let saved = other(load_config(&profile).unwrap());
    assert!(
        saved
            .1
            .iter()
            .any(|(mode, offset)| *mode == Mode::Ft8 && saved.0 + offset == 3_573_000)
    );
    let restore_cw = |mode| (mode == Mode::Cw).then_some(true);
    assert_eq!(
        other(load_config_with_mode_overrides(&profile, restore_cw).unwrap()),
        saved
    );
    let swap = load_config_with_mode_overrides(&profile, |mode| match mode {
        Mode::Ft8 => Some(false),
        Mode::Cw => Some(true),
        _ => None,
    })
    .unwrap();
    let Source::WebSdr { extra_slices, .. } = swap.source else {
        panic!()
    };
    assert!(extra_slices.is_empty());
    let with_cw = yaml.replace(
        "receive_plan:",
        r#"    - url: "ws://127.0.0.3:8073"
      center_hz: 3560000
      slices: [{name: cw, mode: CW, offset_hz: 0, decoder: cw}]
receive_plan:"#,
    );
    fs::write(&profile, &with_cw).unwrap();
    let config = load_config_with_mode_overrides(&profile, restore_cw).unwrap();
    let Source::WebSdr { extra_slices, .. } = &config.source else {
        panic!()
    };
    assert_eq!(extra_slices.len(), 2);
    assert_eq!(extra_slices[1].slices[0].mode, Mode::Cw);
    assert_eq!(other(config), saved);
    let restored = other(
        load_config_with_mode_overrides(&profile, |mode| match mode {
            Mode::Js8 => Some(true),
            Mode::Ft4 => Some(false),
            _ => None,
        })
        .unwrap(),
    );
    assert_eq!(restored.1[0].0, Mode::Js8);
    assert_eq!(restored.0 + restored.1[0].1, 3_578_000);
    assert_eq!(fs::read_to_string(profile).unwrap(), with_cw);
}

#[cfg(unix)]
#[test]
fn rtl_sdr_region_three_band_uses_15m_dials_and_session_visibility() {
    if std::env::var_os("TDIGI_TEST_MODE_PLAN").is_none() {
        return run_with_qualified_js8(
            "rtl_sdr_region_three_band_uses_15m_dials_and_session_visibility",
        );
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("receiver.yaml");
    fs::write(
        &path,
        r#"version: 1
swl: true
station: {iaru_region: 3}
source: {type: soapy, driver: rtlsdr, serial: fixture, rate: 2048000, freq_hz: 21030000, gain: auto}
receive_plan: {kind: band, meters: 15}
working_frequencies: []
"#,
    )
    .unwrap();
    let plan = load_config(&path).unwrap();
    assert_eq!(
        plan.slices
            .iter()
            .map(|s| (s.mode, s.offset_hz))
            .collect::<Vec<_>>(),
        [
            (Mode::Ft8, 44_000),
            (Mode::Ft4, 110_000),
            (Mode::Cw, 29_300),
            (Mode::Js8, 48_000),
            (Mode::Rtty, 55_000),
            (Mode::Psk31, 40_000),
            (Mode::Olivia, 42_000)
        ]
    );
    let mut settings = tdigi_core::settings::Settings::load(&path, false).unwrap();
    settings.decode.hidden_modes = vec![Mode::Js8, Mode::Olivia];
    settings
        .working_frequencies
        .push(tdigi_core::settings::WorkingFrequency {
            region: 3,
            meters: 15,
            mode: Mode::Rtty,
            enabled: true,
            dial_hz: 21_086_500,
        });
    let band = tdigi_core::bands::preset(15).unwrap();
    let plan = settings
        .runtime_on_band(band, &tdigi_core::Cancel::new(), |mode| {
            (mode == Mode::Psk31).then_some(false)
        })
        .unwrap();
    assert_eq!(
        plan.slices
            .iter()
            .map(|s| (s.mode, s.offset_hz))
            .collect::<Vec<_>>(),
        [
            (Mode::Ft8, 44_000),
            (Mode::Ft4, 110_000),
            (Mode::Cw, 29_300),
            (Mode::Rtty, 56_500)
        ]
    );
    settings.working_frequencies[0].enabled = false;
    assert!(
        !settings
            .runtime()
            .unwrap()
            .slices
            .iter()
            .any(|s| s.mode == Mode::Rtty)
    );
}

#[test]
fn band_missing_js8_helpers_preserves_the_override_and_other_decoders() {
    let dir = tempfile::tempdir().unwrap();
    if std::env::var_os("TDIGI_TEST_MODE_PLAN").is_none() {
        return run_with_js8(
            "band_missing_js8_helpers_preserves_the_override_and_other_decoders",
            &dir.path().join("absent"),
        );
    }
    let path = dir.path().join("receiver.yaml");
    let yaml = r#"version: 1
swl: true
source: {type: rtl_tcp, endpoint: "127.0.0.1:1", receiver_profile: tuner, rate: 2048000, freq_hz: 21030000}
receive_plan: {kind: band, meters: 15}
working_frequencies: [{region: 3, meters: 15, mode: JS8Call, dial_hz: 21079000, enabled: true}]
"#;
    fs::write(&path, yaml).unwrap();
    let plan = load_config(&path).unwrap();
    assert!(
        matches!(plan.inactive_slices.as_slice(), [(s, tdigi_core::config::InactiveReason::MissingJs8Helpers)] if s.mode == Mode::Js8 && s.offset_hz == 49_000)
    );
    assert!(plan.slices.iter().any(|s| s.mode == Mode::Rtty));
    assert!(!plan.slices.iter().any(|s| s.mode == Mode::Js8));
    fs::write(
        &path,
        format!("{yaml}decode: {{hidden_modes: [JS8Call]}}\n"),
    )
    .unwrap();
    let err = load_config_with_mode_overrides(&path, |mode| (mode == Mode::Js8).then_some(true))
        .unwrap_err();
    assert!(err.to_string().contains("JS8Call needs"));
}
