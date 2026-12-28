#[path = "soapy/plugin.rs"]
mod plugin;

struct Radio {
    dir: tempfile::TempDir,
}

impl Radio {
    fn new() -> Self {
        Self {
            dir: tempfile::Builder::new().suffix("so").tempdir().unwrap(),
        }
    }

    fn run(&self, args: &[&str]) -> std::process::Output {
        plugin::command(self.dir.path(), env!("CARGO_BIN_EXE_tdigi"))
            .arg("radio")
            .args(args)
            .output()
            .unwrap()
    }

    fn report(&self, args: &[&str]) -> String {
        let output = self.run(args);
        assert!(output.status.success(), "{args:?}: {output:?}");
        String::from_utf8(output.stdout).unwrap()
    }

    fn rejected(&self, args: &[&str], reason: &str) {
        let output = self.run(args);
        assert!(!output.status.success(), "{args:?}: {output:?}");
        assert!(output.stdout.is_empty(), "{args:?}: {output:?}");
        assert!(
            String::from_utf8_lossy(&output.stderr).contains(reason),
            "{args:?}: {output:?}"
        );
    }
}

#[test]
fn list_distinguishes_built_in_sources_from_attached_devices() {
    let radio = Radio::new();
    let list = radio.report(&["list"]);
    let rows: std::collections::BTreeMap<_, _> = list
        .lines()
        .map(|row| row.split_once('\t').unwrap())
        .collect();
    assert_eq!(rows.len(), list.lines().count(), "duplicate source ID");
    assert_eq!(rows["file"], "enabled\tFile / receive YAML");
    assert_eq!(rows["rtlTcp"], "enabled\trtl_tcp server");
    for driver in tdigi_core::radio::registry::control_manifests() {
        assert!(
            !rows.contains_key(driver.id),
            "control-only adapter {}",
            driver.id
        );
    }
    let enabled = tdigi_core::radio::registry::enabled_source_types();
    for id in [
        "soapy",
        "ic7760",
        "usbAudio",
        "openhpsdr",
        "smartsdr",
        "tci",
        "loopback",
    ] {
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
        if id == "soapy" {
            assert_eq!(
                label.contains("scan and probe unavailable"),
                status == "enabled" && !cfg!(feature = "soapy"),
                "{list}"
            );
        }
    }
}

#[test]
fn radio_help_describes_explicit_selection() {
    let radio = Radio::new();
    let help = radio.report(&["--help"]);
    assert!(help.contains("scan") && help.contains("probe"), "{help}");
    assert!(
        radio
            .report(&["scan", "--help"])
            .contains("without probing")
    );
    let help = radio.report(&["probe", "--help"]);
    for option in ["--driver", "--serial", "--channel"] {
        assert!(help.contains(option), "{help}");
    }
    radio.rejected(&["probe"], "--driver");
    // An unset shell variable must never turn an explicit receiver ID
    // into a request to open whichever device happens to be available.
    for args in [
        ["probe", "--driver=tdigi_fixture", "--serial="],
        ["probe", "--driver=", "--serial=cf32"],
    ] {
        let output = radio.run(&args);
        assert_eq!(output.status.code(), Some(2), "{args:?}: {output:?}");
        assert!(output.stdout.is_empty());
    }
}

#[cfg(not(feature = "soapy"))]
#[test]
fn radio_explains_how_to_enable_soapy() {
    let radio = Radio::new();
    radio.rejected(&["scan"], "--features soapy");
    radio.rejected(&["probe", "--driver", "tdigi_fixture"], "--features soapy");
}

#[cfg(all(feature = "soapy", any(target_os = "linux", target_os = "macos")))]
#[test]
fn empty_plugin_directory_keeps_list_available_and_scan_local() {
    let radio = Radio::new();
    assert!(radio.report(&["list"]).contains("soapy\tenabled\t"));
    radio.rejected(&["scan"], "SoapySDR has no receiver modules installed.");
}

#[cfg(all(feature = "soapy", any(target_os = "linux", target_os = "macos")))]
#[test]
fn scan_and_probe_virtual_receivers_without_streaming() {
    use std::fs;

    let radio = Radio::new();
    let dir = radio.dir.path();
    // The fixture requires an input file even when no samples are read.
    fs::write(dir.join("sample.cf32"), []).unwrap();
    plugin::build(dir);
    let opened_count = || {
        fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "log"))
            .count()
    };
    let loads = dir.join("module-loads");
    fs::write(&loads, []).unwrap();
    radio.report(&["list"]);
    assert!(fs::read(&loads).unwrap().is_empty(), "list loaded a module");
    let scan = radio.report(&["scan"]);
    assert!(fs::read_to_string(loads).unwrap().contains("loaded"));
    assert!(
        scan.contains(r#"driver="tdigi_fixture" serial="cf32" label="Test cf32""#),
        "{scan}"
    );
    let rtl_identity = r#"driver="rtlsdr" serial="v4l" label="RTL-SDR Blog V4 Lite""#;
    assert!(scan.lines().any(|line| line == rtl_identity), "{scan}");
    assert_eq!(scan.matches(r#"serial="shared""#).count(), 2);
    assert!(!scan.contains("fixture_key"), "{scan}");
    for driver in ["remote", "sdrplay"] {
        radio.rejected(&["probe", "--driver", driver], "unsupported Soapy driver");
    }
    radio.rejected(
        &["probe", "--driver=tdigi_fixture"],
        "ambiguous Soapy selector",
    );
    radio.rejected(
        &["probe", "--driver=tdigi_fixture", "--serial=missing"],
        "no Soapy RX device",
    );
    radio.rejected(
        &["probe", "--driver=rtlsdr", "--serial=shared"],
        "distinct serials",
    );
    assert_eq!(
        opened_count(),
        0,
        "scan or rejected selector opened a receiver"
    );

    let probe = radio.report(&["probe", "--driver", "tdigi_fixture", "--serial", "cf32"]);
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
    let rtl = radio.report(&["probe", "--driver=rtlsdr", "--serial=v4l", "--channel=0"]);
    assert_eq!(rtl.lines().next(), Some(rtl_identity));
    assert!(rtl.contains("300000 to 24000000"), "{rtl}");
    radio.rejected(
        &[
            "probe",
            "--driver=tdigi_fixture",
            "--serial=cs16",
            "--channel=1",
        ],
        "RX channel 1 unavailable",
    );
    radio.rejected(
        &["probe", "--driver=tdigi_fixture", "--serial=bad-scale"],
        "no documented CS16 full scale",
    );

    fs::write(dir.join("dual-rx"), []).unwrap();
    let dual = radio.report(&["probe", "--driver=tdigi_fixture", "--channel=1"]);
    for field in [
        r#"driver="tdigi_fixture" serial="dual-rx" label="Test dual-rx""#,
        "RX channel: 1 (2 available)",
        "Sample rates (S/s): 480000",
    ] {
        assert!(dual.lines().any(|line| line == field), "{dual}");
    }
    assert_eq!(opened_count(), 5);
    for serial in ["cf32", "v4l", "cs16", "bad-scale", "dual-rx"] {
        let events = fs::read_to_string(dir.join(format!("{serial}.log"))).unwrap();
        assert_eq!(events, "make\nunmake\n", "unexpected activity for {serial}");
    }

    fs::write(dir.join("enumerate-none"), []).unwrap();
    assert_eq!(
        radio.report(&["scan"]).trim(),
        "No local SoapySDR receivers found."
    );
    fs::write(dir.join("brokenSupport.so"), b"not a shared library").unwrap();
    radio.rejected(&["scan"], "brokenSupport.so");
}
