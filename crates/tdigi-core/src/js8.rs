//! JS8Call 2.2 WAV receive backend and conservative, per-slice frame assembly.
use crate::{
    Cancel, Decode, Result,
    decoder::{Mode, Provenance, resolve_executable, run_decoder},
    slice::AUDIO_RATE_HZ,
    slot::Slot,
};
use std::{
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};
use tempfile::TempDir;
use time::{OffsetDateTime, UtcOffset};

const TIMEOUT: Duration = Duration::from_secs(30);

fn executable(env: &str, default: &str) -> Result<PathBuf> {
    resolve_executable(Path::new(
        &std::env::var_os(env).unwrap_or_else(|| default.into()),
    ))
}

pub fn available() -> bool {
    executable("TDIGI_JS8", "js8").is_ok() && executable("TDIGI_JS8_TEXT", "tdigi-js8-text").is_ok()
}

#[derive(Debug)]
struct Frame {
    decode: Decode,
    token: String,
    flags: u8,
}

fn parse(
    stdout: &str,
    utc: OffsetDateTime,
    slice: &str,
    dial_hz: i64,
    mode: Mode,
) -> Result<Vec<Frame>> {
    let stamp = utc.format(time::macros::format_description!("[hour][minute][second]"))?;
    let speed = mode.js8_speed().ok_or("not a JS8 mode")?.0;
    let mut frames = Vec::new();
    let mut finished = None;
    for line in stdout.lines() {
        if let Some(rest) = line.strip_prefix("<DecodeFinished>") {
            if finished.is_some() {
                return Err("duplicate JS8 completion".into());
            }
            finished = Some(rest.trim().parse::<usize>()?);
        } else if line.as_bytes().first().is_some_and(u8::is_ascii_digit) {
            if finished.is_some()
                || !line.is_ascii()
                || line.len() < 46
                || line[..6] != stamp
                || line.as_bytes()[21] != speed as u8
            {
                return Err(format!("unexpected JS8 frame: {line:?}").into());
            }
            let dt_s: f64 = line[10..15].trim().parse()?;
            let token = &line[24..36];
            if !dt_s.is_finite()
                || !token
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"+-/".contains(&b))
            {
                return Err("invalid JS8 frame".into());
            }
            let flags: u8 = line[36..46].trim().parse()?;
            if flags > 7 {
                return Err("invalid JS8 flag".into());
            }
            frames.push(Frame {
                token: token.into(),
                flags,
                decode: Decode {
                    slot_utc: utc,
                    snr_db: line[6..10].trim().parse()?,
                    dt_s,
                    df_hz: line[15..20].trim().parse()?,
                    mode,
                    message: String::new(),
                    slice: slice.into(),
                    dial_hz,
                    low_confidence: line.as_bytes().get(46) == Some(&b'?'),
                    off_air: None,
                    provenance: Provenance::Replay,
                },
            });
        }
    }
    if finished != Some(frames.len()) {
        return Err("JS8 completion count mismatch".into());
    }
    Ok(frames)
}

struct Pending {
    last: OffsetDateTime,
    record: Decode,
}

#[derive(Default)]
struct Assembly {
    pending: Vec<Pending>,
}

impl Assembly {
    fn flush_expired(&mut self, utc: OffsetDateTime, period: i128, out: &mut Vec<Decode>) {
        self.pending.retain_mut(|item| {
            if utc.unix_timestamp_nanos() - item.last.unix_timestamp_nanos() <= period {
                return true;
            }
            item.record.low_confidence = true;
            out.push(item.record.clone());
            false
        });
    }

    fn push(&mut self, mut record: Decode, flags: u8, kind: u8, out: &mut Vec<Decode>) {
        let first = flags & 1 != 0;
        let last = flags & 2 != 0;
        let period = record.mode.period_nanos();
        // Only join plain data. Directed/compound frames are shown as interpreted
        // fragments, never claimed as validated directed transactions.
        if kind != 4 {
            record.low_confidence |= !(first && last);
            out.push(record);
            return;
        }
        let matches: Vec<_> = self
            .pending
            .iter()
            .enumerate()
            .filter(|(_, p)| {
                p.record.df_hz.abs_diff(record.df_hz) <= 10
                    && record.slot_utc.unix_timestamp_nanos() - p.last.unix_timestamp_nanos()
                        == period
            })
            .map(|(i, _)| i)
            .collect();
        if !first && matches.len() == 1 {
            let i = matches[0];
            let p = &mut self.pending[i];
            if p.record.message.len() + record.message.len() <= 4096 {
                p.record.message.push_str(&record.message);
                p.record.low_confidence |= record.low_confidence;
                p.last = record.slot_utc;
                if last {
                    out.push(self.pending.swap_remove(i).record);
                }
                return;
            }
        }
        if !first && matches.len() > 1 {
            for i in matches.into_iter().rev() {
                let mut partial = self.pending.remove(i).record;
                partial.low_confidence = true;
                out.push(partial);
            }
        }
        if first && !last && self.pending.len() < 128 {
            self.pending.push(Pending {
                last: record.slot_utc,
                record,
            });
        } else {
            record.low_confidence |= !first || !last;
            out.push(record);
        }
    }
}

pub struct Js8Backend {
    decoder: PathBuf,
    text: PathBuf,
    dir: TempDir,
    mode: Mode,
    slice: String,
    dial_hz: i64,
    assembly: Assembly,
}

impl Js8Backend {
    pub fn new(mode: Mode, slice: String, dial_hz: i64) -> Result<Self> {
        if mode.js8_speed().is_none() {
            return Err("not a JS8 mode".into());
        }
        let text = executable("TDIGI_JS8_TEXT", "tdigi-js8-text")?;
        let mut command = Command::new(&text);
        command.arg("--version");
        if run_decoder(command, &text, Duration::from_secs(5), &Cancel::new())?.trim()
            != "tdigi-js8-text 2.2.0"
        {
            return Err("JS8 frame helper must be version 2.2.0".into());
        }
        Ok(Self {
            decoder: executable("TDIGI_JS8", "js8")?,
            text,
            dir: tempfile::Builder::new().prefix("tdigi-js8-").tempdir()?,
            mode,
            slice,
            dial_hz,
            assembly: Assembly::default(),
        })
    }

    pub(crate) fn finish_segment(&mut self) -> Vec<Decode> {
        self.assembly
            .pending
            .drain(..)
            .map(|mut pending| {
                pending.record.low_confidence = true;
                pending.record
            })
            .collect()
    }

    pub fn decode_slot(&mut self, slot: Slot, cancel: &Cancel) -> Result<Vec<Decode>> {
        let result = self.receive(slot, cancel);
        if result.is_err() {
            self.assembly = Assembly::default();
        }
        result
    }

    fn receive(&mut self, slot: Slot, cancel: &Cancel) -> Result<Vec<Decode>> {
        if cancel.is_cancelled() {
            return Err("decoder cancelled".into());
        }
        let mode = self.mode;
        let utc = slot.utc.to_offset(UtcOffset::UTC);
        if slot.pcm.len() != mode.frames_per_slot()
            || utc.unix_timestamp_nanos().rem_euclid(mode.period_nanos()) != 0
        {
            return Err("JS8 requires a complete aligned slot".into());
        }
        let name = utc.format(time::macros::format_description!(
            "[year repr:last_two][month][day]_[hour][minute][second].wav"
        ))?;
        let path = self.dir.path().join(&name);
        let mut wav = hound::WavWriter::create(
            &path,
            hound::WavSpec {
                channels: 1,
                sample_rate: AUDIO_RATE_HZ,
                bits_per_sample: 16,
                sample_format: hound::SampleFormat::Int,
            },
        )?;
        for sample in slot.pcm {
            wav.write_sample(sample)?;
        }
        wav.finalize()?;
        let (letter, number) = mode.js8_speed().unwrap();
        let mut command = Command::new(&self.decoder);
        command
            .current_dir(self.dir.path())
            .env("OMP_NUM_THREADS", "1")
            .args([
                "-8",
                "-b",
                &letter.to_string(),
                "-L",
                "300",
                "-H",
                "3000",
                "-d",
                "2",
                "-m",
                "1",
                "-w",
                "0",
                "-a",
                ".",
                &name,
            ]);
        let result = run_decoder(command, &self.decoder, TIMEOUT, cancel);
        std::fs::remove_file(path)?;
        let frames = parse(&result?, utc, &self.slice, self.dial_hz, mode)?;
        let mut out = Vec::new();
        self.assembly
            .flush_expired(utc, mode.period_nanos(), &mut out);
        for Frame {
            mut decode,
            token,
            flags,
        } in frames
        {
            let mut command = Command::new(&self.text);
            command.current_dir(self.dir.path()).args([
                flags.to_string(),
                number.to_string(),
                token,
            ]);
            let text = run_decoder(command, &self.text, Duration::from_secs(5), cancel)?;
            if text.is_empty() {
                continue;
            }
            let (kind, message) = text
                .split_once('\n')
                .ok_or("malformed JS8 text helper response")?;
            if message.is_empty() || message.chars().any(char::is_control) {
                continue;
            }
            decode.message = message.into();
            self.assembly.push(decode, flags, kind.parse()?, &mut out);
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::macros::datetime;
    #[test]
    fn parses_case_sensitive_frame_and_merges_only_contiguous_data() {
        let utc = datetime!(2026-12-04 12:00 UTC);
        let mut records = parse(
            "120000  12  0.0 1500 A  tYuMzodwMXfN         1   \n<DecodeFinished>   1",
            utc,
            "js8",
            14_078_000,
            Mode::Js8,
        )
        .unwrap();
        let first = records.pop().unwrap();
        assert_eq!(first.token, "tYuMzodwMXfN");
        let mut record = first.decode;
        record.message = "HELLO WORLD THIS IS A ".into();
        let mut a = Assembly::default();
        let mut out = Vec::new();
        a.push(record.clone(), first.flags, 4, &mut out);
        assert!(out.is_empty());
        record.slot_utc += time::Duration::seconds(15);
        record.message = "RECEIVE ONLY RADIO TEST".into();
        a.push(record, 2, 4, &mut out);
        assert_eq!(
            out[0].message,
            "HELLO WORLD THIS IS A RECEIVE ONLY RADIO TEST"
        );
    }
}

#[cfg(test)]
mod iq_tests {
    use super::*;
    use crate::{
        Session,
        config::Slice,
        source::{IqBlock, IqSource, SourceInfo},
    };
    use num_complex::Complex32;
    use time::macros::datetime;

    // 79 tones per frame generated with JS8Call v2.2.0-ga genjs8/encode174,
    // using upstream-packed frames for HELLO WORLD THIS IS A RECEIVE ONLY RADIO TEST.
    const NORMAL: [&str; 2] = [
        "4256130662756604151552666571120633554256130674270267562477226415127107544256130",
        "4256130470205266655173746110560711364256130707266753136645472217777216124256130",
    ];
    const FAST: [&str; 2] = [
        "0623541677506720250224764207273635461502364361341336712375132064537577222506413",
        "0623541256207176022637450207274271271502364435333654573226351077777610402506413",
    ];

    struct Fixture {
        mode: Mode,
        next: u64,
        noise: bool,
        phase: f64,
        seed: u32,
    }
    const RATE: u32 = 24_000;
    const OFFSET: i64 = 7000;
    impl IqSource for Fixture {
        fn info(&self) -> SourceInfo {
            SourceInfo {
                rate_hz: RATE,
                rf_center_hz: 14_071_000,
                start_utc: datetime!(2026-12-04 12:00 UTC),
            }
        }
        fn read_block(&mut self, _: &Cancel) -> Result<Option<IqBlock>> {
            let len = (self.mode.frames_per_slot() * 2) as u64;
            let (nsps, delay, patterns) = match self.mode {
                Mode::Js8 => (3840, 12000, NORMAL),
                Mode::Js8Fast => (2400, 4800, FAST),
                Mode::Js8Turbo => (1200, 2400, FAST),
                Mode::Js8Slow => (7680, 12000, FAST),
                _ => unreachable!(),
            };
            if self.next >= len * 2 {
                return Ok(None);
            }
            let first_index = self.next;
            let mut samples = Vec::new();
            while self.next < (first_index + 8192).min(len * 2) {
                let f = (self.next / len) as usize;
                let at = self.next % len;
                let mut sample = Complex32::default();
                if !self.noise && at >= delay && (at - delay) / nsps < 79 {
                    let tone = patterns[f].as_bytes()[((at - delay) / nsps) as usize] - b'0';
                    let freq =
                        OFFSET as f64 + 1500.0 + f64::from(tone) * f64::from(RATE) / nsps as f64;
                    self.phase = (self.phase + std::f64::consts::TAU * freq / f64::from(RATE))
                        .rem_euclid(std::f64::consts::TAU);
                    sample = Complex32::from_polar(0.6, self.phase as f32);
                }
                let mut noise = || {
                    self.seed = self.seed.wrapping_mul(1664525).wrapping_add(1013904223);
                    (self.seed as f32 / u32::MAX as f32 - 0.5) * 0.10
                };
                sample += Complex32::new(noise(), noise());
                self.next += 1;
                samples.push(sample);
            }
            Ok(Some(IqBlock {
                first_index,
                samples,
            }))
        }
    }

    fn replay(mode: Mode, noise: bool, offset: i64) -> Vec<Decode> {
        let fixture = Fixture {
            mode,
            next: 0,
            noise,
            phase: 0.0,
            seed: 1337,
        };
        let slice = Slice {
            name: "js8".into(),
            mode,
            offset_hz: offset,
            decoder: "js8call".into(),
        };
        let session = Session::new_multi(Box::new(fixture), &[slice], Path::new("unused")).unwrap();
        let mut records = Vec::new();
        let start = std::time::Instant::now();
        let stats = session
            .run(&Cancel::new(), |record| records.push(record))
            .unwrap();
        eprintln!(
            "{mode:?}: {:.2?}, {} slots, {} records",
            start.elapsed(),
            stats.slots_decoded,
            records.len()
        );
        assert_eq!(stats.slots_decoded, 2);
        records
    }

    #[test]
    #[ignore = "requires system JS8Call 2.2 and built tdigi-js8-text helper"]
    fn known_text_all_speeds_through_iq() {
        assert!(available());
        for mode in [Mode::Js8, Mode::Js8Fast, Mode::Js8Turbo, Mode::Js8Slow] {
            let records = replay(mode, false, OFFSET);
            assert_eq!(records.len(), 1, "{records:?}");
            assert_eq!(
                records[0].message,
                "HELLO WORLD THIS IS A RECEIVE ONLY RADIO TEST"
            );
            assert_eq!(records[0].slice, "js8");
            assert!(records[0].df_hz.abs_diff(1500) <= 5);
        }
        assert!(replay(Mode::Js8, true, OFFSET).is_empty());
        assert!(replay(Mode::Js8, false, 1000).is_empty());
    }
}
