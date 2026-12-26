use std::{net::TcpListener, process::Command};

fn live() -> Command {
    let mut cli = Command::new(env!("CARGO_BIN_EXE_tdigi"));
    cli.args(["m1", "live"]);
    cli
}

#[test]
fn lists_default_dials_offline() {
    let output = live().arg("--list-bands").output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.stderr.is_empty());
    let output = String::from_utf8(output.stdout).unwrap();
    let rows = output.lines().collect::<Vec<_>>();
    assert!(rows.contains(&"20\t14050000\tFT8\t14074000"));
    assert!(rows.contains(&"20\t14050000\tCW\t14059300"));
    assert!(rows.contains(&"40\t7010000\tFT4\t7047500"));
    assert!(
        !rows
            .iter()
            .any(|row| row.starts_with("160\t") && row.contains("FT4"))
    );
}

#[test]
fn rejects_ambiguous_tuning_and_replay_sources_before_opening() {
    for flags in [
        &["--band", "20", "--center", "14050000"][..],
        &["--band", "20", "--offset", "24000"],
        &["--band", "12", "--list-bands"],
        &["--band", "999"],
    ] {
        let output = live().args(flags).output().unwrap();
        assert_eq!(output.status.code(), Some(2), "{flags:?}");
        assert!(output.stdout.is_empty());
    }
    let file = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(file.path(), include_str!("../../../examples/m1-file.yaml")).unwrap();
    let output = live()
        .args(["--band", "20", "--config"])
        .arg(file.path())
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("Band presets require a live source"));
}

fn rtl_tuning(server: TcpListener, command: &mut Command) -> (u32, u32, String) {
    use std::{
        io::{Read, Write},
        thread,
        time::{Duration, Instant},
    };
    let peer = thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(10);
        server.set_nonblocking(true).unwrap();
        let mut peer = loop {
            match server.accept() {
                Ok((socket, _)) => break socket,
                Err(e)
                    if e.kind() == std::io::ErrorKind::WouldBlock && Instant::now() < deadline =>
                {
                    thread::sleep(Duration::from_millis(5));
                }
                Err(e) => panic!("{e}"),
            }
        };
        peer.set_nonblocking(false).unwrap();
        peer.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        peer.write_all(b"RTL0\0\0\0\0\0\0\0\0").unwrap();
        let mut commands = [0; 30];
        peer.read_exact(&mut commands).unwrap();
        peer.shutdown(std::net::Shutdown::Write).unwrap();
        commands
    });
    let output = command.output().unwrap();
    let stderr = String::from_utf8(output.stderr).unwrap();
    let commands = peer.join().unwrap();
    assert_eq!(commands[5], 2);
    assert_eq!(commands[10], 1);
    assert!(
        !output.status.success() && stderr.contains("startup IQ"),
        "{stderr}"
    );
    let rate = u32::from_be_bytes(commands[6..10].try_into().unwrap());
    let center = u32::from_be_bytes(commands[11..15].try_into().unwrap());
    (rate, center, stderr)
}

#[test]
fn direct_tuning_needs_all_three_values_but_a_preset_supplies_them() {
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = server.local_addr().unwrap().to_string();
    let receiver = || {
        let mut cmd = live();
        cmd.args([
            "--source",
            "rtl_tcp",
            "--endpoint",
            &address,
            "--profile",
            "tuner",
        ]);
        cmd
    };
    server.set_nonblocking(true).unwrap();
    let tuning = [
        ("--rate", "2048000"),
        ("--center", "14050000"),
        ("--offset", "24000"),
    ];
    for (missing, _) in tuning {
        let mut command = receiver();
        for (flag, value) in tuning {
            if flag != missing {
                command.args([flag, value]);
            }
        }
        let output = command.output().unwrap();
        assert!(!output.status.success());
        assert!(String::from_utf8_lossy(&output.stderr).contains(&format!("missing {missing}")));
        assert_eq!(
            server.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
    }
    let (rate, center, _) = rtl_tuning(server, receiver().args(["--band", "40"]));
    assert_eq!((rate, center), (2_048_000, 7_010_000));
}

#[test]
fn live_band_honors_the_saved_region_and_override_without_writing() {
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = server.local_addr().unwrap();
    let settings = format!(
        r#"version: 1
swl: true
station: {{iaru_region: 2}}
source: {{type: rtl_tcp, endpoint: "{address}", receiver_profile: tuner, rate: 240000, freq_hz: 14050000}}
receive_plan: {{kind: band, meters: 20}}
working_frequencies:
  - {{region: 2, meters: 80, mode: FT8, dial_hz: 3574000, enabled: true}}
"#
    );
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("radio.yaml");
    std::fs::write(&path, &settings).unwrap();
    let (rate, center, stderr) =
        rtl_tuning(server, live().args(["--band", "80", "--config"]).arg(&path));
    assert_eq!((rate, center), (240_000, 3_530_000));
    assert!(stderr.contains("ft8 FT8 offset=+44000 Hz"), "{stderr}");
    assert!(stderr.contains("ft4 FT4 offset=+45000 Hz"), "{stderr}");
    assert!(!stderr.contains(" CW "), "{stderr}");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), settings);
}
