use std::{
    fs,
    io::ErrorKind,
    net::TcpListener,
    process::{Command, Output, Stdio},
    thread,
    time::{Duration, Instant},
};

fn preview(command: &str) -> Command {
    let mut cli = Command::new(env!("CARGO_BIN_EXE_tdigi"));
    cli.args(["m1", command, "--show-plan"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    cli
}

#[track_caller]
fn run_preview(cli: &mut Command) -> Output {
    // A regression that starts a multi-Kiwi session would retry indefinitely.
    let mut child = cli.spawn().unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while child.try_wait().unwrap().is_none() {
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("preview did not exit");
        }
        thread::sleep(Duration::from_millis(10));
    }
    child.wait_with_output().unwrap()
}

#[track_caller]
fn assert_plan(cli: &mut Command, expected: &str) {
    let output = run_preview(cli);
    assert!(output.status.success(), "{output:?}");
    assert!(output.stderr.is_empty(), "{output:?}");
    assert_eq!(String::from_utf8(output.stdout).unwrap(), expected);
}

#[track_caller]
fn rejected(cli: &mut Command) -> String {
    let output = run_preview(cli);
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    assert!(output.stdout.is_empty(), "{output:?}");
    String::from_utf8(output.stderr).unwrap()
}

fn replay() -> Command {
    let mut cli = preview("replay");
    cli.args([
        "--iq=missing.cf32",
        "--format=cf32le",
        "--rate=240000",
        "--start-utc=2026-12-04T12:00:00Z",
        "--jt9=missing-jt9",
    ]);
    cli
}

#[test]
fn replay_needs_neither_the_recording_nor_the_decoder() {
    let dir = tempfile::tempdir().unwrap();
    assert_plan(
        replay()
            .current_dir(dir.path())
            .args(["--center", "14076500", "--offset", "-2500"]),
        "rate=240000 Hz center=14076500 Hz\n  \"ft8\" FT8 offset=-2500 Hz dial=14074000 Hz depth=normal\n",
    );
}

#[test]
fn replay_honors_direct_mode_and_family_exclusions() {
    let direct = || {
        let mut cli = replay();
        cli.args(["--center=14076500", "--offset=-2500", "--mode=Olivia16"]);
        cli
    };
    assert_plan(
        &mut direct(),
        "rate=240000 Hz center=14076500 Hz\n  \"olivia16\" Olivia (16/500) offset=-2500 Hz dial=14074000 Hz\n",
    );
    assert!(rejected(direct().arg("--disable-mode=olivia")).contains("No enabled"));
}

#[test]
fn replay_profile_prints_only_enabled_slices() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../examples/m3-ft8-ft4-file.yaml"
    );
    assert_plan(
        preview("replay").args(["--config", path, "--disable-mode", "ft4"]),
        "rate=240000 Hz center=14050000 Hz\n  \"ft8\" FT8 offset=+24000 Hz dial=14074000 Hz depth=normal\n",
    );
    assert_plan(
        preview("replay").args(["--config", path, "--disable-mode", "ft8", "--offset=-2500"]),
        "rate=240000 Hz center=14050000 Hz\n  \"ft4\" FT4 offset=-2500 Hz dial=14047500 Hz depth=normal\n",
    );
}

#[test]
fn usb_audio_previews_apply_the_selected_mode_and_channel_rules() {
    let usb = || {
        let mut cli = preview("live");
        cli.args([
            "--source=usb_audio",
            "--device=missing-input",
            "--center=7074000",
        ]);
        cli
    };
    assert_plan(
        &mut usb(),
        "rate=48000 Hz center=7074000 Hz\n  \"ft8\" FT8 offset=+0 Hz dial=7074000 Hz depth=normal\n",
    );
    assert_plan(
        usb().args([
            "--channel=iq",
            "--iq-swap",
            "--offset=-2500",
            "--mode=JS8Fast",
        ]),
        "rate=48000 Hz center=7074000 Hz\n  \"js8fast\" JS8Call (Fast) offset=-2500 Hz dial=7071500 Hz\n",
    );
    assert!(rejected(usb().args(["--channel=left", "--offset=200"])).contains("zero offset"));
    assert!(rejected(usb().arg("--iq-swap")).contains("Swap requires"));
}

#[test]
fn cat_previews_never_query_rigctld_or_print_the_placeholder_dial() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let address = listener.local_addr().unwrap();
    assert_plan(
        preview("live").args([
            "--source=usb_audio",
            "--device=missing-input",
            &format!("--rigctld={address}"),
        ]),
        "rate=48000 Hz center=rigctld sideband=rigctld\n  \"ft8\" FT8 offset=+0 Hz dial=unknown depth=normal\n",
    );
    for (cat, args) in [
        (
            "flrig",
            vec![
                "--source=usb_audio".to_owned(),
                format!("--flrig={address}"),
            ],
        ),
        ("native", vec!["--radio=xiegu-g90".to_owned()]),
        (
            "native",
            vec![
                "--radio=xiegu-g90".to_owned(),
                "--device=codec".into(),
                "--cat-port=COM7".into(),
            ],
        ),
        (
            "native",
            vec![
                "--source=usb_audio".to_owned(),
                "--radio=ic705".into(),
                "--cat-port=missing-port".into(),
            ],
        ),
        (
            "tci",
            vec!["--source=tci".to_owned(), format!("--endpoint={address}")],
        ),
    ] {
        assert_plan(
            preview("live").args(args),
            &format!(
                "rate=48000 Hz center={cat} sideband={cat}\n  \"ft8\" FT8 offset=+0 Hz dial=unknown depth=normal\n"
            ),
        );
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("private.yaml");
    let profile = include_str!("../../../examples/usb-audio-iq.yaml")
        .replace(
            "# rigctld: \"127.0.0.1:4532\"",
            &format!("rigctld: \"{address}\""),
        )
        .replace("offset_hz: 0", "offset_hz: -2500")
        .replace("device: default", "device: missing-input");
    fs::write(&path, profile).unwrap();
    assert_plan(
        preview("live").arg("--config").arg(&path),
        "rate=48000 Hz center=rigctld sideband=rigctld\n  \"ft8\" FT8 offset=-2500 Hz dial=unknown depth=normal\n",
    );
    assert_eq!(listener.accept().unwrap_err().kind(), ErrorKind::WouldBlock);
}

#[test]
fn soapy_preview_reports_the_request_without_probing_the_driver() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("radio.yaml");
    fs::write(
        &path,
        r#"swl: true
source:
  type: soapy
  driver: missing-driver
  serial: private
  rate: 240000
  freq_hz: 14050000
  gain: auto
slices: [{name: ft4, mode: FT4, decoder: jt9, offset_hz: 30000}]
"#,
    )
    .unwrap();
    assert_plan(
        preview("live").arg("--config").arg(&path),
        "planned_rate=240000 Hz center=14050000 Hz\n  \"ft4\" FT4 offset=+30000 Hz dial=14080000 Hz depth=normal\n",
    );
}

#[test]
fn live_shows_the_rf_dial_without_connecting_to_rtl_tcp() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    assert_plan(
        preview("live").args([
            "--source=rtl_tcp",
            &format!("--endpoint={}", listener.local_addr().unwrap()),
            "--profile=converter",
            "--converter-offset-mhz=125",
            "--rate=2048000",
            "--center=14050000",
            "--offset=24000",
            "--dx-info",
            "--own-grid=FN42",
        ]),
        "rtl_tcp tune=139050000 Hz bias_tee=false\nrate=2048000 Hz center=14050000 Hz\n  \"ft8\" FT8 offset=+24000 Hz dial=14074000 Hz depth=normal\n",
    );
    assert_eq!(listener.accept().unwrap_err().kind(), ErrorKind::WouldBlock);
}

#[test]
fn rtl_preview_shows_the_requested_tuning_and_power_without_sending_either() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("private.yaml");
    let address = listener.local_addr().unwrap();
    let legacy = include_str!("../../../examples/m1-rtl-tcp.yaml")
        .replace("127.0.0.1:1234", &address.to_string())
        .replace("bias_tee: false", "bias_tee: true");
    let versioned = format!(
        "version: 1\n{}",
        legacy.replace("slices: [", "receive_plan:\n  kind: explicit\n  slices: [")
    );
    let powered = "Live reception will request DC power on the antenna input. This preview sends no commands.\n";
    let slices = "rate=2048000 Hz center=14050000 Hz\n  \"ft8\" FT8 offset=+24000 Hz dial=14074000 Hz depth=normal\n";
    for yaml in [legacy, versioned] {
        fs::write(&path, yaml).unwrap();
        assert_plan(
            preview("live").arg("--config").arg(&path),
            &format!("rtl_tcp tune=14050000 Hz bias_tee=true\n{powered}{slices}"),
        );
    }
    assert_plan(
        preview("live").args([
            "--source=rtl_tcp",
            &format!("--endpoint={address}"),
            "--profile=converter",
            "--converter-offset-mhz=100",
            "--rate=2048000",
            "--center=14050000",
            "--offset=24000",
            "--bias-tee",
        ]),
        &format!("rtl_tcp tune=114050000 Hz bias_tee=true\n{powered}{slices}"),
    );
    assert_eq!(listener.accept().unwrap_err().kind(), ErrorKind::WouldBlock);
}

#[test]
fn kiwi_filters_all_channels_before_numbering_and_computing_dials() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let address = listener.local_addr().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("private.yaml");
    let profile = format!(
        r#"version: 1
swl: true
station: {{call: K1ABC, grid: FN42}}
decode: {{depth: deep, hidden_modes: [CW]}}
source:
  type: web_sdr
  url: "ws://{address}/first?token=secret"
  callsign: K1ABC
  rate: 24000
  freq_hz: 14078500
  opted_in: true
  allow_shared_receiver: true
  extra_slices:
    - url: "ws://{address}/second"
      center_hz: 14030000
      slices: [{{name: hidden, mode: CW, decoder: cw, offset_hz: 0}}]
    - url: "ws://{address}/third"
      center_hz: 7050000
      slices:
        - {{name: other, mode: FT4, decoder: jt9, offset_hz: -2500}}
        - {{name: skip, mode: OLIVIA16, decoder: olivia, offset_hz: 0}}
receive_plan:
  kind: explicit
  slices:
    - {{name: main, mode: FT8, decoder: jt9, offset_hz: -4500}}
    - {{name: hidden, mode: CW, decoder: cw, offset_hz: 0}}
    - {{name: skip, mode: OLIVIA, decoder: olivia, offset_hz: 0}}
"#
    );
    fs::write(&path, &profile).unwrap();
    let command = || {
        let mut cli = preview("live");
        cli.arg("--config")
            .arg(&path)
            .args(["--disable-mode", "olivia"]);
        cli
    };
    assert_plan(
        &mut command(),
        concat!(
            "planned_rate=24000 Hz center=14078500 Hz\n",
            "  \"kiwi1-main\" FT8 offset=-4500 Hz dial=14074000 Hz depth=deep\n",
            "planned_rate=12000 Hz center=7050000 Hz\n",
            "  \"kiwi2-other\" FT4 offset=-2500 Hz dial=7047500 Hz depth=deep\n",
        ),
    );
    assert_plan(
        command().args(["--disable-mode", "ft4"]),
        "planned_rate=24000 Hz center=14078500 Hz\n  \"main\" FT8 offset=-4500 Hz dial=14074000 Hz depth=deep\n",
    );
    assert!(rejected(command().args(["--disable-mode", "ft8"])).contains("No enabled"));
    // Removing the last extra receiver leaves a 24 kHz primary. The same
    // positive offset exceeds the passband when either receiver uses 12 kHz.
    fs::write(&path, profile.replace("-4500", "4000")).unwrap();
    assert_plan(
        command().args(["--disable-mode", "ft4"]),
        "planned_rate=24000 Hz center=14078500 Hz\n  \"main\" FT8 offset=+4000 Hz dial=14082500 Hz depth=deep\n",
    );
    fs::write(
        &path,
        profile
            .replace("rate: 24000", "rate: 12000")
            .replace("-4500", "4000"),
    )
    .unwrap();
    assert!(rejected(&mut command()).contains("--config"));
    fs::write(&path, profile.replace("-4500", "12001")).unwrap();
    assert!(rejected(&mut command()).contains("--config"));
    fs::write(&path, profile.replace("-2500", "4000")).unwrap();
    assert!(rejected(&mut command()).contains("--config"));
    fs::write(
        &path,
        profile.replace(
            "allow_shared_receiver: true",
            "allow_shared_receiver: false",
        ),
    )
    .unwrap();
    let error = rejected(&mut command());
    assert!(
        error.contains("--config")
            && !error.contains("secret")
            && !error.contains(&address.to_string())
    );
    assert_eq!(listener.accept().unwrap_err().kind(), ErrorKind::WouldBlock);
}

#[test]
fn explicit_profiles_keep_mode_variants_and_escape_control_characters() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("radio.yaml");
    fs::write(
        &path,
        r#"swl: true
source:
  type: ic7760
  port: missing-port
  virtual_port: a
  baud: 19200
  address: 178
  ptt_method: cat
  audio_device: missing-input
  audio_channel: 0
  receiver: main
  rate: 48000
  freq_hz: 14078000
slices:
  - {name: "A\nB\t\u001b[31m", mode: JS8Fast, decoder: js8call, offset_hz: 0}
  - {name: chat, mode: OLIVIA16, decoder: olivia, offset_hz: 0}
"#,
    )
    .unwrap();
    assert_plan(
        preview("live").arg("--config").arg(&path),
        concat!(
            "rate=48000 Hz center=14078000 Hz\n",
            "  \"A\\nB\\t\\u{1b}[31m\" JS8Call (Fast) offset=+0 Hz dial=14078000 Hz\n",
            "  \"chat\" Olivia (16/500) offset=+0 Hz dial=14078000 Hz\n",
        ),
    );
    let dual = fs::read_to_string(&path).unwrap().replace(
        "  receiver: main",
        "  receiver: main\n  secondary: {receiver: sub, audio_channel: 1, freq_hz: 7074000}",
    );
    fs::write(&path, dual).unwrap();
    let error = rejected(preview("live").arg("--config").arg(&path));
    assert!(error.contains("Dual Watch"), "{error}");
    assert!(!error.contains("missing-port") && !error.contains("missing-input"));
}

#[test]
fn preview_uses_the_session_band_and_mode_overrides_without_connecting() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let profile = format!(
        r#"version: 1
swl: true
decode: {{hidden_modes: [FT4, JS8Call]}}
source: {{type: web_sdr, url: "ws://{}", rate: 12000, freq_hz: 14074000, opted_in: true}}
receive_plan: {{kind: kiwi, meters: 20, focus: FT8}}
"#,
        listener.local_addr().unwrap()
    );
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("private.yaml");
    fs::write(&path, &profile).unwrap();
    assert_plan(
        preview("live").arg("--config").arg(&path).args([
            "--band",
            "40",
            "--enable-mode",
            "ft4",
            "--disable-mode",
            "ft8",
        ]),
        "planned_rate=12000 Hz center=7049000 Hz\n  \"ft4\" FT4 offset=-1500 Hz dial=7047500 Hz depth=normal\n",
    );
    assert_eq!(fs::read_to_string(&path).unwrap(), profile);
    assert_eq!(listener.accept().unwrap_err().kind(), ErrorKind::WouldBlock);
}

#[test]
fn preview_cannot_be_combined_with_serial_port_discovery() {
    let output = run_preview(preview("live").arg("--list-serial-ports"));
    assert_eq!(output.status.code(), Some(2), "{output:?}");
    assert!(output.stdout.is_empty());
    let error = String::from_utf8(output.stderr).unwrap();
    assert!(
        error.contains("cannot be used with") && error.contains("--list-serial-ports"),
        "{error}"
    );
}

#[test]
fn invalid_plans_fail_before_any_output() {
    for (center, offset, reason) in [
        ("14050000", "120000", "Nyquist"),
        ("9223372036854775807", "1", "dial"),
        ("100", "-101", "dial"),
    ] {
        assert!(rejected(replay().args(["--center", center, "--offset", offset])).contains(reason));
    }
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/m1-file.yaml");
    assert!(rejected(preview("live").args(["--config", path])).contains("source type"));
    assert!(
        rejected(preview("replay").args(["--config", path, "--rate=12000"]))
            .contains("cannot be combined")
    );
}

#[test]
fn invalid_profile_diagnostics_omit_paths_and_yaml_content() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("private.yaml");
    fs::write(
        &path,
        "swl: true\nsource: {type: file, password: secret, url: 'ws://private'}\n",
    )
    .unwrap();
    for invalid in [dir.path(), path.as_path()] {
        let error = rejected(preview("replay").arg("--config").arg(invalid));
        assert!(error.contains("--config"), "{error}");
        assert!(
            !error.contains(invalid.to_string_lossy().as_ref()),
            "{error}"
        );
        assert!(
            !error.contains("secret") && !error.contains("private"),
            "{error}"
        );
    }
}

#[cfg(target_os = "linux")]
#[test]
fn stdout_errors_fail_without_a_panic() {
    let full = fs::OpenOptions::new()
        .write(true)
        .open("/dev/full")
        .unwrap();
    let error = rejected(
        replay()
            .args(["--center", "14050000", "--offset", "24000"])
            .stdout(full),
    );
    assert!(error.starts_with("tdigi: "), "{error}");
}

#[test]
fn g90_rejects_partial_overrides_stereo_and_wrong_baud_before_opening_devices() {
    for (flag, error) in [
        ("--device=codec", "both --cat-port and --device"),
        ("--cat-port=COM4", "both --cat-port and --device"),
        ("--channel=iq", "mono audio"),
        ("--channel=left", "mono audio"),
        ("--baud=9600", "baud rate"),
    ] {
        let message = rejected(preview("live").args(["--radio=xiegu-g90", flag]));
        assert!(message.contains(error), "{message}");
    }
}

#[test]
fn ic7760_iq_plan_follows_main_without_opening_usb() {
    assert_plan(
        preview("live").args(["--source", "ic7760-iq", "--offset=-2500"]),
        "rate=1920000 Hz center=ic7760-main\n  \"ft8\" FT8 offset=-2500 Hz dial=unknown depth=normal\n",
    );
    for option in [
        "--center=14074000",
        "--rate=48000",
        "--device=default",
        "--gain=auto",
    ] {
        assert!(
            rejected(preview("live").args(["--source", "ic7760-iq", option]))
                .contains("follows Main")
        );
    }
}

#[test]
fn cw_engine_overrides_are_per_slice_and_session_only() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("cw.yaml");
    let profile = include_str!("../../../examples/m1-rtl-tcp.yaml").replace(
        "slices: [{name: ft8, mode: FT8, offset_hz: 24000, decoder: jt9}]",
        "slices:
  - {name: near, mode: CW, decoder: cw, offset_hz: 0}
  - {name: far, mode: CW, decoder: vail, offset_hz: 8000}",
    );
    fs::write(&path, &profile).unwrap();
    let run = |args: &[&str]| run_preview(preview("live").arg("--config").arg(&path).args(args));
    for (args, chosen) in [
        (&[][..], "far"),
        (
            &["--cw-decoder=near=vail", "--cw-decoder=far=native"],
            "near",
        ),
    ] {
        let output = run(args);
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let plan = String::from_utf8(output.stdout).unwrap();
        assert_eq!(plan.matches("decoder=vail").count(), 1);
        assert!(
            plan.lines()
                .any(|line| line.contains(chosen) && line.ends_with("decoder=vail"))
        );
    }
    assert!(!run(&["--cw-decoder=missing=vail"]).status.success());
    assert_eq!(fs::read_to_string(path).unwrap(), profile);
}
