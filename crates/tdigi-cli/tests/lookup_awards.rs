use std::{
    fs,
    path::Path,
    process::{Command, Output},
};
use tdigi_core::{adif, awards::AwardStore, dxcc::CountryFile};

fn cli() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_tdigi"));
    command.args(["m1", "lookup-awards"]);
    command
}

fn query(path: &Path, call: &str, hz: &str, mode: &str) -> Command {
    let mut command = cli();
    command
        .arg("--store")
        .arg(path)
        .args(["--call", call, "--dial-hz", hz, "--mode", mode]);
    command
}

fn success(output: Output) -> String {
    assert!(output.status.success(), "{output:?}");
    assert!(output.stderr.is_empty(), "{output:?}");
    String::from_utf8(output.stdout).unwrap()
}

fn rejected(output: Output, reason: &str) {
    assert!(!output.status.success(), "{output:?}");
    assert!(output.stdout.is_empty(), "{output:?}");
    let error = String::from_utf8(output.stderr).unwrap();
    assert!(error.contains(reason), "{error}");
    assert!(!error.contains("W4SECRET"), "{error}");
}

#[test]
fn lookup_awards_help_lists_only_the_offline_query_options() {
    let help = success(cli().arg("--help").output().unwrap());
    for option in [
        "--store <FILE>",
        "--call <CALL>",
        "--dial-hz <HZ>",
        "--mode <MODE>",
    ] {
        assert!(help.contains(option), "{help}");
    }
    assert!(
        !help.contains("--config") && !help.contains("--jt9"),
        "{help}"
    );
}

#[test]
fn lookup_awards_combines_saved_adif_and_qrz_by_entity_without_writing() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("saved awards.json");
    let countries = CountryFile::bundled();
    let local = adif::parse(
        "<CALL:5>K1ABC<QSO_DATE:8>20261209<TIME_ON:4>1200<BAND:3>20m<MODE:3>FT8<EOR>",
        &countries,
    )
    .unwrap();
    let qrz = adif::parse(
        "<CALL:5>W9XYZ<QSO_DATE:8>20261210<TIME_ON:4>1230<BAND:3>40m\
         <MODE:4>MFSK<SUBMODE:3>FT4<QSL_RCVD:1>Y<EOR>",
        &countries,
    )
    .unwrap();
    let mut store = AwardStore::default();
    store.merge(local).unwrap();
    store.replace_source_and_save(&path, "qrz", qrz).unwrap();
    let before = fs::read(&path).unwrap();

    let lookup = |hz, mode| success(query(&path, "w1aw", hz, mode).output().unwrap());
    assert_eq!(
        lookup("14074000", "ft8"),
        "call=W1AW dxcc_code=291 band=20m mode=FT8 entity_worked=true entity_confirmed=true \
         band_worked=true band_confirmed=false mode_worked=true mode_confirmed=false \
         band_mode_worked=true band_mode_confirmed=false\n"
    );
    assert_eq!(
        lookup("14080000", "FT4"),
        "call=W1AW dxcc_code=291 band=20m mode=FT4 entity_worked=true entity_confirmed=true \
         band_worked=true band_confirmed=false mode_worked=true mode_confirmed=true \
         band_mode_worked=false band_mode_confirmed=false\n"
    );
    assert_eq!(
        lookup("7047500", "ft4"),
        "call=W1AW dxcc_code=291 band=40m mode=FT4 entity_worked=true entity_confirmed=true \
         band_worked=true band_confirmed=true mode_worked=true mode_confirmed=true \
         band_mode_worked=true band_mode_confirmed=true\n"
    );
    assert_eq!(fs::read(&path).unwrap(), before);
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[test]
fn saved_decimal_band_excludes_listening_and_zero_entity_confirmations() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("awards.json");
    let fields = "<QSO_DATE:8>20261210<TIME_ON:4>1200<BAND:5>1.25m<MODE:3>FT8";
    let log = format!(
        "<CALL:4>W1AW{fields}<EOR>\
         <CALL:5>K1ABC{fields}<SWL:1>Y<QSL_RCVD:1>Y<EOR>\
         <CALL:5>W9XYZ{fields}<DXCC:1>0<QSL_RCVD:1>Y<EOR>"
    );
    let mut store = AwardStore::default();
    store
        .merge_and_save(&path, adif::parse(&log, &CountryFile::bundled()).unwrap())
        .unwrap();
    let before = fs::read(&path).unwrap();
    let line = success(query(&path, "W1AW", "222100000", "ft8").output().unwrap());
    assert!(
        line.contains("band=1.25m mode=FT8 entity_worked=true entity_confirmed=false"),
        "{line}"
    );
    assert!(
        line.contains("band_mode_worked=true band_mode_confirmed=false"),
        "{line}"
    );
    assert_eq!(fs::read(path).unwrap(), before);
}

#[test]
fn lookup_awards_accepts_exact_cty_calls_outside_the_reporter_grammar() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("awards.json");
    let countries = CountryFile::bundled();
    let contacts = adif::parse(
        "<CALL:3>2SZ<QSO_DATE:8>20261209<TIME_ON:4>1200<BAND:3>20m<MODE:2>CW<EOR>\
         <CALL:4>RAEM<QSO_DATE:8>20261210<TIME_ON:4>1230<BAND:3>20m<MODE:2>CW<EOR>",
        &countries,
    )
    .unwrap();
    let mut store = AwardStore::default();
    store.merge_and_save(&path, contacts).unwrap();
    for (call, code) in [("2sz", 223), ("raem", 15), ("RAEM/p", 15), ("2sz/qrp", 223)] {
        let line = success(query(&path, call, "14025000", "cw").output().unwrap());
        assert!(
            line.starts_with(&format!(
                "call={} dxcc_code={code} ",
                call.to_ascii_uppercase()
            )),
            "{line}"
        );
        assert!(line.contains("band_mode_worked=true "), "{line}");
    }
}

#[test]
fn lookup_awards_uses_bundled_portable_prefix_and_logged_js8_name() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("awards.json");
    let contacts = adif::parse(
        "<CALL:5>9V1AA<QSO_DATE:8>20261209<TIME_ON:4>1200<BAND:2>6m\
         <MODE:4>MFSK<SUBMODE:3>JS8<QSL_RCVD:1>Y<EOR>",
        &CountryFile::bundled(),
    )
    .unwrap();
    AwardStore::default()
        .merge_and_save(&path, contacts)
        .unwrap();
    fs::write(
        dir.path().join("cty.json"),
        r#"{"dat":"Other: 5: 8: NA: 0: 0: 0: K:\n 9V;","csv":"K,Other,291,NA\n"}"#,
    )
    .unwrap();
    let result = query(&path, "9v1/k0edl", "54000000", "Js8Call")
        .output()
        .unwrap();
    assert_eq!(
        success(result),
        "call=9V1/K0EDL dxcc_code=381 band=6m mode=JS8 entity_worked=true entity_confirmed=true \
         band_worked=true band_confirmed=true mode_worked=true mode_confirmed=true \
         band_mode_worked=true band_mode_confirmed=true\n"
    );
    for mode in ["js8fast", "js8turbo", "js8slow"] {
        let line = success(
            query(&path, "9v1/k0edl", "54000000", mode)
                .output()
                .unwrap(),
        );
        assert!(
            line.contains("mode=JS8 ") && line.contains("band_mode_confirmed=true"),
            "{line}"
        );
    }
    let profile = |mode| {
        success(
            query(&path, "9v1/k0edl", "54000000", mode)
                .output()
                .unwrap(),
        )
    };
    assert_eq!(profile("olivia16"), profile("olivia"));
    let other = query(&path, "W1AW", "54000000", "js8call")
        .output()
        .unwrap();
    assert_eq!(
        success(other),
        "call=W1AW dxcc_code=291 band=6m mode=JS8 entity_worked=false entity_confirmed=false \
         band_worked=false band_confirmed=false mode_worked=false mode_confirmed=false \
         band_mode_worked=false band_mode_confirmed=false\n"
    );
}

#[test]
fn lookup_awards_distinguishes_an_empty_sync_from_a_missing_or_uninitialized_store() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("awards.json");
    let lookup = || query(&path, "W1AW", "14074000", "ft8").output().unwrap();
    rejected(lookup(), "--store file was not found");
    assert!(!path.exists());
    rejected(
        query(dir.path(), "W1AW", "14074000", "ft8")
            .output()
            .unwrap(),
        "readable regular file",
    );
    let mut store = AwardStore::default();
    store.save(&path).unwrap();
    rejected(lookup(), "no saved award sources");
    store.replace_source_and_save(&path, "qrz", []).unwrap();
    assert_eq!(
        success(lookup()),
        "call=W1AW dxcc_code=291 band=20m mode=FT8 entity_worked=false entity_confirmed=false \
         band_worked=false band_confirmed=false mode_worked=false mode_confirmed=false \
         band_mode_worked=false band_mode_confirmed=false\n"
    );
}

#[test]
fn lookup_awards_rejects_malformed_snapshots_without_echoing_contacts() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("awards.json");
    for contents in [
        "",
        r#"[{"adif":[]}]"#,
        r#"{"sources":{"adif":[{"call":"W4SECRET""#,
        r#"{"sources":{"adif":[],"qrz":[]},"W4SECRET":true}"#,
        r#"{"sources":{"adif":[],"\u0061dif":[]}}"#,
        r#"{"sources":{"":[]}}"#,
        r#"{"sources":{"adif":[["W4SECRET","20261210","1200","20M","FT8",291,true]]}}"#,
        r#"{"sources":{"adif":[],"qrz":[{"call":"W4SECRET","date":"bad","time":"1200",
            "band":"20M","mode":"FT8","dxcc":291,"confirmed":true}]}}"#,
        r#"{"sources":{"adif":[
           {"call":"w4secret","date":"20261210","time":"1200","band":"20m","mode":"ft8","dxcc":291,"confirmed":true},
           {"call":"W4SECRET","date":"20261210","time":"1200","band":"20M","mode":"FT8","dxcc":223,"confirmed":false}
        ]}}"#,
        r#"{"sources":{"adif":[]}} W4SECRET"#,
    ] {
        fs::write(&path, contents).unwrap();
        let output = query(&path, "W1AW", "14074000", "ft8").output().unwrap();
        rejected(output, "valid TDIGI award store");
        assert_eq!(fs::read_to_string(&path).unwrap(), contents);
    }
}

#[test]
fn lookup_awards_requires_an_explicit_store_and_valid_query() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("awards.json");
    AwardStore::default()
        .replace_source_and_save(&path, "qrz", [])
        .unwrap();
    let output = cli()
        .current_dir(dir.path())
        .args(["--call", "W1AW", "--dial-hz", "14074000", "--mode", "ft8"])
        .output()
        .unwrap();
    rejected(output, "--store");
    for (call, hz, mode, reason) in [
        ("W", "14074000", "ft8", "--call"),
        ("VERSION", "14074000", "ft8", "--call"),
        ("VERSION/p", "14074000", "ft8", "--call"),
        ("RAEM/ZZZ", "14074000", "ft8", "--call"),
        ("RAEM\r", "14074000", "ft8", "--call"),
        ("W1AW\n", "14074000", "ft8", "--call"),
        ("W1AW/MM", "14074000", "ft8", "no DXCC code"),
        ("W1AW", "0", "ft8", "--dial-hz"),
        ("W1AW", "14500000", "ft8", "--dial-hz"),
        ("W1AW", "14.074", "ft8", "--dial-hz"),
        ("W1AW", "14074000", "bogus", "--mode"),
    ] {
        rejected(query(&path, call, hz, mode).output().unwrap(), reason);
    }
    for option in ["--config", "--jt9", "--endpoint"] {
        let output = query(&path, "W1AW", "14074000", "ft8")
            .args([option, "unused"])
            .output()
            .unwrap();
        rejected(output, option);
    }
}

#[cfg(any(unix, windows))]
#[test]
fn lookup_awards_rejects_an_unreadable_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("awards.json");
    AwardStore::default()
        .replace_source_and_save(&path, "qrz", [])
        .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).unwrap();
        if fs::File::open(&path).is_ok() {
            // A privileged test process can read through mode 000.
            return;
        }
    }
    #[cfg(windows)]
    let _exclusive = {
        use std::os::windows::fs::OpenOptionsExt;
        fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&path)
            .unwrap()
    };
    rejected(
        query(&path, "W1AW", "14074000", "ft8").output().unwrap(),
        "readable regular file",
    );
}

#[cfg(unix)]
#[test]
fn lookup_awards_rejects_a_writerless_fifo_without_blocking() {
    use std::{
        process::Stdio,
        thread,
        time::{Duration, Instant},
    };

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("awards.json");
    assert!(
        Command::new("mkfifo")
            .arg(&path)
            .status()
            .unwrap()
            .success()
    );
    let mut child = query(&path, "W1AW", "14074000", "ft8")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while child.try_wait().unwrap().is_none() {
        if Instant::now() >= deadline {
            let _ = child.kill();
            child.wait().unwrap();
            panic!("lookup blocked waiting for a FIFO writer");
        }
        thread::sleep(Duration::from_millis(10));
    }
    rejected(child.wait_with_output().unwrap(), "readable regular file");
}
