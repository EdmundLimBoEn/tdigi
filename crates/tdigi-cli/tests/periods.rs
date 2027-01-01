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
    assert_eq!(stats["even"].get("rare"), Some(&serde_json::Value::Null));
    assert_eq!(
        run("")["odd"].get("medianKm"),
        Some(&serde_json::Value::Null)
    );
}
