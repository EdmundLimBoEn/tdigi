#![cfg(target_os = "linux")]
use serde_json::{Value, json};
use std::{fs, process::Command};

#[test]
fn local_contacts_are_shared_offline_and_explicit_adi_destinations_are_atomic() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let run = |args: &[&str], success: bool| {
        let output = Command::new(env!("CARGO_BIN_EXE_tdigi"))
            .args(args)
            .current_dir(dir)
            .env("XDG_DATA_HOME", dir)
            .env("XDG_CONFIG_HOME", dir)
            .env("DBUS_SESSION_BUS_ADDRESS", "unix:path=/nonexistent")
            .output()
            .unwrap();
        assert_eq!(
            output.status.success(),
            success,
            "{args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    };
    fs::write(
        dir.join("settings.yaml"),
        "version: 1\nswl: true\nstation: {call: K1XYZ, grid: FN42}\n",
    )
    .unwrap();
    let save = ["log-qso", "--settings", "settings.yaml", "qso.json"];
    assert!(
        Command::new("mkfifo")
            .arg(dir.join("blocked"))
            .status()
            .unwrap()
            .success()
    );
    let rejected = Command::new("timeout")
        .args([
            "5",
            env!("CARGO_BIN_EXE_tdigi"),
            "log-qso",
            "--settings",
            "settings.yaml",
            "blocked",
        ])
        .current_dir(dir)
        .env("XDG_DATA_HOME", dir)
        .output()
        .unwrap();
    assert_eq!(rejected.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&rejected.stderr).contains("not a regular file"));
    let mut file = save.to_vec();
    file.push("explicit.adi");
    for (mode, expected) in [
        ("FT4", "<mode:4>MFSK <submode:3>FT4"),
        ("JS8", "<mode:4>MFSK <submode:3>JS8"),
        ("RTTY", "<mode:4>RTTY"),
        ("CW", "<mode:2>CW"),
    ] {
        let qso = json!({"dxCall":"K1ABC","dxGrid":"FN31pr42","mode":mode,"txFrequencyHz":14081010,
          "timeOn":"2024-03-01T07:59:30+08:00","timeOff":"2024-03-01T08:00:30+08:00",
          "operatorCall":"W1AW","comments":"TU <eor>","reportSent":"-07","reportReceived":"+05",
          "qslSent":"R","qslReceived":"Y"});
        fs::write(dir.join("qso.json"), qso.to_string()).unwrap();
        run(&save, true);
        run(&save, false);
        let before = fs::read(dir.join("explicit.adi")).ok();
        run(&file, true);
        if let Some(before) = before {
            assert_eq!(fs::read(dir.join("explicit.adi.bak")).unwrap(), before);
        }
        let adi = fs::read_to_string(dir.join("explicit.adi")).unwrap();
        let line = adi.lines().last().unwrap();
        assert!(line.contains(expected));
        assert!(line.contains("<qso_date:8>20240229 <time_on:6>235930 <qso_date_off:8>20240301 <time_off:6>000030 <band:3>20m <freq:9>14.081010"));
        assert!(line.contains("<station_callsign:5>K1XYZ <my_gridsquare:4>FN42 <comment:8>TU <eor> <operator:4>W1AW <qsl_sent:1>R <qsl_rcvd:1>Y"));
        run(&file, false);
        assert_eq!(fs::read_to_string(dir.join("explicit.adi")).unwrap(), adi);
    }
    let rows: Value = serde_json::from_str(&run(&["log", "list"], true)).unwrap();
    assert_eq!(rows.as_array().unwrap().len(), 4);
    assert_eq!(rows[0]["fields"]["GRIDSQUARE"], "FN31PR42");
    let id = rows[0]["id"].to_string();
    run(&["log", "edit", &id, "1", "COMMENT=Test change"], true);
    let found: Value = serde_json::from_str(&run(&["log", "search", "TEST change"], true)).unwrap();
    assert_eq!(found[0]["revision"], 2);
    run(&["log", "backup", "snapshot.sqlite3"], true);
    run(&["log", "export", "out.adi"], true);
    run(&["log", "delete", &id, "1"], false);
    run(&["log", "delete", &id, "2"], true);
    assert_eq!(run(&["log", "search", "Test change"], true), "[]\n");
    assert!(
        run(&["log", "import", "out.adi", "--check"], true)
            .contains("1 new (check only) · 3 duplicates")
    );
    assert!(run(&["log", "import", "out.adi"], true).contains("1 added · 3 duplicates"));
    assert!(!dir.join("org.tdigi.desktop/qrz-outbox.sqlite3").exists());
}
