use std::{
    fmt::Write,
    fs,
    path::Path,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

const CTY: [&str; 5] = ["--dx-info", "--cty-dat", "cty.dat", "--cty-csv", "cty.csv"];

fn country_pair(entities: u16) -> (String, String) {
    let mut dat = String::from(
        "Test Reef: 14: 27: EU: 0: 0: 0: QX:\n QX,=K1ABC;\n\
         Local Islands: 5: 8: NA: 42.5: 71: 0: K:\n K,W;\n",
    );
    let mut csv = String::from("QX,Test Reef,1\nK,Local Islands,2\n");
    for n in 3..=entities {
        writeln!(dat, "Entity {n}: 14: 27: EU: 0: 0: 0: Z{n}:\n Z{n};").unwrap();
        writeln!(csv, "Z{n},Entity {n},{n}").unwrap();
    }
    (dat, csv)
}

#[test]
fn cty_options_require_both_files_and_dx_info() {
    for mode in ["replay", "live"] {
        let help = Command::new(env!("CARGO_BIN_EXE_tdigi"))
            .args(["m1", mode, "--help"])
            .output()
            .unwrap();
        assert!(help.status.success());
        let help = String::from_utf8(help.stdout).unwrap();
        assert!(
            help.contains("--cty-dat <FILE>") && help.contains("--cty-csv <FILE>"),
            "{help}"
        );
        for (args, missing) in [
            (&CTY[..3], "--cty-csv"),
            (&["--dx-info", "--cty-csv", "cty.csv"][..], "--cty-dat"),
            (&CTY[1..], "--dx-info"),
        ] {
            let output = Command::new(env!("CARGO_BIN_EXE_tdigi"))
                .args(["m1", mode])
                .args(args)
                .output()
                .unwrap();
            let error = String::from_utf8_lossy(&output.stderr);
            assert_eq!(output.status.code(), Some(2), "{error}");
            assert!(error.contains(missing), "{error}");
            assert!(output.stdout.is_empty());
        }
    }
}

#[test]
fn cty_reads_bom_and_crlf_from_local_unicode_paths() {
    let root = tempfile::tempdir().unwrap();
    let dat_path = root.path().join("Île du test.dat");
    let csv_path = root.path().join("Île du test.csv");
    let (dat, csv) = country_pair(300);
    fs::write(&dat_path, format!("\u{feff}{}", dat.replace('\n', "\r\n"))).unwrap();
    fs::write(&csv_path, format!("\u{feff}{}", csv.replace('\n', "\r\n"))).unwrap();
    let table = tdigi_core::dxcc::CountryFile::load_big_cty(&dat_path, &csv_path).unwrap();
    let reef = table.lookup("K1ABC").unwrap();
    assert_eq!(reef.name, "Test Reef");
    assert_eq!(reef.dxcc_code, Some(1));
    assert_eq!(table.lookup("W9XYZ").unwrap().name, "Local Islands");
}

#[test]
fn cty_import_bounds_record_headers_but_allows_long_alias_lists() {
    let (dat, csv) = country_pair(300);
    let aliases = (0..512).map(|n| format!("Z{n}X,")).collect::<String>();
    let dat = dat.replace(" QX,=", &format!(" {aliases}QX,="));
    let header_len = dat.lines().next().unwrap().len();
    for extra in [0, 1] {
        let long = dat.replacen(
            "Reef",
            &format!("Reef{}", "x".repeat(512 + extra - header_len)),
            1,
        );
        let result = tdigi_core::dxcc::CountryFile::parse_big_cty(&long, &csv);
        if extra == 0 {
            assert_eq!(
                result.unwrap().lookup("Z511X1A").unwrap().dxcc_code,
                Some(1)
            );
        } else {
            assert!(result.is_err());
        }
    }
}

#[cfg(unix)]
#[test]
fn cty_replay_uses_one_local_table_for_exact_and_prefix_matches() {
    use std::os::unix::fs::PermissionsExt;
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let (dat, csv) = country_pair(300);
    fs::write(dir.join("cty.dat"), dat).unwrap();
    fs::write(dir.join("cty.csv"), csv).unwrap();
    fs::File::create(dir.join("slot.iq"))
        .unwrap()
        .set_len(15 * 12_000 * 4)
        .unwrap();
    let jt9 = dir.join("jt9");
    let script = r#"#!/bin/sh
printf 'changed' > "$TEST_CTY_DAT" || exit 1
echo '120000  23  0.0 1200 ~  CQ K1ABC FN42'
echo '120000 -12 -0.2 2200 ~  K1ABC W9XYZ -12'
echo '<DecodeFinished> 0 2 0'
"#;
    // A parallel fork must not inherit a writable handle to this executable.
    assert!(
        Command::new("/bin/sh")
            .args(["-c", r#"printf '%s' "$2" > "$1""#, "test-decoder"])
            .arg(&jt9)
            .arg(script)
            .status()
            .unwrap()
            .success()
    );
    fs::set_permissions(&jt9, fs::Permissions::from_mode(0o700)).unwrap();
    let replay = |flags: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_tdigi"))
            .current_dir(dir)
            .args([
                "m1",
                "replay",
                "--iq",
                "slot.iq",
                "--format",
                "s16le",
                "--rate",
                "12000",
                "--center",
                "14074000",
                "--offset",
                "0",
                "--start-utc",
                "2026-12-04T12:00:00Z",
                "--own-grid",
                "FN42",
                "--jt9",
            ])
            .arg(&jt9)
            .args(flags)
            .env("TEST_CTY_DAT", dir.join("cty.dat"))
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    };
    let local = replay(&CTY);
    assert_eq!(local.lines().count(), 2, "{local}");
    assert!(
        local.contains(
            "call=K1ABC dxcc=Test_Reef prefix=QX distance_km=0 bearing_deg= approx=false"
        ),
        "{local}"
    );
    assert!(
        local.contains(
            "call=W9XYZ dxcc=Local_Islands prefix=K distance_km=0 bearing_deg= approx=true"
        ),
        "{local}"
    );
    fs::write(dir.join("cty.dat"), country_pair(300).0).unwrap();
    fs::write(
        dir.join("log.adi"),
        "<CALL:5>K1ABC<QSO_DATE:8>20261209<TIME_ON:4>1200<BAND:3>20m<MODE:3>FT8<QSL_RCVD:1>Y<EOR>",
    )
    .unwrap();
    let mut flags = CTY.to_vec();
    flags.extend(["--awards-adif", "log.adi"]);
    let annotated = replay(&flags);
    for (sender, status) in [("K1ABC", "confirmed"), ("W9XYZ", "new_entity")] {
        let line = annotated
            .lines()
            .find(|line| line.contains(&format!("call={sender} ")))
            .unwrap();
        assert!(line.ends_with(&format!(" award={status}")), "{line}");
    }
    let bundled = replay(&["--dx-info"]);
    assert!(
        bundled.contains("call=K1ABC dxcc=United_States prefix=K "),
        "{bundled}"
    );
    let plain = replay(&[]);
    assert_eq!(plain.lines().count(), 2, "{plain}");
    for message in ["CQ K1ABC FN42", "K1ABC W9XYZ -12"] {
        assert!(plain.lines().any(|line| line.ends_with(message)), "{plain}");
    }
}

fn reject_before_start(dir: &Path, mode: &str, expected: &str) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_tdigi"))
        .current_dir(dir)
        .args(["m1", mode, "--config", "rx.yaml"])
        .args(CTY)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while child.try_wait().unwrap().is_none() {
        if Instant::now() >= deadline {
            let _ = child.kill();
            child.wait().unwrap();
            panic!("CLI blocked while validating Big CTY files");
        }
        thread::sleep(Duration::from_millis(10));
    }
    let output = child.wait_with_output().unwrap();
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success() && output.stdout.is_empty());
    assert_eq!(error.lines().count(), 1, "{error}");
    assert!(error.contains(expected), "{error}");
}

#[test]
fn cty_invalid_files_stop_replay_before_opening_iq() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    fs::write(
        dir.join("rx.yaml"),
        include_str!("../../../examples/m1-file.yaml"),
    )
    .unwrap();
    let (dat, csv) = country_pair(300);
    let dat_path = dir.join("cty.dat");
    let csv_path = dir.join("cty.csv");
    fs::write(&dat_path, &dat).unwrap();
    reject_before_start(dir, "replay", "Cannot read Big CTY CSV file");
    fs::write(&csv_path, [0xff]).unwrap();
    reject_before_start(dir, "replay", "Cannot read Big CTY CSV file");
    fs::write(&csv_path, csv.replacen("QX,", "ZZ,", 1)).unwrap();
    reject_before_start(dir, "replay", "CTY files do not match");
    fs::write(&csv_path, &csv).unwrap();
    fs::write(&dat_path, country_pair(299).0).unwrap();
    reject_before_start(dir, "replay", "at least 300 entities");
    fs::write(&dat_path, "bad header\n").unwrap();
    reject_before_start(dir, "replay", "invalid CTY entity header");
    for (path, contents) in [(dat_path, dat), (csv_path, csv)] {
        fs::File::create(&path).unwrap().set_len(5_000_001).unwrap();
        reject_before_start(dir, "replay", "exceeds 5,000,000 bytes");
        fs::write(path, contents).unwrap();
    }
}

#[test]
fn cty_rejects_special_files_before_multi_kiwi_startup() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    fs::write(
        dir.join("rx.yaml"),
        r#"swl: true
source:
  type: web_sdr
  url: http://127.0.0.1:8073
  rate: 12000
  freq_hz: 14074000
  opted_in: true
  extra_slices:
    - url: http://127.0.0.2:8073
      center_hz: 14080000
      slices: [{name: ft4, mode: FT4, offset_hz: 0, decoder: jt9}]
slices: [{name: ft8, mode: FT8, offset_hz: 0, decoder: jt9}]
"#,
    )
    .unwrap();
    let config = tdigi_core::config::load_config(&dir.join("rx.yaml")).unwrap();
    tdigi_core::config::validate(&config, true).unwrap();
    fs::create_dir(dir.join("cty.dat")).unwrap();
    reject_before_start(dir, "live", "not a regular file");
    #[cfg(unix)]
    {
        fs::remove_dir(dir.join("cty.dat")).unwrap();
        fs::write(dir.join("cty.dat"), country_pair(300).0).unwrap();
        assert!(
            Command::new("mkfifo")
                .arg(dir.join("cty.csv"))
                .status()
                .unwrap()
                .success()
        );
        reject_before_start(dir, "live", "not a regular file");
    }
}
