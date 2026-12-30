#[cfg(unix)]
#[path = "../../test-support/script.rs"]
mod test_script;
use serde_json::{Value, json};
use std::{fs, io::Cursor, path::Path, process::Command};

fn replay(dir: &Path, mode: &str, decoder: &str, iq: &[u8]) -> Command {
    let mut command = replay_fixture(dir, mode, decoder, iq);
    if let Some(path) = std::env::var_os("TDIGI_JT9") {
        command.arg("--jt9").arg(path);
    }
    command
}

fn replay_fixture(dir: &Path, mode: &str, decoder: &str, iq: &[u8]) -> Command {
    fs::write(dir.join("input.iq"), iq).unwrap();
    fs::write(
        dir.join("test.yaml"),
        format!(
            r#"swl: true
source:
  type: file
  path: input.iq
  format: s16le
  rate: 12000
  freq_hz: 14080000
  start_utc: "2026-12-04T20:00:00+08:00"
slices:
  - {{name: 'RX "A"', mode: {mode}, offset_hz: 0, decoder: {decoder}}}
"#
        ),
    )
    .unwrap();
    let mut command = Command::new(env!("CARGO_BIN_EXE_tdigi"));
    command
        .current_dir(dir)
        .args(["m1", "replay", "--config", "test.yaml"]);
    command
}

fn run(command: &mut Command) -> String {
    let output = command.output().unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    assert!(
        stderr.contains("file:") && stderr.contains("SWL: decoded"),
        "{stderr}"
    );
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(stdout.ends_with('\n'), "{stdout:?}");
    stdout
}

fn rows(command: &mut Command) -> Vec<Value> {
    run(command.arg("--jsonl"))
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

#[test]
fn ft4_replay_keeps_fractional_slots_and_opt_in_dx() {
    let dir = tempfile::tempdir().unwrap();
    let mut iq = vec![0; 2 * 90_000 * 4];
    for (slot, wav) in iq.as_chunks_mut::<{ 90_000 * 4 }>().0.iter_mut().zip([
        include_bytes!("data/ft4-first.wav"),
        include_bytes!("data/ft4-second.wav"),
    ]) {
        let mut reader = hound::WavReader::new(Cursor::new(wav)).unwrap();
        for (pair, sample) in slot
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(reader.samples::<i16>())
        {
            pair[..2].copy_from_slice(&sample.unwrap().to_le_bytes());
        }
    }
    let mut command = replay(dir.path(), "FT4", "jt9", &iq);
    let plain = run(&mut command);
    assert_eq!(plain.lines().count(), 2, "{plain}");
    assert!(
        plain
            .lines()
            .next()
            .unwrap()
            .ends_with(" FT4 CQ K2ABC FN31"),
        "{plain}"
    );
    assert!(
        plain
            .lines()
            .nth(1)
            .unwrap()
            .starts_with("2026-12-04T12:00:07.5Z "),
        "{plain}"
    );
    let records = rows(command.args(["--dx-info", "--own-grid", "FN31"]));
    assert_eq!(records.len(), 2);
    assert_eq!(
        records[0]["dx"],
        json!({
            "call": "K2ABC", "dxcc": "United States", "prefix": "K",
            "distance_km": 0, "bearing_deg": null, "approx": false
        })
    );
    let last = &records[1];
    assert_eq!(last["kind"], "digital");
    assert_eq!(last["slice"], "RX \"A\"");
    assert_eq!(last["utc"], "2026-12-04T12:00:07.5Z");
    assert_eq!(last["provenance"], "replay");
    assert_eq!(last["message"], "K2ABC W1XYZ -09");
    assert!(last["df_hz"].as_u64().unwrap().abs_diff(2000) <= 4);
    assert_eq!(last["rf_hz"], 14_080_000 + last["df_hz"].as_u64().unwrap());

    fs::write(dir.path().join("test.adi"), "<CALL:4>W1AW<QSO_DATE:8>20261209<TIME_ON:4>1200<BAND:3>20m<MODE:4>MFSK<SUBMODE:3>FT4<QSL_RCVD:1>Y<EOR>").unwrap();
    let filtered = rows(replay(dir.path(), "FT4", "jt9", &iq).args([
        "--first-heard",
        "dxcc",
        "--cq-only",
        "--decode-info",
        "--slice-info",
        "--awards-adif",
        "test.adi",
        "--dx-info",
    ]));
    assert_eq!(filtered.len(), 1);
    assert_eq!(filtered[0]["message"], "CQ K2ABC FN31");
    assert_eq!(filtered[0]["award"], "confirmed");
    assert_eq!(filtered[0]["dx"]["prefix"], "K");
    assert_eq!(filtered[0]["slice"], r#"RX "A""#);
    assert!(filtered[0].get("vucc").is_none());
}

#[test]
fn cw_replay_preserves_word_spaces_and_character_timing() {
    let dir = tempfile::tempdir().unwrap();
    let mut iq = vec![0; 48_000 * 4];
    // C and Q at 20 WPM, with seven silent dits between words.
    let keyed = b"###.#.###.#.......###.###.#.###";
    for (n, pair) in iq.as_chunks_mut::<4>().0.iter_mut().skip(6000).enumerate() {
        if keyed.get(n / 720) == Some(&b'#') {
            let phase = std::f64::consts::TAU * 700.0 * n as f64 / 12_000.0;
            pair[..2].copy_from_slice(&((phase.cos() * 15_000.0) as i16).to_le_bytes());
            pair[2..].copy_from_slice(&((phase.sin() * 15_000.0) as i16).to_le_bytes());
        }
    }
    let mut command = replay(dir.path(), "CW", "cw", &iq);
    let records = rows(&mut command);
    assert_eq!(records.len(), 3, "{records:?}");
    for (row, text) in records.iter().zip(["C", " ", "Q"]) {
        assert_eq!(row["kind"], "cw");
        assert_eq!(row["message"], text);
        assert!(row["df_hz"].as_u64().unwrap().abs_diff(700) <= 2);
        assert!(row["confidence"].as_f64().unwrap() > 0.0);
        assert!(row["mark_start_utc"].as_str().unwrap().ends_with('Z'));
    }
    let grouped = rows(replay(dir.path(), "CW", "cw", &iq).arg("--text-lines"));
    assert_eq!(grouped.len(), 1);
    assert_eq!(grouped[0]["message"], "C Q");
    assert_eq!(grouped[0]["mark_start_utc"], records[0]["mark_start_utc"]);
}

#[test]
fn rtty_replay_keeps_each_line_break_in_its_own_record() {
    let dir = tempfile::tempdir().unwrap();
    let mut iq = Vec::new();
    let mut phase = 0.0_f64;
    let mut tone = |mark: bool, samples: usize| {
        let hz = if mark { 1585.0 } else { 1415.0 };
        for _ in 0..samples {
            phase += std::f64::consts::TAU * hz / 12_000.0;
            for sample in [phase.cos(), phase.sin()] {
                iq.extend_from_slice(&((sample * 15000.0) as i16).to_le_bytes());
            }
        }
    };
    // 264 samples per bit. Baudot letters shift, C, Q, CR, LF.
    tone(true, 14 * 264);
    for code in [31, 14, 23, 8, 2] {
        tone(false, 264);
        for bit in 0..5 {
            tone(code & (1 << bit) != 0, 264);
        }
        tone(true, 396);
    }
    tone(true, 14 * 264);
    let mut command = replay(dir.path(), "RTTY", "rtty", &iq);
    let records = rows(command.arg("--dx-info"));
    assert_eq!(records.len(), 4, "{records:?}");
    for (i, text) in ["C", "Q", "\r", "\n"].into_iter().enumerate() {
        let row = &records[i];
        assert_eq!(row["kind"], "text");
        assert_eq!(row["message"], text);
        assert_eq!(row["fragment_index"], i);
        assert_eq!(row["segment"], 1);
        assert!(row.get("dx").is_none());
    }
    let grouped = rows(replay(dir.path(), "RTTY", "rtty", &iq).arg("--text-lines"));
    assert_eq!(grouped.len(), 1);
    assert_eq!(grouped[0]["message"], "CQ");
    assert_eq!(grouped[0]["fragment_index"], 1);
    let closed_pipe = || {
        let (reader, writer) = std::io::pipe().unwrap();
        drop(reader);
        writer
    };
    let no_stderr = command.stderr(closed_pipe()).output().unwrap();
    assert!(no_stderr.status.success(), "{no_stderr:?}");
    assert_eq!(no_stderr.stdout.iter().filter(|&&b| b == b'\n').count(), 4);
    let closed = command
        .stderr(std::process::Stdio::piped())
        .stdout(closed_pipe())
        .output()
        .unwrap();
    assert!(closed.status.success(), "{closed:?}");
}

#[test]
fn quiet_replay_has_only_stderr() {
    let dir = tempfile::tempdir().unwrap();
    let output = replay(dir.path(), "RTTY", "rtty", &[0; 4096])
        .arg("--jsonl")
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    assert!(output.stdout.is_empty());
    assert!(String::from_utf8_lossy(&output.stderr).contains("SWL: decoded 0 slots"));
}

#[cfg(unix)]
#[test]
fn js8_replay_distinguishes_partial_from_complete_without_raw_frames() {
    let dir = tempfile::tempdir().unwrap();
    let script = |name: &str, body: &str| {
        let path = dir.path().join(name);
        test_script::write(&path, format!("#!/bin/sh\n{body}\n"));
        path
    };
    let decoder = script(
        "js8",
        r#"if test "$1" = "-h"; then
    echo 'Reads data from *.wav files. --js8 --sub-mode --syncStats'
elif test "$3" = A; then
    echo '120000  12  0.0 1500 A  tYuMzodwMXfN         1   '
    echo '<DecodeFinished> 1'
else
    echo '120000  12  0.0 1500 B  tYuMzodwMXfN         5   '
    echo '120000  12  0.0 1700 B  uYuMzodwMXfN         7   '
    echo '<DecodeFinished> 2'
fi"#,
    );
    let text = script(
        "text",
        r#"if test "$1" = "--version"; then
    echo 'tdigi-js8-text 2.2.0 protocol 2'
elif test "$*" = "1 0 tYuMzodwMXfN"; then
    printf '%s' '{"kind":4,"message":"HELLO WORLD THIS IS A ","compound":"","from":"","to":"","command":"","extra":"","checksum":0,"cq":false}'
else
    echo '{"kind":4,"message":"HELLO","compound":"","from":"","to":"","command":"","extra":"","checksum":0,"cq":false}'
fi"#,
    );
    let mut command = replay(dir.path(), "JS8Fast", "js8call", &vec![0; 10 * 12_000 * 4]);
    command
        .env("TDIGI_JS8", decoder)
        .env("TDIGI_JS8_TEXT", text);
    command.arg("--decode-info");
    let mut records = rows(&mut command);
    assert_eq!(records.len(), 2);
    records.sort_by_key(|row| row["df_hz"].as_u64());
    for (i, partial) in [true, false].into_iter().enumerate() {
        let row = &records[i];
        assert_eq!(row["mode"], "JS8Call");
        assert_eq!(row["profile"], "Fast");
        assert_eq!(row["js8_speed"], "B");
        assert_eq!(row["js8_frames"], 1);
        assert_eq!(row["partial"], partial);
        assert_eq!(row["low_confidence"], partial);
        assert_eq!(row["message"], "HELLO");
        assert!(!row.to_string().contains("YuMzodwMXfN"));
        assert!(row.get("dx").is_none());
    }
}

#[cfg(unix)]
#[test]
fn station_and_dx_call_resolve_before_json_and_awards() {
    let dir = tempfile::tempdir().unwrap();
    let mut fixture = replay_fixture(dir.path(), "FT8", "jt9", &vec![0; 180_000 * 4]);
    let config = dir.path().join("test.yaml");
    let yaml = fs::read_to_string(&config).unwrap();
    fs::write(
        config,
        format!("station: {{call: PA9XYZ, tz: UTC}}\n{yaml}"),
    )
    .unwrap();
    fs::write(
        dir.path().join("test.adi"),
        "<CALL:5>G4ABC<QSO_DATE:8>20261209<TIME_ON:4>1200<BAND:3>20m<MODE:3>FT8<QSL_RCVD:1>Y<EOR>",
    )
    .unwrap();

    // WSJT-X ft8code "<PA9XYZ> <G4ABC> 580256 KP40HU".
    let bits = "10000111101100101010110110010100110110001000000000101010111011110110111100101";
    let decoder = dir.path().join("decoder");
    test_script::write(
        &decoder,
        format!(
            "#!/bin/sh\necho '120000 -12 -0.2 1200 ~  {:<37}    {bits}'\necho '<DecodeFinished> 0 1 0'\n",
            "<...> <...> 580256 KP40HU"
        ),
    );
    fixture
        .env("XDG_CACHE_HOME", dir.path())
        .arg("--jt9")
        .arg(decoder);
    let result = rows(fixture.args([
        "--dx-call",
        "g4abc",
        "--dx-info",
        "--awards-adif",
        "test.adi",
    ]));
    assert_eq!(result.len(), 1);
    assert_eq!(result[0]["message"], "<PA9XYZ> <G4ABC> 580256 KP40HU");
    assert_eq!(result[0]["dx"]["call"], "G4ABC");
    assert_eq!(result[0]["dx"]["dxcc"], "England");
    assert_eq!(result[0]["award"], "confirmed");
}
