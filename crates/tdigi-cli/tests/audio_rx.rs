#[allow(dead_code)]
mod support;

use hound::{SampleFormat, WavReader, WavSpec, WavWriter};
use std::{path::Path, process::Command};
use tdigi_core::{
    Cancel, Result, Session,
    config::Slice,
    decoder::Mode,
    radio::{
        CentreProvenance,
        audio::AudioDecodeSource,
        interfaces::{AudioBlock, AudioSource, ReceiverId},
        multichannel::{ChannelEvent, ChannelIdentity, DecodeChannel, run_channels},
    },
    session::SessionEvent,
};
use time::macros::datetime;

struct FixtureAudio {
    samples: Vec<f32>,
    position: usize,
}

const FT4_WAV: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/ft4-first.wav");

fn ft4_pcm() -> Vec<i16> {
    let mut wav = WavReader::open(FT4_WAV).unwrap();
    let mut samples = wav
        .samples::<i16>()
        .collect::<hound::Result<Vec<_>>>()
        .unwrap();
    samples.resize(Mode::Ft4.frames_per_slot(), 0);
    samples
}

fn ft4_audio() -> Vec<f32> {
    ft4_pcm()
        .into_iter()
        .map(|s| f32::from(s) / 32768.0)
        .collect()
}

#[test]
fn two_audio_receivers_decode_independent_bands() {
    let samples = ft4_audio();
    let decoder = support::executable("TDIGI_JT9", "jt9");
    let channels = [("main", 14_080_000), ("sub", 7_047_500)]
        .into_iter()
        .map(|(receiver, dial)| {
            let audio = FixtureAudio {
                samples: samples.clone(),
                position: 0,
            };
            let source = AudioDecodeSource::new(
                Box::new(audio),
                dial,
                datetime!(2026-12-04 12:00 UTC),
                CentreProvenance::Verified,
                false,
            )
            .unwrap();
            let slice = Slice {
                name: format!("{receiver}:ft4"),
                mode: Mode::Ft4,
                decoder: "jt9".into(),
                offset_hz: 0,
            };
            let session = Session::new_multi(Box::new(source), &[slice], &decoder).unwrap();
            DecodeChannel {
                identity: ChannelIdentity {
                    radio_id: "ic7760".into(),
                    receiver_id: ReceiverId(receiver.into()),
                    channel_id: receiver.into(),
                },
                session,
            }
        })
        .collect();
    let mut records = Vec::new();
    run_channels(channels, &Cancel::new(), |event| match event {
        ChannelEvent::Event {
            identity,
            event: SessionEvent::Decode(tdigi_core::session::ReceiveRecord::Digital(record)),
        } => records.push((identity.receiver_id.0, record)),
        ChannelEvent::Finished {
            result: Err(error), ..
        } => panic!("receiver failed: {error}"),
        _ => {}
    })
    .unwrap();
    assert!(records.iter().any(|(receiver, record)| receiver == "main"
        && record.dial_hz == 14_080_000
        && record.message == "CQ K2ABC FN31"));
    assert!(records.iter().any(|(receiver, record)| receiver == "sub"
        && record.dial_hz == 7_047_500
        && record.message == "CQ K2ABC FN31"));
}

#[test]
fn cat_change_preserves_only_ft4_slots_finished_before_the_read() {
    use tdigi_core::{
        radio::RetuneOutcome,
        source::{IqBlock, IqSource, SourceInfo},
    };

    struct Tracked {
        info: SourceInfo,
        first: Option<IqBlock>,
        crossing: Option<IqBlock>,
    }

    impl IqSource for Tracked {
        fn info(&self) -> SourceInfo {
            self.info
        }
        fn is_audio(&self) -> bool {
            true
        }
        fn tracks_dial(&self) -> bool {
            true
        }
        fn read_block(&mut self, _: &Cancel) -> Result<Option<IqBlock>> {
            Ok(self.first.take().or_else(|| self.crossing.take()))
        }
        fn poll_dial(&mut self) -> Result<Option<RetuneOutcome>> {
            if self.crossing.is_some() || self.info.rf_center_hz == 7_047_500 {
                return Ok(None);
            }
            self.info.rf_center_hz = 7_047_500;
            self.info.start_utc += time::Duration::seconds(15);
            Ok(Some(RetuneOutcome {
                info: self.info,
                provenance: CentreProvenance::Verified,
                discarded_samples: 0,
            }))
        }
    }

    let start = datetime!(2026-12-04 12:00 UTC);
    let slice = Slice {
        name: "ft4".into(),
        mode: Mode::Ft4,
        decoder: "jt9".into(),
        offset_hz: 0,
    };
    let jt9 = support::executable("TDIGI_JT9", "jt9");
    for count in [90_000, 89_999] {
        let mut first = IqBlock {
            first_index: 0,
            samples: ft4_audio().into_iter().map(Into::into).collect(),
        };
        first.samples.resize(count, Default::default());
        let source = Tracked {
            info: SourceInfo {
                rate_hz: 12_000,
                rf_center_hz: 14_080_000,
                start_utc: start,
            },
            first: Some(first),
            crossing: Some(IqBlock {
                first_index: count as u64,
                samples: vec![Default::default(); 1024],
            }),
        };
        let session =
            Session::new_multi(Box::new(source), std::slice::from_ref(&slice), &jt9).unwrap();
        let mut messages = Vec::new();
        let stats = session
            .run(&Cancel::new(), |d| {
                messages.push((d.slot_utc, d.dial_hz, d.message))
            })
            .unwrap();
        if count == 90_000 {
            assert_eq!(messages, [(start, 14_080_000, "CQ K2ABC FN31".to_owned())]);
        } else {
            assert!(messages.is_empty());
        }
        assert_eq!(stats.captured_samples, count as u64);
        assert_eq!(stats.slots_dropped, 0);
        assert_eq!(stats.slots_failed_by_slice["ft4"], 0);
    }
}

impl AudioSource for FixtureAudio {
    fn rate_hz(&self) -> u32 {
        12_000
    }
    fn read_audio(&mut self, cancel: &Cancel) -> Result<Option<AudioBlock>> {
        if cancel.is_cancelled() || self.position == self.samples.len() {
            return Ok(None);
        }
        let first = self.position;
        self.position = (first + 1_379).min(self.samples.len());
        Ok(Some(AudioBlock {
            first_index: first as u64,
            samples: self.samples[first..self.position].to_vec(),
        }))
    }
}

#[test]
fn ft4_audio_source_reaches_the_real_decoder() {
    let audio = FixtureAudio {
        samples: ft4_audio(),
        position: 0,
    };
    let source = AudioDecodeSource::new(
        Box::new(audio),
        14_080_000,
        datetime!(2026-12-04 12:00 UTC),
        CentreProvenance::Verified,
        false,
    )
    .unwrap();
    let slice = Slice {
        name: "ft4".into(),
        mode: Mode::Ft4,
        decoder: "jt9".into(),
        offset_hz: 0,
    };
    let decoder = support::executable("TDIGI_JT9", "jt9");
    let session = Session::new_multi(Box::new(source), &[slice], &decoder).unwrap();
    let mut records = Vec::new();
    session
        .run_observed(
            &Cancel::new(),
            |record| records.push(record),
            |diagnostic| panic!("unexpected diagnostic: {diagnostic:?}"),
            Some(&mut |_, _| panic!("audio must not produce an IQ spectrum")),
        )
        .unwrap();
    assert!(
        records
            .iter()
            .any(|record| record.message == "CQ K2ABC FN31"
                && record.dial_hz == 14_080_000
                && record.df_hz.abs_diff(1_500) <= 4),
        "{records:?}"
    );
}

fn wav_cli(path: &Path, start: &str, mode: &str) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_tdigi"));
    command.args(["m1", "replay-wav", "--wav"]).arg(path).args([
        "--dial-hz",
        "14080000",
        "--start-utc",
        start,
        "--mode",
        mode,
    ]);
    command
}

fn write_ft4(path: &Path, rate: u32) {
    let (sample_format, bits_per_sample) = match rate {
        12_000 => (SampleFormat::Int, 16),
        48_000 => (SampleFormat::Float, 32),
        _ => panic!("unexpected fixture rate {rate}"),
    };
    let spec = WavSpec {
        sample_rate: rate,
        sample_format,
        bits_per_sample,
        channels: 1,
    };
    let mut wav = WavWriter::create(path, spec).unwrap();
    if spec.sample_format == SampleFormat::Int {
        for sample in ft4_pcm() {
            wav.write_sample(sample).unwrap();
        }
    } else {
        for sample in ft4_audio().into_iter().flat_map(|s| [s; 4]) {
            wav.write_sample(sample).unwrap();
        }
    }
    wav.finalize().unwrap();
}

#[test]
fn replay_wav_decodes_pcm_and_float_at_the_recorded_rate() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("recorded audio.wav");
    let jt9 = support::executable("TDIGI_JT9", "jt9");
    for (rate, start, utc) in [
        (12_000, support::START, support::START),
        (
            48_000,
            "2026-12-04T20:00:07.5+08:00",
            "2026-12-04T12:00:07.5Z",
        ),
    ] {
        write_ft4(&path, rate);
        let mut command = wav_cli(&path, start, "ft4");
        if rate == 48_000 {
            command.args([
                "--dx-info",
                "--own-grid",
                "OJ11",
                "--disable-mode",
                "ft8",
                "--slice-status",
                "--receiver-status",
            ]);
        }
        let output = command.arg("--jt9").arg(&jt9).output().unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{stderr}");
        assert!(
            stderr.contains(&format!("rate={rate} Hz dial=14080000 Hz mode=FT4")),
            "{stderr}"
        );
        assert!(
            stderr.contains("SWL: decoded 1 slots, dropped 0"),
            "{stderr}"
        );
        let stdout = String::from_utf8(output.stdout).unwrap();
        let fields: Vec<_> = stdout.split_whitespace().collect();
        assert!(fields.len() >= 8, "{stdout} {stderr}");
        assert_eq!(fields[0], utc, "{stdout}");
        assert!(fields[3].parse::<u32>().unwrap().abs_diff(1500) <= 4);
        assert_eq!(&fields[4..8], ["FT4", "CQ", "K2ABC", "FN31"]);
        if rate == 48_000 {
            assert!(stderr.contains("receiver status: receiver=1 source=file state=opened readback=fileMetadata rf_center_hz=14080000 rate_hz=48000 timing=fileUtc"), "{stderr}");
            assert!(stderr.contains("slice status: \"1\" FT4 "), "{stderr}");
            assert!(!stderr.contains("recorded audio.wav"), "{stderr}");
            assert!(stdout.contains(" call=K2ABC "), "{stdout}");
        } else {
            assert_eq!(fields.len(), 8, "{stdout}");
        }
    }
}

#[test]
fn replay_wav_decodes_a_complete_ft8_simulator_recording() {
    let dir = tempfile::tempdir().unwrap();
    let simulator = Command::new(support::executable("TDIGI_FT8SIM", "ft8sim"))
        .current_dir(dir.path())
        .env("LC_ALL", "C")
        .args(["CQ K1ABC FN42", "1200", "0", "0", "0", "1", "99"])
        .output()
        .unwrap();
    assert!(simulator.status.success(), "{simulator:?}");
    let path = dir.path().join("000000_000001.wav");
    let output = wav_cli(&path, support::START, "FT8")
        .arg("--jt9")
        .arg(support::executable("TDIGI_JT9", "jt9"))
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(output.status.success(), "{stderr}");
    assert!(
        stderr.contains("SWL: decoded 1 slots, dropped 0"),
        "{stderr}"
    );
    assert!(stdout.starts_with(support::START), "{stdout}");
    assert!(
        stdout.trim_end().ends_with(" FT8 CQ K1ABC FN42"),
        "{stdout}"
    );
}

#[test]
fn replay_wav_decodes_only_complete_slots_before_a_bad_sample() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("bad sample.wav");
    let jt9 = support::executable("TDIGI_JT9", "jt9");
    let mut audio = ft4_audio();
    // Allow the resampler to deliver the first slot before the read error.
    audio.resize(95_000, 0.0);
    let spec = WavSpec {
        sample_rate: 12_000,
        sample_format: SampleFormat::Float,
        bits_per_sample: 32,
        channels: 1,
    };
    for (start, prefix, tail) in [
        (support::START, 89_999, 0),
        (support::START, 95_000, 0),
        // The first sample after the 1 ms skip is bad. The following slot must be ignored.
        ("2026-12-04T11:59:59.999Z", 12, 90_000),
    ] {
        let mut wav = WavWriter::create(&path, spec).unwrap();
        for &sample in audio[..prefix]
            .iter()
            .chain(&[f32::NAN])
            .chain(&audio[..tail])
        {
            wav.write_sample(sample).unwrap();
        }
        wav.finalize().unwrap();
        let output = wav_cli(&path, start, "ft4")
            .arg("--jt9")
            .arg(&jt9)
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8(output.stdout).unwrap();
        assert!(!output.status.success(), "{stderr}");
        assert!(
            stderr.contains("WAV samples must be finite and between -1 and 1"),
            "{stderr}"
        );
        assert!(!stderr.contains("SWL: decoded"), "{stderr}");
        if prefix == 95_000 {
            assert_eq!(stdout.lines().count(), 1, "{stdout} {stderr}");
            assert!(stdout.starts_with(support::START), "{stdout}");
            assert!(
                stdout.trim_end().ends_with(" FT4 CQ K2ABC FN31"),
                "{stdout}"
            );
        } else {
            assert!(stdout.is_empty(), "{stdout}");
        }
    }
}

#[test]
fn replay_wav_keeps_a_full_slot_after_six_leading_source_frames() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("unaligned.wav");
    let jt9 = support::executable("TDIGI_JT9", "jt9");
    let spec = WavSpec {
        sample_rate: 48_000,
        sample_format: SampleFormat::Int,
        bits_per_sample: 16,
        channels: 1,
    };
    // 125 µs is six recorded frames but only one and a half decoder frames.
    for (length, expected) in [(360_005, 0), (360_006, 1)] {
        let mut wav = WavWriter::create(&path, spec).unwrap();
        let slot = ft4_pcm().into_iter().flat_map(|s| [s; 4]);
        for sample in std::iter::repeat_n(0, 6).chain(slot).take(length) {
            wav.write_sample(sample).unwrap();
        }
        wav.finalize().unwrap();
        let output = wav_cli(&path, "2026-12-04T11:59:59.999875Z", "ft4")
            .arg("--jt9")
            .arg(&jt9)
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8(output.stdout).unwrap();
        assert!(output.status.success(), "{stderr}");
        assert!(
            stderr.contains(&format!("decoded {expected} slots, dropped 0")),
            "{stderr}"
        );
        if expected == 0 {
            assert!(stdout.is_empty(), "{stdout}");
        } else {
            assert!(stdout.starts_with("2026-12-04T12:00:00Z "), "{stdout}");
            assert!(stdout.contains("FT4 CQ K2ABC FN31"), "{stdout}");
        }
    }
}

#[test]
fn replay_wav_discards_partial_slots_at_both_ends() {
    let dir = tempfile::tempdir().unwrap();
    let padded = dir.path().join("one slot.wav");
    write_ft4(&padded, 12_000);
    for (path, mode, start) in [
        (Path::new(FT4_WAV), "ft4", support::START),
        (padded.as_path(), "ft4", "2026-12-04T12:00:00.000000001Z"),
        (padded.as_path(), "ft8", support::START),
    ] {
        let output = wav_cli(path, start, mode)
            .arg("--jt9")
            .arg(env!("CARGO_BIN_EXE_tdigi"))
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            output.status.success() && output.stdout.is_empty(),
            "{stderr}"
        );
        assert!(stderr.contains("SWL: decoded 0 slots"), "{stderr}");
    }
}

#[test]
fn replay_wav_validates_time_and_mode_before_decoding() {
    let cases: [(&str, &[&str], &str); 8] = [
        ("2026-12-04T12:00:00", &[], "RFC 3339"),
        ("0000-01-01T00:00:00+01:00", &[], "outside the UTC range"),
        ("9999-12-31T23:59:59Z", &[], "beyond the UTC range"),
        (
            support::START,
            &["--disable-mode", "ft4"],
            "No enabled decoder slices",
        ),
        (support::START, &["--offset", "1"], "--offset"),
        (support::START, &["--config", "missing.yaml"], "--config"),
        (
            support::START,
            &["--rigctld", "127.0.0.1:4532"],
            "--rigctld",
        ),
        (support::START, &["--own-grid", "bad"], "Maidenhead"),
    ];
    for (start, extra, error) in cases {
        let output = wav_cli(Path::new(FT4_WAV), start, "ft4")
            .args(extra)
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            !output.status.success() && output.stdout.is_empty() && stderr.contains(error),
            "{stderr}"
        );
    }
}

#[test]
fn replay_wav_rejects_invalid_dials_and_modes() {
    for (dial, mode, flag) in [
        ("0", "ft4", "--dial-hz"),
        ("9223372036854775807", "ft4", "--dial-hz"),
        ("14080000", "cw", "--mode"),
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_tdigi"))
            .args(["m1", "replay-wav", "--wav", FT4_WAV, "--dial-hz", dial])
            .args(["--start-utc", support::START, "--mode", mode])
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(2), "{stderr}");
        assert!(stderr.contains(flag), "{stderr}");
    }
}

#[cfg(unix)]
#[test]
fn replay_wav_rejects_fifo_without_a_writer() {
    use std::{
        process::Stdio,
        time::{Duration, Instant},
    };
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("pipe.wav");
    assert!(
        Command::new("mkfifo")
            .arg(&path)
            .status()
            .unwrap()
            .success()
    );
    let mut child = wav_cli(&path, support::START, "ft4")
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while child.try_wait().unwrap().is_none() {
        if Instant::now() >= deadline {
            child.kill().unwrap();
            child.wait().unwrap();
            panic!("replay-wav waited for a FIFO writer");
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let output = child.wait_with_output().unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        !output.status.success() && stderr.contains("regular file"),
        "{stderr}"
    );
}

#[test]
fn replay_wav_udp_marks_the_decode_as_off_air_and_closes() {
    use tdigi_core::wsjt_udp::{encode, parse_decode};

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("slot.wav");
    write_ft4(&path, 12_000);
    let listener = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    listener
        .set_read_timeout(Some(std::time::Duration::from_secs(2)))
        .unwrap();
    let output = wav_cli(&path, support::START, "ft4")
        .args([
            "--jsonl",
            "--slice-info",
            "--depth",
            "normal",
            "--wsjtx-udp",
        ])
        .arg(listener.local_addr().unwrap().to_string())
        .arg("--jt9")
        .arg(support::executable("TDIGI_JT9", "jt9"))
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let row: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(row["message"], "CQ K2ABC FN31");
    assert_eq!(row["provenance"], "replay");
    assert_eq!(row["dial_hz"], 14_080_000);
    let df = row["df_hz"].as_i64().unwrap();
    assert!(df.abs_diff(1500) <= 4);
    assert_eq!(row["rf_hz"], 14_080_000 + df);
    let mut decoded = Vec::new();
    let mut buf = [0; 2048];
    loop {
        let len = listener.recv(&mut buf).unwrap();
        let packet = &buf[..len];
        match u32::from_be_bytes(packet[8..12].try_into().unwrap()) {
            encode::HEARTBEAT | encode::STATUS => {}
            encode::DECODE => {
                let decode = parse_decode(packet).unwrap().unwrap();
                assert_eq!(decode.off_air, Some(true));
                assert_eq!(decode.mode.to_string(), "FT4");
                decoded.push(decode.message);
            }
            encode::CLOSE => break,
            kind => panic!("unexpected WSJT-X packet {kind}"),
        }
    }
    assert_eq!(decoded, ["CQ K2ABC FN31"]);
}

fn session_dir(root: &Path) -> std::path::PathBuf {
    std::fs::read_dir(root)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path()
}

#[test]
fn record_ft4_and_decode_the_saved_audio() {
    let tmp = tempfile::tempdir().unwrap();
    let input = tmp.path().join("input.wav");
    let root = tmp.path().join("sessions");
    write_ft4(&input, 12_000);
    let out = wav_cli(&input, support::START, "ft4")
        .args(["--own-grid", "OJ11", "--record"])
        .arg(&root)
        .arg("--jt9")
        .arg(support::executable("TDIGI_JT9", "jt9"))
        .output()
        .unwrap();
    assert!(out.status.success(), "{:?}", out);
    let dir = session_dir(&root);
    let log = std::fs::read_to_string(dir.join("ALL.TXT")).unwrap();
    let fields = log.split_whitespace().collect::<Vec<_>>();
    assert_eq!(&fields[..4], ["261204_120000", "14.080000", "Rx", "FT4"]);
    assert_eq!(&fields[7..], ["CQ", "K2ABC", "FN31"]);
    let csv = std::fs::read_to_string(dir.join("decodes.csv")).unwrap();
    let row = csv.lines().nth(1).unwrap().split(',').collect::<Vec<_>>();
    assert_eq!(&row[..2], [support::START, "FT4"]);
    assert!(row[2].parse::<u32>().unwrap().abs_diff(14_081_500) <= 4);
    assert_eq!(
        &row[5..],
        [
            "\"CQ K2ABC FN31\"",
            "K2ABC",
            "FN31",
            "\"United States\"",
            "15217"
        ]
    );
    let meta: serde_json::Value =
        serde_json::from_slice(&std::fs::read(dir.join("session.json")).unwrap()).unwrap();
    assert_eq!(meta["source"]["type"], "wav");
    assert_eq!(meta["audio_start_utc"]["ft4"], support::START);
    assert_eq!(meta["audio_dial_hz"]["ft4"], 14_080_000);
    assert_eq!(meta["receive_plan"][0]["mode"], "FT4");
    assert_eq!(meta["dropped_writes"], 0);
    for key in ["start_utc", "end_utc"] {
        time::OffsetDateTime::parse(
            meta[key].as_str().unwrap(),
            &time::format_description::well_known::Rfc3339,
        )
        .unwrap();
    }
    let path = dir.join(meta["audio"]["ft4"].as_str().unwrap());
    let wav = WavReader::open(&path).unwrap();
    assert_eq!(wav.spec().sample_rate, 12000);
    assert_eq!(wav.duration(), 90000);
    let replay = wav_cli(&path, support::START, "ft4")
        .arg("--jt9")
        .arg(support::executable("TDIGI_JT9", "jt9"))
        .output()
        .unwrap();
    assert!(
        String::from_utf8_lossy(&replay.stdout).contains("CQ K2ABC FN31"),
        "{replay:?}"
    );
    assert!(!dir.join("iq-1.sigmf-data").exists());
}

#[cfg(target_os = "linux")]
#[test]
fn non_utf8_wav_path_is_reported_before_creating_recording_files() {
    use std::{ffi::OsStr, os::unix::ffi::OsStrExt};
    let tmp = tempfile::tempdir().unwrap();
    let wav = tmp.path().join(OsStr::from_bytes(b"replay-\xff.wav"));
    std::fs::copy(FT4_WAV, &wav).unwrap();
    let root = tmp.path().join("recordings");
    let output = wav_cli(&wav, support::START, "ft4")
        .arg("--record")
        .arg(&root)
        .arg("--jt9")
        .arg(support::executable("TDIGI_JT9", "jt9"))
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    assert!(String::from_utf8_lossy(&output.stderr).contains("UTF-8 WAV path"));
    assert!(!root.exists());
}

#[test]
fn oversized_session_metadata_does_not_prevent_a_new_recording() {
    use std::fs;
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let broken = root.join("bad");
    fs::create_dir(&broken).unwrap();
    fs::write(broken.join(".recording"), []).unwrap();
    fs::File::create(broken.join("session.json"))
        .unwrap()
        .set_len(8 * 1024 * 1024 + 1)
        .unwrap();
    let output = wav_cli(Path::new(FT4_WAV), support::START, "ft4")
        .arg("--record")
        .arg(root)
        .arg("--jt9")
        .arg(support::executable("TDIGI_JT9", "jt9"))
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    assert!(String::from_utf8_lossy(&output.stderr).contains("8 MiB"));
    assert!(broken.join(".recording").exists());
    let dir = fs::read_dir(root)
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|p| p != &broken)
        .unwrap();
    assert!(!dir.join(".recording").exists());
    assert!(WavReader::open(dir.join("audio-1.wav")).unwrap().duration() > 0);
}

#[test]
fn killed_capture_recovers_uncheckpointed_audio_on_restart() {
    use std::{
        fs, thread,
        time::{Duration, Instant},
    };
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("sessions");
    fs::create_dir(&root).unwrap();
    let input = tmp.path().join("long.wav");
    let mut writer = WavWriter::create(
        &input,
        WavSpec {
            channels: 1,
            sample_rate: 12000,
            bits_per_sample: 16,
            sample_format: SampleFormat::Int,
        },
    )
    .unwrap();
    for sample in ft4_pcm().into_iter().cycle().take(90_000 * 40) {
        writer.write_sample(sample).unwrap();
    }
    writer.finalize().unwrap();
    let mut child = wav_cli(&input, support::START, "ft4")
        .arg("--record")
        .arg(&root)
        .arg("--jt9")
        .arg(support::executable("TDIGI_JT9", "jt9"))
        .spawn()
        .unwrap();
    let start = Instant::now();
    let dir = loop {
        if let Some(Ok(entry)) = fs::read_dir(&root).unwrap().next() {
            let dir = entry.path();
            if fs::read_to_string(dir.join("decodes.csv"))
                .is_ok_and(|s| s.contains("CQ K2ABC FN31"))
            {
                break dir;
            }
        }
        if start.elapsed() > Duration::from_secs(30) || child.try_wait().unwrap().is_some() {
            let _ = child.kill();
            let _ = child.wait();
            panic!("No decode before timeout or process exit");
        }
        thread::sleep(Duration::from_millis(10));
    };
    tdigi_core::recording::recover(&root).unwrap();
    assert!(dir.join(".recording").exists());
    child.kill().unwrap();
    child.wait().unwrap();
    let path = dir.join("audio-1.wav");
    let len = fs::metadata(&path).unwrap().len();
    assert!(len >= 180044);
    let retry = wav_cli(Path::new(FT4_WAV), support::START, "ft4")
        .arg("--record")
        .arg(&root)
        .arg("--jt9")
        .arg(support::executable("TDIGI_JT9", "jt9"))
        .output()
        .unwrap();
    assert!(retry.status.success(), "{retry:?}");
    assert_eq!(
        u64::from(WavReader::open(path).unwrap().duration()),
        (len - 44) / 2
    );
    let meta: serde_json::Value =
        serde_json::from_slice(&fs::read(dir.join("session.json")).unwrap()).unwrap();
    assert_eq!(meta["interrupted"], true);
    assert!(meta["end_utc"].is_string());
    assert!(!dir.join(".recording").exists());
    assert!(
        fs::read_to_string(dir.join("ALL.TXT"))
            .unwrap()
            .contains("CQ K2ABC FN31")
    );
}

#[test]
fn iq_requires_opt_in_and_preserves_signed_complex_samples() {
    let tmp = tempfile::tempdir().unwrap();
    let input = tmp.path().join("tone.cf32");
    let pair = [0.25f32, -0.5f32]
        .into_iter()
        .flat_map(f32::to_le_bytes)
        .collect::<Vec<_>>();
    std::fs::write(&input, pair.repeat(12_000)).unwrap();
    for raw in [false, true] {
        let root = tmp.path().join(raw.to_string());
        let mut command = Command::new(env!("CARGO_BIN_EXE_tdigi"));
        command
            .args(["m1", "replay", "--iq"])
            .arg(&input)
            .args([
                "--format",
                "cf32le",
                "--rate",
                "12000",
                "--center",
                "14074000",
                "--offset",
                "0",
                "--start-utc",
                support::START,
                "--jt9",
            ])
            .arg(support::executable("TDIGI_JT9", "jt9"))
            .arg("--record")
            .arg(&root);
        if raw {
            command.arg("--record-iq");
        }
        let output = command.output().unwrap();
        assert!(output.status.success(), "{output:?}");
        let dir = session_dir(&root);
        let data = dir.join("iq-1.sigmf-data");
        assert_eq!(data.exists(), raw);
        if raw {
            assert_eq!(std::fs::read(data).unwrap(), [0, 32, 0, 192].repeat(12_000));
            let meta: serde_json::Value =
                serde_json::from_slice(&std::fs::read(dir.join("iq-1.sigmf-meta")).unwrap())
                    .unwrap();
            assert_eq!(meta["global"]["core:datatype"], "ci16_le");
            assert_eq!(meta["global"]["core:sample_rate"], 12000);
            assert_eq!(meta["captures"][0]["core:frequency"], 14074000);
        }
    }
}
