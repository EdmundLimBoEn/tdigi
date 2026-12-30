use std::{fs, process::Command};

fn cli() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_tdigi"));
    command.args(["m1", "working-frequencies"]);
    command
}

fn report(command: &mut Command, yaml: &str) -> String {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("private.yaml");
    fs::write(&path, yaml).unwrap();
    let output = command.arg("--config").arg(&path).output().unwrap();
    assert!(output.status.success(), "{output:?}");
    assert!(output.stderr.is_empty(), "{output:?}");
    assert_eq!(fs::read_to_string(path).unwrap(), yaml);
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn requires_a_profile_and_rejects_receive_flags() {
    for args in [
        &[][..],
        &["--config", "profile.yaml", "--disable-mode", "ft8"],
        &["--config", "profile.yaml", "--jt9", "decoder"],
    ] {
        let output = cli().args(args).output().unwrap();
        assert_eq!(output.status.code(), Some(2), "{output:?}");
        assert!(output.stdout.is_empty());
    }
}

#[test]
fn region_and_disabled_overrides_work_without_a_receiver() {
    let table = report(
        &mut cli(),
        "version: 1
swl: true
station: {iaru_region: 2, call: PRIVATE}
decode: {hidden_modes: [FT4]}
working_frequencies:
  - {region: 1, meters: 20, mode: FT8, dial_hz: 14074002, enabled: true}
  - {region: 2, meters: 20, mode: FT8, dial_hz: 14074001, enabled: false}
  - {region: 2, meters: 40, mode: FT4, dial_hz: 7250000, enabled: true}
",
    );
    let lines: Vec<_> = table.lines().collect();
    assert_eq!(
        lines[0],
        "region\tmeters\tmode\tprofile\tdial_hz\tenabled\tvisible\torigin"
    );
    assert_eq!(lines.len(), 54);
    assert!(lines[1..].iter().all(|line| line.starts_with("2\t")));
    assert!(!table.contains("\t60\t") && !table.contains("PRIVATE"));
    let lines: Vec<_> = lines
        .into_iter()
        .filter(|line| line.contains("\tFT") || line.starts_with("region"))
        .collect();
    assert_eq!(lines[1], "2\t160\tFT8\t-\t1840000\ttrue\ttrue\tdefault");
    assert_eq!(lines[3], "2\t80\tFT4\t-\t3575000\ttrue\tfalse\tdefault");
    assert_eq!(lines[5], "2\t40\tFT4\t-\t7250000\ttrue\tfalse\toverride");
    assert_eq!(lines[8], "2\t20\tFT8\t-\t14074001\tfalse\ttrue\toverride");
    assert_eq!(lines[17], "2\t10\tFT4\t-\t28180000\ttrue\tfalse\tdefault");
}

#[test]
fn shared_dials_keep_exact_profiles_and_visibility_in_stable_order() {
    let table = report(
        &mut cli(),
        "version: 1
swl: true
decode: {hidden_modes: [JS8Call, OLIVIA16]}
working_frequencies:
  - {region: 3, meters: 20, mode: JS8Call, dial_hz: 14078000, enabled: true}
  - {region: 3, meters: 20, mode: JS8Fast, dial_hz: 14078000, enabled: false}
  - {region: 3, meters: 20, mode: OLIVIA, dial_hz: 14107000, enabled: true}
  - {region: 3, meters: 20, mode: OLIVIA16, dial_hz: 14107000, enabled: true}
  - {region: 3, meters: 20, mode: RTTY, dial_hz: 14083000, enabled: true}
  - {region: 3, meters: 20, mode: FT8, dial_hz: 14074000, enabled: true}
",
    );
    assert!(table.contains("3\t60\tCW\t-\t5352300\ttrue\ttrue\tdefault\n"));
    let rows: Vec<_> = table
        .lines()
        .filter(|line| line.starts_with("3\t20\t"))
        .collect();
    assert_eq!(
        rows,
        [
            "3\t20\tCW\t-\t14059300\ttrue\ttrue\tdefault",
            "3\t20\tPSK31\t31.25 baud\t14070000\ttrue\ttrue\tdefault",
            "3\t20\tFT8\t-\t14074000\ttrue\ttrue\toverride",
            "3\t20\tJS8Call\tFast\t14078000\tfalse\tfalse\toverride",
            "3\t20\tJS8Call\tNormal\t14078000\ttrue\tfalse\toverride",
            "3\t20\tFT4\t-\t14080000\ttrue\ttrue\tdefault",
            "3\t20\tRTTY\t45.45 baud\t14083000\ttrue\ttrue\toverride",
            "3\t20\tOlivia\t16/500\t14107000\ttrue\tfalse\toverride",
            "3\t20\tOlivia\t8/500\t14107000\ttrue\ttrue\toverride",
        ]
    );
}

#[test]
fn malformed_profiles_fail_without_partial_output_or_private_data() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("private.yaml");
    let reject = || {
        let output = cli().arg("--config").arg(&path).output().unwrap();
        assert!(!output.status.success());
        assert!(output.stdout.is_empty(), "{output:?}");
        assert_eq!(
            String::from_utf8(output.stderr).unwrap(),
            "tdigi: Could not read or validate the desktop profile. Check --config.\n"
        );
    };
    reject();
    for yaml in [
        include_str!("../../../examples/m1-file.yaml"),
        "swl: true",
        "version: 1",
        "version: 2\nswl: true",
        "version: '1'\nswl: true",
        "version: 1\nswl: 'true'",
        "version: 1\nswl: false",
        "version: 1\nswl: true\nstation: {iaru_region: 4}",
        "version: 1\nswl: true\nstation: {grid: PRIVATE}",
        "version: 1\nswl: true\nreceive_plan: {kind: band, meters: 20}",
        "version: 1\nswl: true\nsource: {type: web_sdr, url: PRIVATE, rate: 12000, freq_hz: 14078000}",
        "version: 1\nswl: true\nworking_frequencies: [{mode: PRIVATE}]",
        "version: 1\nswl: true\nworking_frequencies:
  - {region: 3, meters: 20, mode: FT8, dial_hz: 14074000}",
        "version: 1\nswl: true\nworking_frequencies:
  - {region: 3, meters: 20, mode: FT8, dial_hz: 14074000, enabled: true}
  - {region: 1, meters: 40, mode: FT4, dial_hz: 7250000, enabled: false}",
        "version: 1\nswl: true\nworking_frequencies:
  - {region: 2, meters: 20, mode: FT8, dial_hz: 14074000, enabled: true}
  - {region: 2, meters: 20, mode: FT8, dial_hz: 14074001, enabled: false}",
    ] {
        fs::write(&path, yaml).unwrap();
        reject();
    }
}

#[cfg(unix)]
#[test]
fn kiwi_js8_focus_never_runs_helpers() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().unwrap();
    let marker = dir.path().join("probed");
    let mut command = cli();
    command.env("PROBED", &marker).env("PATH", dir.path());
    for (name, var) in [
        ("js8", "TDIGI_JS8"),
        ("tdigi-js8-text", "TDIGI_JS8_TEXT"),
        ("jt9", "TDIGI_JT9"),
    ] {
        let helper = dir.path().join(name);
        // Other tests may fork while we prepare a helper. Keep its writer in one child.
        let written = Command::new("/bin/sh")
            .args(["-c", r#"printf '%s' "$2" > "$1""#, "script"])
            .arg(&helper)
            .arg("#!/bin/sh\n: > \"$PROBED\"\nexit 1\n")
            .status()
            .unwrap();
        assert!(written.success());
        fs::set_permissions(&helper, fs::Permissions::from_mode(0o700)).unwrap();
        command.env(var, helper);
    }
    let table = report(
        &mut command,
        "version: 1
swl: true
source: {type: web_sdr, url: 'private.invalid:8073', rate: 12000, freq_hz: 14078000, opted_in: true}
receive_plan: {kind: kiwi, meters: 20, focus: JS8Call}
working_frequencies:
  - {region: 3, meters: 20, mode: JS8Call, dial_hz: 14078001, enabled: true}
",
    );
    assert!(!marker.exists());
    assert!(!table.contains("private"));
    assert!(table.contains("3\t20\tJS8Call\tNormal\t14078001\ttrue\ttrue\toverride\n"));
    assert!(table.contains("3\t80\tFT4\t-\t3568000\ttrue\ttrue\tdefault\n"));
}
