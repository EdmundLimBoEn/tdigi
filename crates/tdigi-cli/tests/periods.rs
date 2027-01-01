use std::{io::Write, process::Command};

#[test]
fn ft4_periods_split_half_seconds_and_preserve_unknowns() {
    let mut input = tempfile::NamedTempFile::new().unwrap();
    for (utc, mode, message) in [
        ("00", "FT4", "CQ K1ABC FN42"),
        ("07.5", "FT4", "CQ K2ABC FN42"),
        ("15", "FT4", "CQ JA1ABC PM95"),
        ("22.5", "FT4", "UNPARSED"),
        ("30", "FT8", "CQ 9V1AA OJ11"),
    ] {
        writeln!(
            input,
            "{}",
            serde_json::json!({"kind":"digital", "mode":mode,
            "dial_hz":14080000, "utc":format!("2027-01-01T00:00:{utc}Z"),
            "message":message, "provenance":"replay"})
        )
        .unwrap();
    }
    let run = |grid: &str| {
        let output = Command::new(env!("CARGO_BIN_EXE_tdigi"))
            .args(["m1", "periods", "--mode", "ft4", "--grid", grid, "--input"])
            .arg(input.path())
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        serde_json::from_slice::<serde_json::Value>(&output.stdout).unwrap()
    };
    let stats = run("FN42");
    assert_eq!(stats["even"]["count"], 2);
    assert_eq!(stats["odd"]["count"], 2);
    assert_eq!(stats["even"]["newDxcc"], 2);
    assert_eq!(stats["odd"]["newDxcc"], 0);
    assert_eq!(stats["odd"]["medianKm"], 0.0);
    assert!(stats["even"]["medianKm"].as_f64().unwrap() > 4000.0);
    assert_eq!(stats["even"]["rare"], 0);
    assert_eq!(
        run("")["odd"].get("medianKm"),
        Some(&serde_json::Value::Null)
    );
}

#[test]
fn js8_filters_by_actual_speed_without_treating_free_text_as_ft8() {
    let mut file = tempfile::NamedTempFile::new().unwrap();
    for (mode, profile, utc) in [
        ("FT8", None, "15"),
        ("JS8Call", Some("Normal"), "15"),
        ("JS8Call", Some("Fast"), "10"),
        ("JS8Call", Some("Turbo"), "06"),
        ("JS8Call", Some("Slow"), "30"),
        ("JS8Call", Some("Slow"), "15"),
    ] {
        writeln!(file, "{}",serde_json::json!({"kind":"digital","mode":mode,"profile":profile,"dial_hz":14078000,
            "utc":format!("2027-01-01T00:00:{utc}Z"),"provenance":"replay","message":"CQ K1ABC FN42"})).unwrap();
    }
    for (filter, count, marker) in [("all", 5, "O"), ("odd", 4, "O"), ("even", 1, "E")] {
        let out = Command::new(env!("CARGO_BIN_EXE_tdigi"))
            .args([
                "m1", "periods", "--mode", "js8", "--period", filter, "--input",
            ])
            .arg(file.path())
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        let data: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(data["odd"]["count"], 4);
        assert_eq!(data["even"]["count"], 1);
        assert_eq!(data["odd"]["newDxcc"], serde_json::Value::Null);
        let rows = data["rows"].as_array().unwrap();
        assert_eq!(rows.len(), count);
        assert_eq!(rows[0]["marker"], marker);
        assert!(
            rows.iter()
                .all(|r| r["mode"] == "JS8Call" && (filter == "all" || r["period"] == filter))
        );
    }
}

#[test]
fn rare_entities_are_distinct_per_period_even_when_the_same_station_repeats() {
    let mut input = tempfile::NamedTempFile::new().unwrap();
    for (utc, message) in [
        ("00", "CQ P5ABC FN42"),
        ("15", "CQ P5ABC FN42"),
        ("30", "CQ P5XYZ FN42"),
        ("45", "CQ KH3ABC FN42"),
    ] {
        writeln!(
            input,
            "{}",
            serde_json::json!({"kind":"digital", "mode":"FT8",
            "dial_hz":14074000, "utc":format!("2027-01-01T00:00:{utc}Z"),
            "message":message, "provenance":"replay"})
        )
        .unwrap();
    }
    let output = Command::new(env!("CARGO_BIN_EXE_tdigi"))
        .args([
            "m1", "periods", "--mode", "ft8", "--period", "odd", "--input",
        ])
        .arg(input.path())
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let stats: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(stats["even"]["rare"], 1);
    assert_eq!(stats["odd"]["rare"], 2);
    assert_eq!(stats["odd"]["newDxcc"], 1);
    assert_eq!(stats["rows"].as_array().unwrap().len(), 2);
}

#[test]
fn oversized_decode_is_rejected_before_parsing() {
    let mut input = tempfile::NamedTempFile::new().unwrap();
    input.write_all(&vec![b' '; 65537]).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_tdigi"))
        .args(["m1", "periods", "--mode", "ft8", "--input"])
        .arg(input.path())
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("64 KiB"));
}
