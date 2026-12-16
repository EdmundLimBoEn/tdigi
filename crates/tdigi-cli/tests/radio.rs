use std::process::Command;

#[cfg(all(feature = "soapy", any(target_os = "linux", target_os = "macos")))]
#[path = "soapy/harness.rs"]
mod harness;

fn radio(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_tdigi"))
        .arg("radio")
        .args(args)
        .output()
        .unwrap()
}

fn report(args: &[&str]) -> String {
    let output = radio(args);
    assert!(output.status.success(), "{args:?}: {output:?}");
    String::from_utf8(output.stdout).unwrap()
}

fn rejected(args: &[&str], reason: &str) {
    let output = radio(args);
    assert!(!output.status.success(), "{args:?}: {output:?}");
    assert!(output.stdout.is_empty(), "{args:?}: {output:?}");
    assert!(
        String::from_utf8_lossy(&output.stderr).contains(reason),
        "{args:?}: {output:?}"
    );
}

#[test]
fn list_distinguishes_built_in_sources_from_attached_devices() {
    let list = report(&["list"]);
    let rows: std::collections::BTreeMap<_, _> = list
        .lines()
        .map(|row| row.split_once('\t').unwrap())
        .collect();
    assert_eq!(rows.len(), list.lines().count(), "duplicate source ID");
    assert_eq!(rows["file"], "enabled\tFile / receive YAML");
    assert_eq!(rows["rtlTcp"], "enabled\trtl_tcp server");
    assert!(!rows.contains_key("rigctld"), "control-only adapter");
    let enabled = tdigi_core::radio::registry::enabled_source_types();
    for id in ["soapy", "ic7760", "loopback"] {
        if id == "loopback" && !enabled.contains(&id) {
            assert!(!rows.contains_key(id), "hidden test receiver");
            continue;
        }
        let (status, label) = rows[id].split_once('\t').unwrap();
        assert_eq!(
            status,
            if enabled.contains(&id) {
                "enabled"
            } else {
                "disabled"
            }
        );
        assert!(!label.is_empty());
    }
}

#[test]
fn radio_help_describes_explicit_selection() {
    let help = report(&["--help"]);
    assert!(help.contains("scan") && help.contains("probe"), "{help}");
    assert!(report(&["scan", "--help"]).contains("without probing"));
    let help = report(&["probe", "--help"]);
    for option in ["--driver", "--serial", "--channel"] {
        assert!(help.contains(option), "{help}");
    }
    rejected(&["probe"], "--driver");
    // An unset shell variable must never turn an explicit receiver ID
    // into a request to open whichever device happens to be available.
    for args in [
        ["probe", "--driver=tdigi_fixture", "--serial="],
        ["probe", "--driver=", "--serial=cf32"],
    ] {
        let output = radio(&args);
        assert_eq!(output.status.code(), Some(2), "{args:?}: {output:?}");
        assert!(output.stdout.is_empty());
    }
}

#[cfg(not(feature = "soapy"))]
#[test]
fn radio_explains_how_to_enable_soapy() {
    rejected(&["scan"], "--features soapy");
    rejected(&["probe", "--driver", "tdigi_fixture"], "--features soapy");
}

#[cfg(all(feature = "soapy", any(target_os = "linux", target_os = "macos")))]
#[test]
fn scan_and_probe_virtual_receivers_without_streaming() {
    use std::{env, fs, path::PathBuf};

    let Some(dir) = env::var_os("TDIGI_TEST_SOAPY_DIR").map(PathBuf::from) else {
        let dir = tempfile::tempdir().unwrap();
        // The fixture requires an input file even when no samples are read.
        fs::write(dir.path().join("sample.cf32"), []).unwrap();
        harness::run_isolated(
            dir.path(),
            "scan_and_probe_virtual_receivers_without_streaming",
        );
        return;
    };
    let opened_count = || {
        fs::read_dir(&dir)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "log"))
            .count()
    };
    let scan = report(&["scan"]);
    assert!(
        scan.contains(r#"driver="tdigi_fixture" serial="cf32" label="Test cf32""#),
        "{scan}"
    );
    assert!(
        scan.contains(r#"driver="rtlsdr" serial="v4l" label="RTL-SDR Blog V4 Lite"#),
        "{scan}"
    );
    assert_eq!(scan.matches(r#"serial="shared""#).count(), 2);
    assert!(!scan.contains("fixture_key"), "{scan}");
    for driver in ["remote", "sdrplay"] {
        rejected(&["probe", "--driver", driver], "unsupported Soapy driver");
    }
    rejected(
        &["probe", "--driver=tdigi_fixture"],
        "ambiguous Soapy selector",
    );
    rejected(
        &["probe", "--driver=tdigi_fixture", "--serial=missing"],
        "no Soapy RX device",
    );
    rejected(
        &["probe", "--driver=rtlsdr", "--serial=shared"],
        "distinct serials",
    );
    assert_eq!(
        opened_count(),
        0,
        "scan or rejected selector opened a receiver"
    );

    let probe = report(&["probe", "--driver", "tdigi_fixture", "--serial", "cf32"]);
    for field in [
        r#"driver="tdigi_fixture" serial="cf32" label="Test cf32""#,
        "RX channel: 0 (1 available)",
        "Sample formats: CS16, CF32",
        "Sample rates (S/s): 240000",
        "Frequencies (Hz): 100000 to 30000000",
        "Automatic gain: yes",
        "Manual gain (dB): 0 to 40 (step 0.1)",
    ] {
        assert!(probe.lines().any(|line| line == field), "{probe}");
    }
    let rtl = report(&["probe", "--driver=rtlsdr", "--serial=v4l", "--channel=0"]);
    assert!(rtl.contains("300000 to 24000000"), "{rtl}");
    rejected(
        &[
            "probe",
            "--driver=tdigi_fixture",
            "--serial=cs16",
            "--channel=1",
        ],
        "RX channel 1 unavailable",
    );
    rejected(
        &["probe", "--driver=tdigi_fixture", "--serial=bad-scale"],
        "no documented CS16 full scale",
    );
    assert_eq!(opened_count(), 4);
    for serial in ["cf32", "v4l", "cs16", "bad-scale"] {
        let events = fs::read_to_string(dir.join(format!("{serial}.log"))).unwrap();
        assert_eq!(events, "make\nunmake\n", "unexpected activity for {serial}");
    }

    fs::write(dir.join("enumerate-none"), []).unwrap();
    assert_eq!(
        report(&["scan"]).trim(),
        "No local SoapySDR receivers found."
    );
    fs::write(dir.join("brokenSupport.so"), b"not a shared library").unwrap();
    rejected(&["scan"], "brokenSupport.so");
}
