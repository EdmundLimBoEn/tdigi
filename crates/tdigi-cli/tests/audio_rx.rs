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
            command.args(["--dx-info", "--own-grid", "OJ11", "--disable-mode", "ft8"]);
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
            assert!(stdout.contains(" call=K2ABC "), "{stdout}");
        } else {
            assert_eq!(fields.len(), 8, "{stdout}");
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
    let cases: [(&str, &[&str], &str); 5] = [
        ("2026-12-04T12:00:00", &[], "RFC 3339"),
        ("0000-01-01T00:00:00+01:00", &[], "outside the UTC range"),
        ("9999-12-31T23:59:59Z", &[], "beyond the UTC range"),
        (
            support::START,
            &["--disable-mode", "ft4"],
            "No enabled decoder slices",
        ),
        (support::START, &["--offset", "1"], "--offset"),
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
