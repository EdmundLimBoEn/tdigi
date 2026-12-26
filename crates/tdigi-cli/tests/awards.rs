use std::{fs, process::Command};

fn tdigi(command: &str) -> Command {
    let mut cli = Command::new(env!("CARGO_BIN_EXE_tdigi"));
    cli.args(["m1", command]);
    cli
}

#[test]
fn invalid_logs_fail_before_receiver_setup() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("log.adi");
    let reject = |command: &str, file: &std::path::Path, reason: &str| {
        let output = tdigi(command)
            .arg("--awards-adif")
            .arg(file)
            .args(["--config", "missing.yaml"])
            .current_dir(dir.path())
            .output()
            .unwrap();
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success() && output.stdout.is_empty());
        assert!(
            error.contains("--awards-adif") && error.contains(reason),
            "{error}"
        );
    };
    reject("live", dir.path(), "regular file");
    fs::File::create(&log)
        .unwrap()
        .set_len(64 * 1024 * 1024 + 1)
        .unwrap();
    reject("replay", &log, "64 MiB");
    fs::write(&log, "<EOH>").unwrap();
    reject("live", &log, "No contacts");
    fs::write(&log, "<CALL:4>W1AW").unwrap();
    reject("replay", &log, "incomplete ADIF record");
    fs::write(
        &log,
        "<CALL:4>W1?W<QSO_DATE:8>20261209<TIME_ON:4>1200<BAND:3>40m<MODE:3>FT8<EOR>",
    )
    .unwrap();
    reject("replay", &log, "invalid QSO");
}

#[cfg(unix)]
fn executable(path: &std::path::Path, script: &str) {
    use std::os::unix::fs::PermissionsExt;

    // The writer must not be inherited by another test's concurrent fork.
    let status = Command::new("/bin/sh")
        .args(["-c", r#"printf '%s' "$2" > "$1""#, "write-fixture"])
        .arg(path)
        .arg(script)
        .status()
        .unwrap();
    assert!(status.success());
    fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
}

#[cfg(unix)]
#[test]
fn replay_appends_entity_status_only_when_requested() {
    use std::fmt::Write;

    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("log.adi");
    let mut adif = String::new();
    for (call, band, mode, qsl) in [
        ("W1AW", "40m", "FT8", "N"),
        ("W1AW", "40m", "FT8", "Y"),
        ("JA1ABC", "20m", "FT4", "N"),
        ("DL1ABC", "40m", "FT4", "N"),
        ("9V1ABC", "40m", "FT4", "N"),
        ("9V1ABC", "20m", "FT8", "N"),
        ("VK2ABC", "40m", "FT4", "Y"),
        ("VK2ABC", "20m", "FT8", "N"),
        ("VE3ABC", "20m", "FT4", "Y"),
        ("VE3ABC", "40m", "FT8", "N"),
    ] {
        writeln!(
            adif,
            "<CALL:{}>{call}<QSO_DATE:8>20261209<TIME_ON:4>1200<BAND:3>{band}\
             <MODE:4>MFSK<SUBMODE:3>{mode}<LOTW_QSL_RCVD:1>{qsl}<EOR>",
            call.len()
        )
        .unwrap();
    }
    fs::write(&log, &adif).unwrap();
    // At 7,298,800 Hz dial, DF 1200 lies exactly on the ADIF 40 m upper edge.
    let cases = [
        (1200, "CQ K1ABC FN42", "confirmed"),
        (1201, "CQ K1ABC FN42", "unknown"),
        (1100, "CQ F1ABC", "new_entity"),
        (1000, "K1ABC JA1XYZ -12", "new_band"),
        (900, "CQ DL1XYZ", "new_mode"),
        (800, "CQ 9V1/K0EDL OJ11", "unconfirmed"),
        (700, "CQ VK2XYZ", "new_band_mode"),
        (600, "CQ VE3XYZ", "unconfirmed"),
        (500, "CQ W1AW/MM", "unknown"),
        (400, "CQ <...> FN31", "unknown"),
        (300, "CQ K1ABC FN31", "confirmed"),
        (200, "CQ K1ABC FN32", "confirmed"),
    ];
    let jt9 = dir.path().join("jt9");
    let mut script = String::from("#!/bin/sh\n");
    let mut plain = String::new();
    for (df, message, _) in cases {
        writeln!(script, "echo '120000 -12 -0.2{df:5} ~  {message}'").unwrap();
        writeln!(plain, "2026-12-04T12:00:00Z -12 -0.2 {df} FT8 {message}").unwrap();
    }
    writeln!(script, "echo '<DecodeFinished> 0 {} 0'", cases.len()).unwrap();
    executable(&jt9, &script);
    fs::File::create(dir.path().join("slot.iq"))
        .unwrap()
        .set_len(15 * 12_000 * 4)
        .unwrap();
    let config = r#"swl: true
source:
  type: file
  path: slot.iq
  format: s16le
  rate: 12000
  freq_hz: DIAL
  start_utc: "2026-12-04T12:00:00Z"
slices: [{name: ft8, mode: FT8, offset_hz: 0, decoder: jt9}]
"#;
    let tune =
        |dial| fs::write(dir.path().join("replay.yaml"), config.replace("DIAL", dial)).unwrap();
    tune("7298800");
    let run = |flags: &[&str]| {
        let output = tdigi("replay")
            .current_dir(dir.path())
            .args(["--config", "replay.yaml", "--jt9"])
            .arg(&jt9)
            .args(flags)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    };
    assert_eq!(run(&[]), plain);
    let dx = run(&["--dx-info"]);
    assert_eq!(dx.lines().count(), cases.len());
    assert_eq!(
        dx.lines().next().unwrap(),
        "2026-12-04T12:00:00Z -12 -0.2 1200 FT8 CQ K1ABC FN42 \
         call=K1ABC dxcc=United_States prefix=K distance_km= bearing_deg= approx=false"
    );
    assert!(!dx.contains("award="));
    for (base, enriched) in [
        (&plain, run(&["--awards-adif", "log.adi"])),
        (&dx, run(&["--dx-info", "--awards-adif", "log.adi"])),
    ] {
        let mut expected = String::new();
        for ((_, _, status), line) in cases.iter().zip(base.lines()) {
            writeln!(expected, "{line} award={status}").unwrap();
        }
        assert_eq!(enriched, expected);
    }
    assert_eq!(fs::read_to_string(&log).unwrap(), adif);
    assert!(!dir.path().join("awards.json").exists());

    for (call, band, grid, qsl) in [
        ("W1AW", "6m", "fn42ab", "N"),
        ("W1AW", "6m", "FN42", "Y"),
        ("K2ZZ", "6m", "FN42", "N"),
        ("K3ZZ", "6m", "FN31", "N"),
        ("W1AW", "2m", "FN42", "N"),
    ] {
        writeln!(
            adif,
            "<CALL:4>{call}<QSO_DATE:8>20261209<TIME_ON:4>1200<BAND:2>{band}\
            <MODE:3>FT8<GRIDSQUARE:{}>{grid}<QSL_RCVD:1>{qsl}<EOR>",
            grid.len()
        )
        .unwrap();
    }
    fs::write(&log, &adif).unwrap();
    tune("144100000");
    assert!(
        run(&["--awards-adif", "log.adi"])
            .contains("CQ K1ABC FN42 award=unconfirmed vucc=unconfirmed")
    );
    adif.push_str("<CALL:4>K2ZZ<QSO_DATE:8>20261209<TIME_ON:4>1200<BAND:2>2m<MODE:3>FT8<EOR>");
    fs::write(log, adif).unwrap();
    let two = run(&["--dx-info", "--awards-adif", "log.adi"]);
    assert_eq!(two.lines().count(), cases.len());
    assert!(two.lines().all(|line| line.ends_with(" vucc=unknown")));
    tune("50100000");
    assert_eq!(run(&[]), plain);
    let six = run(&["--awards-adif", "log.adi"]);
    for suffix in [
        "CQ K1ABC FN42 award=confirmed vucc=confirmed",
        "CQ K1ABC FN31 award=confirmed vucc=unconfirmed",
        "CQ K1ABC FN32 award=confirmed vucc=new",
        "CQ <...> FN31 award=unknown vucc=unknown",
        "K1ABC JA1XYZ -12 award=new_band vucc=unknown",
    ] {
        assert!(six.lines().any(|line| line.ends_with(suffix)), "{six}");
    }
}

#[cfg(unix)]
#[test]
fn js8_awards_use_complete_frame_senders_instead_of_free_text() {
    let dir = tempfile::tempdir().unwrap();
    let helper = dir.path().join("js8");
    executable(
        &helper,
        r#"#!/bin/sh
case "$1" in
  --version) echo 'tdigi-js8-text 2.2.0 protocol 2' ;;
  -h) echo 'Reads data from *.wav files. --js8 --sub-mode --syncStats' ;;
  -8)
    for wav do :; done
    if test "$wav" = 261204_120000.wav; then
      echo '120000  -5  0.0 1500 A  tYuMzodwMXfN         1   '
      echo '<DecodeFinished>   1'
    else
      echo '120006  -5  0.0 1200 C  DATA00000001         3   '
      echo '120006  -5  0.0 1500 C  2URtg4DOPiD1         3   '
      echo '120006  -5  0.0 1800 C  2URtg4DOPiD1         ?   '
      echo '120006  -5  0.0 2100 C  DATA00000002         3   '
      echo '<DecodeFinished>   4'
    fi ;;
  *) case "$3" in
    tYuMzodwMXfN) test "$*" = '1 0 tYuMzodwMXfN' || exit 1
      printf '%s' '{"kind":4,"message":"HELLO WORLD THIS IS A ","compound":"","from":"","to":"","command":"","extra":"","checksum":0,"cq":false}' ;;
    DATA00000001) echo '{"kind":4,"message":"CQ K1ABC FN42","compound":"","from":"","to":"","command":"","extra":"","checksum":0,"cq":false}' ;;
    DATA00000002) echo '{"kind":0,"message":"CQ W1AW FN31","compound":"or4tn/p","from":"","to":"","command":"","extra":"","checksum":0,"cq":true}' ;;
    2URtg4DOPiD1) echo '{"kind":0,"message":"K1ABC: @ALLCALL CQ DX FN42 ","compound":"K1ABC","from":"","to":"","command":"","extra":"","checksum":0,"cq":true}' ;;
    *) exit 1 ;;
  esac ;;
esac
"#,
    );
    fs::write(dir.path().join("log.adi"),
        "<CALL:4>W1AW<QSO_DATE:8>20261209<TIME_ON:4>1200<BAND:3>20m<MODE:4>MFSK<SUBMODE:3>JS8<QSL_RCVD:1>Y<EOR>").unwrap();
    fs::write(dir.path().join("slot.iq"), vec![0; 6 * 12_000 * 4]).unwrap();
    let config = r#"swl: true
source: {type: file, path: slot.iq, format: s16le, rate: 12000, freq_hz: 14078000, start_utc: "2026-12-04T12:00:06Z"}
slices: [{name: js8, mode: JS8Turbo, offset_hz: 0, decoder: js8call}]
"#;
    let path = dir.path().join("replay.yaml");
    fs::write(&path, config).unwrap();
    let run = |flags: &[&str]| {
        let output = tdigi("replay")
            .current_dir(dir.path())
            .env("TDIGI_JS8", &helper)
            .env("TDIGI_JS8_TEXT", &helper)
            .args(["--config", "replay.yaml", "--awards-adif", "log.adi"])
            .args(flags)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    };
    let text = run(&[]);
    let rows: Vec<_> = text
        .lines()
        .map(|line| {
            (
                line.split_whitespace().nth(3).unwrap(),
                line.split_whitespace().last().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        rows,
        [
            ("1200", "award=unknown"),
            ("1500", "award=confirmed"),
            ("1800", "award=unknown"),
            ("2100", "award=new_entity")
        ]
    );
    let combined = run(&["--dx-info"]);
    let fields: Vec<_> = combined
        .lines()
        .map(|line| line.split_once(" call=").unwrap().1)
        .collect();
    let unknown = " dxcc= prefix= distance_km= bearing_deg= approx=false award=unknown";
    assert_eq!(
        fields,
        [
            unknown,
            "K1ABC dxcc=United_States prefix=K distance_km= bearing_deg= approx=true award=confirmed",
            unknown,
            "OR4TN/P dxcc=Antarctica prefix=CE9 distance_km= bearing_deg= approx=true award=new_entity",
        ]
    );
    fs::write(path, config.replace("14078000", "50100000")).unwrap();
    let six = run(&[]);
    assert_eq!(six.lines().count(), 4);
    assert!(six.lines().all(|line| line.ends_with(" vucc=unknown")));
    assert!(six.contains(" award=new_entity vucc=unknown"));
}
