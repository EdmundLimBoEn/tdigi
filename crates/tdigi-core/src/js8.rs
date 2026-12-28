//! JS8Call 2.2 WAV receive backend and conservative, per-slice frame assembly.
use crate::{
    Cancel, Cancelled, Decode, Result,
    decoder::{Mode, Provenance, check_decoder_record, resolve_named_executable, run_decoder},
    slice::AUDIO_RATE_HZ,
    slot::Slot,
};
use std::{
    path::{Path, PathBuf},
    process::Command,
    sync::{Mutex, TryLockError},
    time::Duration,
};
use tempfile::TempDir;
use time::OffsetDateTime;

const TIMEOUT: Duration = Duration::from_secs(30);
const NORMAL_FIRST: &str =
    "4256130662756604151552666571120633554256130674270267562477226415127107544256130";

fn executable(env: &str, default: &str) -> Result<PathBuf> {
    let path = std::env::var_os(env).unwrap_or_else(|| default.into());
    resolve_named_executable(&format!("{default} ({env})"), Path::new(&path))
}

// js8 2.2 does not implement --version. Qualify its WAV command interface
// as well as the versioned text protocol; a path alone is not sufficient.
fn qualify(decoder: PathBuf, text: PathBuf, cancel: &Cancel) -> Result<(PathBuf, PathBuf)> {
    let probe = tempfile::tempdir()?;
    let run = |command, path: &Path, timeout| {
        if cancel.is_cancelled() {
            return Err(Cancelled.into());
        }
        run_decoder(command, path, timeout, cancel)
    };
    let mut command = Command::new(&text);
    command.current_dir(probe.path()).arg("--version");
    if run(command, &text, Duration::from_secs(5))?.trim() != "tdigi-js8-text 2.2.0 protocol 2" {
        return Err("JS8 frame helper must be version 2.2.0 protocol 2".into());
    }
    let mut command = Command::new(&decoder);
    command.current_dir(probe.path()).arg("-h");
    let help = run(command, &decoder, Duration::from_secs(5))?;
    if ![
        "Reads data from *.wav files.",
        "--js8",
        "--sub-mode",
        "--syncStats",
    ]
    .iter()
    .all(|flag| help.contains(flag))
    {
        return Err("incompatible JS8 WAV decoder (requires JS8Call 2.2)".into());
    }
    // The upstream binary has no version command. Require the v2.2 receive
    // protocol and known normal-speed frame rather than guessing from a path.
    let name = "261204_120000.wav";
    let mut wav = hound::WavWriter::create(
        probe.path().join(name),
        hound::WavSpec {
            channels: 1,
            sample_rate: AUDIO_RATE_HZ,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        },
    )?;
    let mut phase = 0.0f64;
    for i in 0..Mode::Js8.frames_per_slot() {
        let sample = if (6000..6000 + 1920 * NORMAL_FIRST.len()).contains(&i) {
            let tone = NORMAL_FIRST.as_bytes()[(i - 6000) / 1920] - b'0';
            phase += std::f64::consts::TAU * (1500.0 + 6.25 * f64::from(tone))
                / f64::from(AUDIO_RATE_HZ);
            (phase.cos() * 16000.0) as i16
        } else {
            0
        };
        wav.write_sample(sample)?;
    }
    wav.finalize()?;
    let mut command = Command::new(&decoder);
    command
        .current_dir(probe.path())
        .env("OMP_NUM_THREADS", "1")
        .args([
            "-8", "-b", "A", "-L", "300", "-H", "3000", "-d", "2", "-m", "1", "-w", "0", "-a", ".",
            name,
        ]);
    let output = run(command, &decoder, TIMEOUT)?;
    let frames = parse(
        &output,
        time::macros::datetime!(2026-12-04 12:00 UTC),
        "probe",
        0,
        Mode::Js8,
    )?;
    let reference = frames
        .iter()
        .find(|frame| {
            frame.token == "tYuMzodwMXfN" && frame.flags == 1 && !frame.decode.low_confidence
        })
        .ok_or("JS8 WAV decoder failed v2.2 reference-frame qualification")?;
    // The trailing space separates this data frame from the next one.
    if !reference
        .decode_text(&text, probe.path(), 0, cancel)?
        .is_some_and(|text| text.kind == 4 && text.message == "HELLO WORLD THIS IS A ")
    {
        return Err("JS8 text helper failed v2.2 reference-frame qualification".into());
    }
    Ok((decoder, text))
}

fn helpers(cancel: &Cancel) -> Result<(PathBuf, PathBuf)> {
    type Qualification = std::result::Result<(PathBuf, PathBuf), String>;
    static HELPERS: Mutex<Option<Qualification>> = Mutex::new(None);

    // Only one receiver probes at a time. Other receivers can stop independently.
    let mut cache = loop {
        if cancel.is_cancelled() {
            return Err(Cancelled.into());
        }
        match HELPERS.try_lock() {
            Ok(guard) => break guard,
            Err(TryLockError::Poisoned(error)) => break error.into_inner(),
            Err(TryLockError::WouldBlock) => std::thread::sleep(Duration::from_millis(10)),
        }
    };
    if let Some(result) = &*cache {
        return result.clone().map_err(Into::into);
    }
    let probe = || {
        qualify(
            executable("TDIGI_JS8", "js8")?,
            executable("TDIGI_JS8_TEXT", "tdigi-js8-text")?,
            cancel,
        )
    };
    let result = probe().map_err(|error| error.to_string());
    if cancel.is_cancelled() {
        return Err(Cancelled.into());
    }
    *cache = Some(result.clone());
    result.map_err(Into::into)
}

pub fn available() -> bool {
    helpers(&Cancel::new()).is_ok()
}

/// A missing optional decoder can be skipped. A cancelled probe must
/// stop receiver setup before it opens a connection.
pub fn available_cancellable(cancel: &Cancel) -> Result<bool> {
    match helpers(cancel) {
        Ok(_) => Ok(true),
        Err(error) if error.is::<Cancelled>() => Err(error),
        Err(_) => Ok(false),
    }
}

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Js8Frame {
    pub slot_utc: String,
    pub token: String,
    pub flags: u8,
    pub speed: char,
    pub snr_db: i32,
    pub dt_s: f64,
    pub df_hz: u32,
    pub low_confidence: bool,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Js8Metadata {
    pub sender: Option<String>,
    pub complete: bool,
    pub cq: bool,
    pub frames: Vec<Js8Frame>,
    #[serde(skip)]
    checksum: Option<(usize, u32)>,
}

#[derive(Debug, Default, serde::Deserialize)]
struct FrameText {
    kind: u8,
    message: String,
    compound: String,
    from: String,
    to: String,
    command: String,
    extra: String,
    checksum: u32,
    cq: bool,
}

fn valid_payload(text: &str) -> bool {
    !text.is_empty() && text.chars().all(|c| c == '\n' || !c.is_control())
}

impl FrameText {
    fn has_valid_text(&self) -> bool {
        let fields = [
            &self.compound,
            &self.from,
            &self.to,
            &self.command,
            &self.extra,
        ];
        valid_payload(&self.message)
            && (self.kind == 4 || !self.message.contains('\n'))
            && fields
                .iter()
                .all(|field| !field.chars().any(char::is_control))
    }

    fn is_standalone_broadcast(&self, flags: u8) -> bool {
        // JS8Call's FrameHeartbeat kind (0) covers both HB and CQ.
        flags & 3 == 3 && self.kind == 0
    }

    fn sender(&self) -> Option<String> {
        let from = if self.from.is_empty() {
            &self.compound
        } else {
            &self.from
        };
        (!from.is_empty() && from != "<....>").then(|| from.clone())
    }
}
#[derive(Debug)]
struct Frame {
    decode: Decode,
    token: String,
    flags: u8,
}

impl Frame {
    fn decode_text(
        &self,
        helper: &Path,
        dir: &Path,
        number: u8,
        cancel: &Cancel,
    ) -> Result<Option<FrameText>> {
        let mut command = Command::new(helper);
        command
            .current_dir(dir)
            .arg(self.flags.to_string())
            .arg(number.to_string())
            .arg(&self.token);
        let output = run_decoder(command, helper, Duration::from_secs(5), cancel)?;
        // The adapter exits successfully without output for FrameUnknown.
        if output.is_empty() {
            return Ok(None);
        }
        let text: FrameText =
            serde_json::from_str(&output).map_err(|_| "malformed JS8 text helper response")?;
        Ok(text.has_valid_text().then_some(text))
    }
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
            check_decoder_record(rest)?;
            if finished.is_some() {
                return Err("duplicate JS8 completion".into());
            }
            finished = Some(rest.trim().parse::<usize>()?);
        } else if line.as_bytes().first().is_some_and(u8::is_ascii_digit) {
            check_decoder_record(line)?;
            if finished.is_some()
                || line.len() < 46
                || line[..6] != stamp
                || line.as_bytes()[21] != speed as u8
            {
                return Err(format!("unexpected JS8 frame: {line:?}").into());
            }
            let (snr_db, dt_s, df_hz) = crate::decoder::parse_decoder_fields(line)?;
            let token = &line[24..36];
            if !token
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"+-/".contains(&b))
            {
                return Err("invalid JS8 frame".into());
            }
            let low_confidence = line.as_bytes()[45] == b'?';
            let flags: u8 = if low_confidence {
                0
            } else {
                line[36..46].trim().parse()?
            };
            if flags > 7 {
                return Err("invalid JS8 flag".into());
            }
            frames.push(Frame {
                token: token.into(),
                flags,
                decode: Decode {
                    lower_sideband: false,
                    slot_utc: utc,
                    snr_db,
                    dt_s,
                    df_hz,
                    mode,
                    message: String::new(),
                    slice: slice.into(),
                    dial_hz,
                    low_confidence,
                    off_air: None,
                    provenance: Provenance::Replay,
                    js8: None,
                },
            });
        }
    }
    if finished != Some(frames.len()) {
        return Err("JS8 completion count mismatch".into());
    }
    crate::decoder::validate_wav_offsets(frames.iter().map(|frame| &frame.decode))?;
    Ok(frames)
}

#[derive(Clone)]
enum Parts {
    Data,
    Compound,
    Directed { header_len: usize, checksum: u32 },
}

#[derive(Clone)]
struct Pending {
    last: OffsetDateTime,
    // Frequency of the latest accepted frame. Later slots drift from this,
    // not from the first frame stored on the assembled decode.
    anchor_hz: u32,
    record: Decode,
    parts: Parts,
}

impl Pending {
    fn is_adjacent(&self, record: &Decode) -> bool {
        self.anchor_hz.abs_diff(record.df_hz) <= 10
            && record.slot_utc.unix_timestamp_nanos() - self.last.unix_timestamp_nanos()
                == record.mode.period_nanos()
    }

    fn accepts(&self, text: &FrameText) -> bool {
        match (&self.parts, text.kind) {
            (Parts::Data | Parts::Directed { .. }, 4) => true,
            (Parts::Compound, 2 | 3) => {
                text.from == "<....>" && !text.to.is_empty() && text.to != "<....>"
            }
            _ => false,
        }
    }

    // Leave the first partial intact if the new frame must be emitted separately.
    fn try_extend(&mut self, next: &mut Decode, text: &FrameText, last: bool) -> bool {
        const MAX_FRAMES: usize = 128;
        const MAX_BYTES: usize = 4096;
        let meta = self.record.js8.as_mut().unwrap();
        let incoming = next.js8.as_mut().unwrap();
        if meta.frames.len() + incoming.frames.len() > MAX_FRAMES {
            return false;
        }
        match self.parts {
            Parts::Data | Parts::Directed { .. } => {
                if self.record.message.len() + text.message.len() > MAX_BYTES {
                    return false;
                }
                self.record.message.push_str(&text.message);
            }
            Parts::Compound => {
                let sender = meta.sender.as_deref().unwrap_or("");
                let mut header = format!("{sender}: {}{} ", text.to, text.command);
                if !text.extra.is_empty() {
                    header.push_str(&text.extra);
                    header.push(' ');
                }
                if header.len() > MAX_BYTES {
                    return false;
                }
                self.parts = Parts::Directed {
                    header_len: header.len(),
                    checksum: if last { 0 } else { text.checksum },
                };
                self.record.message = header;
            }
        }
        self.record.low_confidence |= next.low_confidence;
        meta.cq |= incoming.cq;
        meta.frames.append(&mut incoming.frames);
        self.last = next.slot_utc;
        self.anchor_hz = next.df_hz;
        true
    }
}

#[derive(Clone, Default)]
struct Assembly {
    pending: Vec<Pending>,
}

// JS8Call dictionary entry 69 is LF. It participates in the checksum, so
// flatten it only when handing a complete or partial decode to consumers.
fn flatten_line_feeds(message: &mut String) {
    if message.contains('\n') {
        *message = message.replace('\n', " ");
    }
}

fn partial(mut record: Decode) -> Decode {
    record.low_confidence = true;
    if let Some(meta) = &mut record.js8 {
        meta.complete = false;
    }
    record
}

fn complete(record: &mut Decode, parts: &Parts) {
    let meta = record.js8.as_mut().expect("JS8 metadata");
    meta.complete = true;
    if let Parts::Directed {
        header_len,
        checksum,
    } = parts
        && *checksum != 0
    {
        meta.checksum = Some((*header_len, *checksum));
    }
}

impl Assembly {
    fn flush_expired(&mut self, utc: OffsetDateTime, period: i128, out: &mut Vec<Decode>) {
        self.pending.retain_mut(|item| {
            if utc.unix_timestamp_nanos() - item.last.unix_timestamp_nanos() <= period {
                return true;
            }
            out.push(partial(item.record.clone()));
            false
        });
    }

    fn push_slot(&mut self, frames: Vec<(Decode, u8, FrameText)>, out: &mut Vec<Decode>) {
        // A standalone first frame, including FIRST+LAST @ALLCALL, is not a
        // continuation. Resolve joins from eligible continuations first.
        let continuation = |flags: u8| flags & 1 == 0;
        let matches: Vec<Vec<usize>> = frames
            .iter()
            .map(|(record, flags, text)| {
                if !continuation(*flags) {
                    return Vec::new();
                }
                self.pending
                    .iter()
                    .enumerate()
                    .filter(|(_, p)| p.is_adjacent(record) && p.accepts(text))
                    .map(|(i, _)| i)
                    .collect()
            })
            .collect();
        let mut counts = vec![0; self.pending.len()];
        for candidates in &matches {
            for &i in candidates {
                counts[i] += 1;
            }
        }
        let ambiguous: Vec<bool> = matches
            .iter()
            .map(|candidates| candidates.len() > 1 || candidates.iter().any(|&i| counts[i] > 1))
            .collect();
        let mut reject = vec![false; self.pending.len()];
        for (candidates, ambiguous) in matches.iter().zip(&ambiguous) {
            if *ambiguous {
                for &i in candidates {
                    reject[i] = true;
                }
            }
        }
        for (i, reject) in reject.into_iter().enumerate().rev() {
            if reject {
                out.push(partial(self.pending.remove(i).record));
            }
        }
        let mut frame_outputs = vec![Vec::new(); frames.len()];
        let (continuations, firsts): (Vec<_>, Vec<_>) = frames
            .into_iter()
            .zip(ambiguous)
            .enumerate()
            .partition(|(_, ((_, flags, _), _))| continuation(*flags));
        for group in [continuations, firsts] {
            for (i, ((mut record, flags, text), ambiguous)) in group {
                record.low_confidence |= ambiguous;
                self.push(record, flags, text, &mut frame_outputs[i]);
            }
        }
        out.extend(frame_outputs.into_iter().flatten());
    }

    fn push(&mut self, mut record: Decode, flags: u8, text: FrameText, out: &mut Vec<Decode>) {
        let first = flags & 1 != 0;
        let last = flags & 2 != 0;
        let utc = record.slot_utc;
        let kind = text.kind;
        record.message = text.message.clone();
        record.js8.as_mut().unwrap().sender = text.sender();
        record.js8.as_mut().unwrap().cq = text.cq;
        if record.low_confidence {
            out.push(partial(record));
            return;
        }
        let matches: Vec<_> = self
            .pending
            .iter()
            .enumerate()
            .filter(|(_, p)| p.is_adjacent(&record) && (first || p.accepts(&text)))
            .map(|(i, _)| i)
            .collect();

        if !first && matches.len() == 1 {
            let i = matches[0];
            let mut p = self.pending.remove(i);
            if p.try_extend(&mut record, &text, last) {
                if last {
                    complete(&mut p.record, &p.parts);
                    out.push(p.record);
                } else {
                    self.pending.push(p);
                }
                return;
            }
            out.push(partial(p.record));
        } else if !matches.is_empty() {
            // A new first frame or ambiguous nearby station closes older candidates.
            for i in matches.into_iter().rev() {
                out.push(partial(self.pending.remove(i).record));
            }
        }

        let parts = match kind {
            4 => Some(Parts::Data),
            1 if !text.compound.is_empty() => Some(Parts::Compound),
            3 if text.from != "<....>" && text.to != "<....>" => Some(Parts::Directed {
                header_len: record.message.len(),
                checksum: if last { 0 } else { text.checksum },
            }),
            _ => None,
        };
        if first && last && kind != 2 && (kind != 3 || text.from != "<....>" && text.to != "<....>")
        {
            complete(&mut record, &Parts::Data);
            out.push(record);
        } else if first
            && !last
            && self.pending.len() < 128
            && let Some(parts) = parts
        {
            self.pending.push(Pending {
                last: utc,
                anchor_hz: record.df_hz,
                record,
                parts,
            });
        } else {
            out.push(partial(record));
        }
    }
}

/// Checksum failure reported by the JS8 backend. The rejected payload is not a decode.
#[derive(Clone, Debug, PartialEq)]
pub struct Js8ChecksumRejection {
    pub slice: String,
    pub slot_utc: OffsetDateTime,
    pub df_hz: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Js8Slot {
    pub decodes: Vec<Decode>,
    pub rejections: Vec<Js8ChecksumRejection>,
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
        Self::with_cancel(mode, slice, dial_hz, &Cancel::new())
    }

    pub(crate) fn with_cancel(
        mode: Mode,
        slice: String,
        dial_hz: i64,
        cancel: &Cancel,
    ) -> Result<Self> {
        if mode.js8_speed().is_none() {
            return Err("not a JS8 mode".into());
        }
        let (decoder, text) = helpers(cancel)?;
        let mut builder = tempfile::Builder::new();
        builder.prefix("tdigi-js8-");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            builder.permissions(std::fs::Permissions::from_mode(0o700));
        }
        Ok(Self {
            decoder,
            text,
            dir: builder.tempdir()?,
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
                flatten_line_feeds(&mut pending.record.message);
                partial(pending.record)
            })
            .collect()
    }

    pub fn decode_slot(&mut self, slot: Slot, cancel: &Cancel) -> Result<Js8Slot> {
        let mut rejections = Vec::new();
        // Only the session worker can flush a partial before accepting another slot.
        let decodes = self
            .decode_with_rejections(slot, cancel, &mut rejections)
            .inspect_err(|_| self.assembly.pending.clear())?;
        Ok(Js8Slot {
            decodes,
            rejections,
        })
    }

    pub(crate) fn decode_with_rejections(
        &mut self,
        slot: Slot,
        cancel: &Cancel,
        rejections: &mut Vec<Js8ChecksumRejection>,
    ) -> Result<Vec<Decode>> {
        if cancel.is_cancelled() {
            return Err("decoder cancelled".into());
        }
        let mode = self.mode;
        let utc = crate::decoder::checked_slot_utc(slot.utc)?;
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
        // A wrapper may remove its own input. Keep the decoder or parse error in that case.
        let cleanup = std::fs::remove_file(path);
        let mut frames = parse(&result?, utc, &self.slice, self.dial_hz, mode)?;
        cleanup?;
        frames.sort_by(|a, b| {
            (a.decode.df_hz, &a.token, a.flags).cmp(&(b.decode.df_hz, &b.token, b.flags))
        });
        frames.dedup_by(|a, b| {
            a.decode.df_hz == b.decode.df_hz && a.token == b.token && a.flags == b.flags
        });
        let mut signals: Vec<_> = frames
            .iter()
            .map(|frame| (frame.decode.df_hz, frame.flags & 1 == 0, false))
            .collect();
        let mut decoded = Vec::new();
        for (i, frame) in frames.into_iter().enumerate() {
            let Some(text) = frame.decode_text(&self.text, self.dir.path(), number, cancel)? else {
                continue;
            };
            signals[i].2 = text.is_standalone_broadcast(frame.flags);
            decoded.push((i, frame, text));
        }
        let mut interpreted = Vec::new();
        for (
            i,
            Frame {
                mut decode,
                token,
                flags,
            },
            text,
        ) in decoded
        {
            let (df, continuation, broadcast) = signals[i];
            decode.low_confidence |= signals.iter().enumerate().any(
                |(j, &(other_df, other_continuation, other_broadcast))| {
                    i != j
                        && df.abs_diff(other_df) <= 10
                        && !(broadcast && other_continuation || continuation && other_broadcast)
                },
            );
            decode.js8 = Some(Js8Metadata {
                sender: None,
                complete: false,
                cq: false,
                frames: vec![Js8Frame {
                    slot_utc: decode
                        .slot_utc
                        .format(&time::format_description::well_known::Rfc3339)?,
                    token,
                    flags,
                    speed: letter,
                    snr_db: decode.snr_db,
                    dt_s: decode.dt_s,
                    df_hz: decode.df_hz,
                    low_confidence: decode.low_confidence,
                }],
                checksum: None,
            });
            interpreted.push((decode, flags, text));
        }
        // A later --verify failure must leave only earlier slots available to flush.
        let mut assembly = self.assembly.clone();
        let mut out = Vec::new();
        assembly.flush_expired(utc, mode.period_nanos(), &mut out);
        assembly.push_slot(interpreted, &mut out);
        let mut decodes = Vec::new();
        for mut record in out {
            let meta = record.js8.as_mut().unwrap();
            let rejected = if let Some((header_len, bits)) = meta.checksum.take() {
                let mut command = Command::new(&self.text);
                command.current_dir(self.dir.path()).args([
                    "--verify",
                    &bits.to_string(),
                    &record.message[header_len..],
                ]);
                let verified = run_decoder(command, &self.text, Duration::from_secs(5), cancel)?;
                if !valid_payload(&verified) {
                    true
                } else {
                    record.message.truncate(header_len);
                    record.message.push_str(&verified);
                    false
                }
            } else {
                false
            };
            if rejected {
                // A later helper failure must not restore a known-bad payload as a partial.
                self.assembly.pending.retain(|pending| {
                    !meta
                        .frames
                        .starts_with(&pending.record.js8.as_ref().unwrap().frames)
                });
                rejections.push(Js8ChecksumRejection {
                    slice: record.slice,
                    slot_utc: record.slot_utc,
                    df_hz: record.df_hz,
                });
            } else {
                flatten_line_feeds(&mut record.message);
                decodes.push(record);
            }
        }
        self.assembly = assembly;
        Ok(decodes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::macros::datetime;

    #[test]
    fn lookup_errors_identify_the_js8_helper() {
        use std::{env, fs};

        // Helper lookup caches failures, so each configuration needs its own process.
        if let Ok(expected) = env::var("TDIGI_TEST_JS8_LOOKUP_ERROR") {
            let error = Js8Backend::new(Mode::Js8, "rx".into(), 0)
                .map(drop)
                .unwrap_err();
            assert!(error.to_string().starts_with(&expected), "{error}");
            return;
        }

        let dir = tempfile::tempdir().unwrap();
        let exe = env::current_exe().unwrap();
        for (key, name) in [("TDIGI_JS8", "js8"), ("TDIGI_JS8_TEXT", "tdigi-js8-text")] {
            let path = dir.path().join(format!("custom {key}.exe"));
            let check = |expected: String| {
                let result = Command::new(&exe)
                    .args([
                        "--exact",
                        "js8::tests::lookup_errors_identify_the_js8_helper",
                    ])
                    .env("TDIGI_JS8", &exe)
                    .env("TDIGI_JS8_TEXT", &exe)
                    .env(key, &path)
                    .env("TDIGI_TEST_JS8_LOOKUP_ERROR", expected)
                    .output()
                    .unwrap();
                assert!(
                    result.status.success()
                        && String::from_utf8_lossy(&result.stdout).contains("1 passed"),
                    "{result:?}"
                );
            };
            check(format!(
                "{name} ({key}) executable '{}' was not found",
                path.display()
            ));
            fs::write(&path, b"not executable").unwrap();
            check(format!(
                "{name} ({key}) at '{}' is not executable: ",
                path.display()
            ));
        }
    }

    #[test]
    fn js8_integer_fields_must_end_with_a_digit() {
        let utc = datetime!(2026-12-04 12:00 UTC);
        for fields in [" -1  -0.2 1500", " -12 -0.2 150 "] {
            let output =
                format!("120000{fields} A  tYuMzodwMXfN         1   \n<DecodeFinished>   1");
            assert!(
                parse(&output, utc, "js8", 14_078_000, Mode::Js8).is_err(),
                "{fields:?}"
            );
        }
    }

    #[test]
    fn js8_dt_field_requires_fixed_tenths() {
        let utc = datetime!(2026-12-04 12:00 UTC);
        let read = |dt: &str| {
            let output =
                format!("120000  12{dt} 1500 A  tYuMzodwMXfN         1   \n<DecodeFinished>   1");
            parse(&output, utc, "js8", 14_078_000, Mode::Js8).map(|frames| frames[0].decode.dt_s)
        };
        for (field, expected) in [
            ("   .1", 0.1),
            ("  -.1", -0.1),
            ("+12.3", 12.3),
            ("999.9", 999.9),
        ] {
            assert_eq!(read(field).unwrap(), expected, "{field:?}");
        }
        for field in [
            "1e100", "99999", " 0.10", " 0.1 ", "\t 0.1", "  NaN", "  inf",
        ] {
            assert!(read(field).is_err(), "{field:?}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn both_helper_interfaces_must_qualify() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let script = |name, body: &str| {
            let path = dir.path().join(name);
            std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
            path
        };
        let decoder = script(
            "js8",
            r#"if test "$1" = "-h"; then
echo 'Reads data from *.wav files. --js8 --sub-mode --syncStats'
else
echo '120000  12  0.0 1500 A  tYuMzodwMXfN         1   '
echo '<DecodeFinished>   1'
fi"#,
        );
        let text = script(
            "text",
            r#"if test "$1" = "--version"; then
    printf 'tdigi-js8-text 2.2.0 protocol 2\r\n'
else
    test "$#" = 3 && test "$1" = 1 && test "$2" = 0 && test "$3" = tYuMzodwMXfN || exit 1
    cat "$0.reply"
fi"#,
        );
        let reply = text.with_extension("reply");
        let cancel = Cancel::new();
        let reference = r#"{"checksum":0,"command":"","compound":"","cq":false,"extra":"","from":"","kind":4,"message":"HELLO WORLD THIS IS A ","to":""}"#;
        for response in [
            String::new(),
            "tdigi-js8-text 2.2.0 protocol 2\n".into(),
            "{".into(),
            r#"{"kind":4,"message":"HELLO WORLD THIS IS A "}"#.into(),
            reference.replace("HELLO", "GOODBYE"),
            reference.replace(r#""from":"""#, r#""from":"\t""#),
            reference.replace("\"kind\":4", "\"kind\":3"),
            reference.replace("IS A ", "IS A"),
            reference.replace("IS A ", "IS A  "),
        ] {
            std::fs::write(&reply, &response).unwrap();
            let error = qualify(decoder.clone(), text.clone(), &cancel).unwrap_err();
            assert!(
                error.to_string().contains("JS8 text helper"),
                "{response:?}: {error}"
            );
        }
        std::fs::write(reply, format!("{reference}\r\n")).unwrap();
        let wrong = script("wrong", "echo incompatible");
        assert!(qualify(decoder.clone(), text.clone(), &cancel).is_ok());
        assert!(qualify(wrong.clone(), text, &cancel).is_err());
        assert!(qualify(decoder, wrong, &cancel).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn cancelled_probes_allow_another_session_to_qualify() {
        use crate::{
            Session,
            config::{open_source, parse_config},
        };
        use std::{env, fs, os::unix::fs::PermissionsExt, thread, time::Instant};

        // Isolate the process-wide helper cache and executable overrides.
        if env::var_os("TDIGI_TEST_JS8_PROBES").is_none() {
            let dir = tempfile::tempdir().unwrap();
            let helper = dir.path().join("helper");
            fs::write(
                &helper,
                r#"#!/bin/sh
set -eu
if test "$(cat "$0.block")" = "$1"; then
    : > "$0.$1.ready"
    exec sleep 10
fi
case "$1" in
    --version) echo 'tdigi-js8-text 2.2.0 protocol 2' ;;
    -h) echo 'Reads data from *.wav files. --js8 --sub-mode --syncStats' ;;
    -8) echo '120000  12  0.0 1500 A  tYuMzodwMXfN         1   '
        echo '<DecodeFinished>   1' ;;
    1) test "$*" = "1 0 tYuMzodwMXfN"
       echo '{"kind":4,"message":"HELLO WORLD THIS IS A ","compound":"","from":"","to":"","command":"","extra":"","checksum":0,"cq":false}' ;;
    *) exit 1 ;;
esac
"#,
            )
            .unwrap();
            fs::set_permissions(&helper, fs::Permissions::from_mode(0o700)).unwrap();
            let result = Command::new(env::current_exe().unwrap())
                .args([
                    "--exact",
                    "js8::tests::cancelled_probes_allow_another_session_to_qualify",
                ])
                .current_dir(dir.path())
                .env("TDIGI_TEST_JS8_PROBES", "1")
                .env("TDIGI_JS8", &helper)
                .env("TDIGI_JS8_TEXT", &helper)
                .output()
                .unwrap();
            assert!(result.status.success() && !helper.exists(), "{result:?}");
            return;
        }

        fs::write("tiny.cf32", [0; 8]).unwrap();
        let config = parse_config(
            r#"swl: true
source:
  type: file
  path: tiny.cf32
  format: cf32le
  rate: 12000
  freq_hz: 14078000
  start_utc: "2026-12-04T12:00:00Z"
slices: [{name: js8, mode: JS8Call, offset_hz: 0, decoder: js8call}]"#,
        )
        .unwrap();
        let build = |cancel: &Cancel| {
            let source = open_source(config.source.clone(), cancel)?;
            Session::new_multi_cancellable(
                source,
                &config.slices,
                Path::new("unused"),
                config.depth,
                cancel,
            )
        };
        fs::write(
            "kiwi.yaml",
            r#"version: 1
swl: true
source: {type: web_sdr, url: "ws://127.0.0.1:1", rate: 12000, freq_hz: 14074000, opted_in: true}
receive_plan: {kind: kiwi, meters: 20, focus: JS8Call}"#,
        )
        .unwrap();
        for (stage, preset) in [
            ("--version", false),
            ("-h", false),
            ("-8", false),
            ("-8", true),
            ("1", false),
            ("1", true),
        ] {
            fs::write("helper.block", stage).unwrap();
            let ready = PathBuf::from(format!("helper.{stage}.ready"));
            let cancel = Cancel::new();
            thread::scope(|scope| {
                let worker = scope.spawn(|| {
                    if preset {
                        crate::config::load_config_cancellable(Path::new("kiwi.yaml"), &cancel)
                            .map(drop)
                    } else {
                        build(&cancel).map(drop)
                    }
                });
                let deadline = Instant::now() + Duration::from_secs(10);
                while !ready.is_file() && !worker.is_finished() && Instant::now() < deadline {
                    thread::sleep(Duration::from_millis(5));
                }
                let observed = ready.is_file();
                let start = Instant::now();
                cancel.cancel();
                let error = worker.join().unwrap().expect_err("setup succeeded");
                assert!(observed, "{stage} did not start: {error}");
                assert!(error.is::<Cancelled>(), "{stage}: {error}");
                assert!(start.elapsed() < Duration::from_secs(1), "{stage}");
            });
            fs::remove_file(ready).unwrap();
        }
        fs::write("helper.block", "").unwrap();
        build(&Cancel::new()).unwrap();
        fs::remove_file("helper").unwrap();
        build(&Cancel::new()).unwrap();
    }

    #[test]
    fn rejects_control_bytes_before_trimming_js8_records() {
        let utc = datetime!(2026-12-04 12:00 UTC);
        let output =
            "120000  12  0.0 1500 A  tYuMzodwMXfN         1   \r\n<DecodeFinished>   1\r\n";
        let read = |s: &str| parse(s, utc, "js8", 14_078_000, Mode::Js8);
        assert_eq!(read(output).unwrap()[0].token, "tYuMzodwMXfN");
        for corrupted in [
            output.replace("  12", "\t 12"),
            output.replace(" A ", " A\x1b"),
            output.replace("1   \r", "1 \0 \r"),
            output.replace(">   1", ">\u{a0}  1"),
        ] {
            assert!(read(&corrupted).is_err(), "{corrupted:?}");
        }
    }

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
        record.js8 = Some(Js8Metadata {
            sender: None,
            complete: false,
            cq: false,
            frames: vec![],
            checksum: None,
        });
        let mut a = Assembly::default();
        let mut out = Vec::new();
        a.push(
            record.clone(),
            first.flags,
            FrameText {
                kind: 4,
                message: "HELLO WORLD THIS IS A ".into(),
                ..Default::default()
            },
            &mut out,
        );
        assert!(out.is_empty());
        record.slot_utc += time::Duration::seconds(15);
        a.push(
            record,
            2,
            FrameText {
                kind: 4,
                message: "RECEIVE ONLY RADIO TEST".into(),
                ..Default::default()
            },
            &mut out,
        );
        assert_eq!(
            out[0].message,
            "HELLO WORLD THIS IS A RECEIVE ONLY RADIO TEST"
        );
    }

    #[test]
    fn js8_wav_offsets_are_checked_after_the_completion_count() {
        let utc = datetime!(2026-12-04 12:00 UTC);
        for mode in [Mode::Js8, Mode::Js8Fast, Mode::Js8Turbo, Mode::Js8Slow] {
            let speed = mode.js8_speed().unwrap().0;
            let wav = |df_hz: u32, count: usize| {
                let stdout = format!(
                    "120000  12  0.0 1500 {speed}  tYuMzodwMXfN         1   \n\
                     120000  -5  0.0{df_hz:5} {speed}  DATA00000002         2   \n\
                     <DecodeFinished>   {count}"
                );
                parse(&stdout, utc, "js8", 14_078_000, mode)
            };
            let frames = wav(5999, 2).unwrap();
            assert_eq!(frames.len(), 2);
            assert_eq!(frames[1].decode.df_hz, 5999);
            for hz in [6000, 12345] {
                let error = wav(hz, 2).unwrap_err().to_string();
                assert!(error.contains(&format!("{hz} Hz")), "{error}");
                assert!(error.contains("below 6000 Hz"), "{error}");
            }
            let error = wav(12345, 1).unwrap_err().to_string();
            assert_eq!(error, "JS8 completion count mismatch");
        }
    }

    fn record(utc: OffsetDateTime, df_hz: u32) -> Decode {
        Decode {
            lower_sideband: false,
            slot_utc: utc,
            snr_db: -5,
            dt_s: 0.0,
            df_hz,
            mode: Mode::Js8,
            message: String::new(),
            slice: "js8".into(),
            dial_hz: 14_078_000,
            low_confidence: false,
            off_air: None,
            provenance: Provenance::Replay,
            js8: Some(Js8Metadata {
                sender: None,
                complete: false,
                cq: false,
                frames: vec![],
                checksum: None,
            }),
        }
    }

    #[test]
    fn js8_sender_and_cq_come_from_the_frame_not_free_text() {
        use crate::reporter::ParsedMessage;
        let mut decode = record(datetime!(2026-12-04 12:00 UTC), 1500);
        decode.message = "CQ K1ABC FN42".into();
        for mode in [Mode::Js8, Mode::Js8Fast, Mode::Js8Turbo, Mode::Js8Slow] {
            decode.mode = mode;
            for (call, complete, low) in [
                (None, true, false),
                (Some("<....>"), true, false),
                (Some("N2NL/MM dxcc=bogus"), true, false),
                (Some("N2NL/MM\n"), true, false),
                (Some("N2NL/MM"), false, false),
                (Some("N2NL/MM"), true, true),
            ] {
                let meta = decode.js8.as_mut().unwrap();
                meta.sender = call.map(str::to_owned);
                meta.complete = complete;
                decode.low_confidence = low;
                assert_eq!(ParsedMessage::from_decode(&decode), None);
            }
            decode.low_confidence = false;
            for cq in [false, true] {
                let meta = decode.js8.as_mut().unwrap();
                meta.sender = Some("n2nl/mm".into());
                meta.complete = true;
                meta.cq = cq;
                let parsed = ParsedMessage::from_decode(&decode).unwrap();
                assert_eq!(parsed.sender, "N2NL/MM");
                assert_eq!(parsed.cq, cq);
                assert!(parsed.grid.is_none() && parsed.addressee.is_none());
            }
        }
    }

    #[test]
    fn directs_only_contiguous_frames_and_compound_sender() {
        let utc = datetime!(2026-12-04 12:00 UTC);
        let t1 = utc + time::Duration::seconds(15);
        let mut a = Assembly::default();
        let mut out = Vec::new();
        a.push(
            record(utc, 1500),
            1,
            FrameText {
                kind: 3,
                from: "K1ABC".into(),
                to: "K2ABC".into(),
                command: " MSG".into(),
                message: "K1ABC: K2ABC MSG ".into(),
                checksum: 16,
                ..Default::default()
            },
            &mut out,
        );
        a.push(
            record(t1, 1504),
            2,
            FrameText {
                kind: 4,
                message: "RECEIVE ONLY TEST XYZ".into(),
                ..Default::default()
            },
            &mut out,
        );
        assert_eq!(out.len(), 1);
        let record = &out[0];
        assert_eq!(record.message, "K1ABC: K2ABC MSG RECEIVE ONLY TEST XYZ");
        let meta = record.js8.as_ref().unwrap();
        assert_eq!(meta.sender.as_deref(), Some("K1ABC"));
        assert_eq!(meta.checksum, Some(("K1ABC: K2ABC MSG ".len(), 16)));

        let mut a = Assembly::default();
        let mut out = Vec::new();
        a.push(
            self::record(utc, 1500),
            1,
            FrameText {
                kind: 1,
                compound: "K1ABC/P".into(),
                message: "K1ABC/P: ".into(),
                ..Default::default()
            },
            &mut out,
        );
        a.push(
            self::record(t1, 1502),
            2,
            FrameText {
                kind: 2,
                compound: "K2ABC/P".into(),
                from: "<....>".into(),
                to: "K2ABC/P".into(),
                command: " ACK".into(),
                message: "K2ABC/P ACK ".into(),
                ..Default::default()
            },
            &mut out,
        );
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].message, "K1ABC/P: K2ABC/P ACK ");
        let meta = out[0].js8.as_ref().unwrap();
        assert_eq!(meta.sender.as_deref(), Some("K1ABC/P"));
        assert!(meta.complete);
    }

    #[test]
    fn one_pending_with_two_distinct_endings_is_ambiguous() {
        let utc = datetime!(2026-12-04 12:00 UTC);
        let mut a = Assembly::default();
        let mut out = Vec::new();
        let text = || FrameText {
            kind: 4,
            message: "DATA".into(),
            ..Default::default()
        };
        a.push_slot(vec![(record(utc, 1500), 1, text())], &mut out);
        a.push_slot(
            [1491, 1509]
                .into_iter()
                .map(|df| (record(utc + time::Duration::seconds(15), df), 2, text()))
                .collect(),
            &mut out,
        );
        assert_eq!(out.len(), 3);
        assert!(out.iter().all(|r| !r.js8.as_ref().unwrap().complete));
        assert!(a.pending.is_empty());
    }

    #[test]
    fn ambiguous_channels_and_missing_slots_never_claim_a_complete_message() {
        let utc = datetime!(2026-12-04 12:00 UTC);
        let mut a = Assembly::default();
        let mut out = Vec::new();
        for df in [1500, 1510] {
            a.push(
                record(utc, df),
                1,
                FrameText {
                    kind: 4,
                    message: "FIRST ".into(),
                    ..Default::default()
                },
                &mut out,
            );
        }
        a.push(
            record(utc + time::Duration::seconds(15), 1505),
            2,
            FrameText {
                kind: 4,
                message: "LAST".into(),
                ..Default::default()
            },
            &mut out,
        );
        assert_eq!(out.len(), 3);
        assert!(
            out.iter()
                .all(|r| r.low_confidence && !r.js8.as_ref().unwrap().complete)
        );
        assert!(a.pending.is_empty());

        a.push(
            record(utc, 1500),
            1,
            FrameText {
                kind: 4,
                message: "FIRST ".into(),
                ..Default::default()
            },
            &mut out,
        );
        a.flush_expired(
            utc + time::Duration::seconds(30),
            Mode::Js8.period_nanos(),
            &mut out,
        );
        assert!(out.last().unwrap().low_confidence);
        assert!(a.pending.is_empty());
    }

    fn data(message: &str) -> FrameText {
        FrameText {
            kind: 4,
            message: message.into(),
            ..Default::default()
        }
    }

    fn assemble_frames(frames: Vec<FrameText>) -> Vec<Decode> {
        let start = datetime!(2026-12-04 12:00 UTC);
        let count = frames.len();
        let mut assembly = Assembly::default();
        let mut out = Vec::new();
        for (i, text) in frames.into_iter().enumerate() {
            let utc = start + time::Duration::seconds(15 * i as i64);
            let flags = u8::from(i == 0) | (u8::from(i + 1 == count) << 1);
            let mut input = record(utc, 1500);
            input.js8.as_mut().unwrap().frames.push(Js8Frame {
                slot_utc: utc
                    .format(&time::format_description::well_known::Rfc3339)
                    .unwrap(),
                token: format!("{i:012}"),
                flags,
                speed: 'A',
                snr_db: -5,
                dt_s: 0.0,
                df_hz: 1500,
                low_confidence: false,
            });
            assembly.push_slot(vec![(input, flags, text)], &mut out);
        }
        out
    }

    #[test]
    fn assembly_frame_limit_preserves_the_accepted_prefix() {
        let frames = |n| {
            (0..n)
                .map(|i| data(if i == n - 1 { "Z" } else { "A" }))
                .collect()
        };
        let exact = assemble_frames(frames(128));
        assert_eq!(exact.len(), 1);
        assert_eq!(exact[0].message, "A".repeat(127) + "Z");
        assert!(exact[0].js8.as_ref().unwrap().complete);

        let out = assemble_frames(frames(129));
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].message, "A".repeat(128));
        assert_eq!(out[1].message, "Z");
        assert_eq!(out[1].slot_utc, datetime!(2026-12-04 12:32 UTC));
        for (d, n) in out.iter().zip([128, 1]) {
            let meta = d.js8.as_ref().unwrap();
            assert!(d.low_confidence && !meta.complete);
            assert_eq!(meta.frames.len(), n);
        }
        let tokens: Vec<_> = out
            .iter()
            .flat_map(|d| &d.js8.as_ref().unwrap().frames)
            .map(|frame| frame.token.parse::<usize>().unwrap())
            .collect();
        assert_eq!(tokens, (0..129).collect::<Vec<_>>());
    }

    #[test]
    fn assembly_byte_limit_keeps_the_next_frame_whole() {
        let exact = assemble_frames(vec![data(&"A".repeat(4094)), data("é")]);
        assert_eq!(exact.len(), 1);
        assert_eq!(exact[0].message, "A".repeat(4094) + "é");
        assert!(exact[0].js8.as_ref().unwrap().complete);

        let head = "A".repeat(4095);
        let out = assemble_frames(vec![data(&head), data("é")]);
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].message, head);
        assert_eq!(out[1].message, "é");
        assert!(
            out.iter()
                .all(|d| d.low_confidence && !d.js8.as_ref().unwrap().complete)
        );
    }

    #[test]
    fn assembly_limit_keeps_the_original_compound_sender() {
        let out = assemble_frames(vec![
            FrameText {
                kind: 1,
                message: "K1ABC/P".into(),
                compound: "K1ABC/P".into(),
                ..Default::default()
            },
            FrameText {
                kind: 2,
                message: "K2ABC MSG".into(),
                from: "<....>".into(),
                to: "K2ABC".into(),
                command: " MSG".into(),
                extra: "A".repeat(4090),
                ..Default::default()
            },
        ]);
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].message, "K1ABC/P");
        assert_eq!(out[1].message, "K2ABC MSG");
        assert!(
            out.iter()
                .all(|d| d.low_confidence && !d.js8.as_ref().unwrap().complete)
        );
    }

    #[test]
    fn only_data_payloads_allow_lf_and_no_other_controls() {
        assert!(!data("").has_valid_text());
        for c in ('\0'..='\u{9f}').filter(|c| c.is_control()) {
            let mut text = data(&format!("HELLO{c}WORLD"));
            assert_eq!(text.has_valid_text(), c == '\n', "{c:?}");
            text.kind = 3;
            assert!(!text.has_valid_text(), "{c:?}");
        }
        let mut text = data("HELLO\nWORLD");
        text.from = "K1ABC\x1b".into();
        assert!(!text.has_valid_text());
    }

    #[test]
    fn continuation_frequency_tracks_the_last_accepted_frame() {
        let utc = datetime!(2026-12-04 12:00 UTC);
        let t1 = utc + time::Duration::seconds(15);
        let t2 = utc + time::Duration::seconds(30);
        let run = |third: Vec<(u32, &str)>| {
            let mut assembly = Assembly::default();
            let mut out = Vec::new();
            assembly.push_slot(vec![(record(utc, 1500), 1, data("ONE "))], &mut out);
            assembly.push_slot(vec![(record(t1, 1509), 0, data("TWO "))], &mut out);
            assembly.push_slot(
                third
                    .into_iter()
                    .map(|(df, message)| (record(t2, df), 2, data(message)))
                    .collect(),
                &mut out,
            );
            out
        };

        let joined = run(vec![(1518, "NEAR-LAST")]);
        assert_eq!(joined.len(), 1, "{joined:?}");
        assert_eq!(joined[0].message, "ONE TWO NEAR-LAST");
        assert!(joined[0].js8.as_ref().unwrap().complete);

        // 1501 Hz and 1518 Hz are both within 10 Hz of the last accepted
        // frame at 1509 Hz, so neither ending may complete the message.
        let both = run(vec![(1501, "NEAR-START"), (1518, "NEAR-LAST")]);
        assert!(
            both.iter()
                .all(|record| !record.js8.as_ref().unwrap().complete),
            "{both:?}"
        );
    }

    #[test]
    fn drift_does_not_confuse_data_and_compound_continuations() {
        let utc = datetime!(2026-12-04 12:00 UTC);
        let t1 = utc + time::Duration::seconds(15);
        let t2 = utc + time::Duration::seconds(30);
        let mut assembly = Assembly::default();
        let mut out = Vec::new();
        assembly.push_slot(vec![(record(utc, 1500), 1, data("ONE "))], &mut out);
        assembly.push_slot(
            vec![
                (record(t1, 1509), 0, data("TWO ")),
                (
                    record(t1, 1520),
                    1,
                    FrameText {
                        kind: 1,
                        compound: "K1ABC/P".into(),
                        message: "K1ABC/P: ".into(),
                        ..Default::default()
                    },
                ),
            ],
            &mut out,
        );
        assert!(out.is_empty(), "{out:?}");
        assembly.push_slot(
            vec![
                (record(t2, 1500), 2, data("THREE")),
                (
                    record(t2, 1518),
                    2,
                    FrameText {
                        kind: 2,
                        from: "<....>".into(),
                        to: "K2ABC/P".into(),
                        command: " ACK".into(),
                        message: "K2ABC/P ACK ".into(),
                        ..Default::default()
                    },
                ),
            ],
            &mut out,
        );
        assert_eq!(out.len(), 2, "{out:?}");
        assert_eq!(out[0].message, "ONE TWO THREE");
        assert_eq!(out[1].message, "K1ABC/P: K2ABC/P ACK ");
        assert!(out.iter().all(|r| r.js8.as_ref().unwrap().complete));
    }

    #[test]
    fn js8_checks_the_utc_range_before_running_helpers() {
        let mut backend = Js8Backend {
            decoder: PathBuf::new(),
            text: PathBuf::new(),
            dir: tempfile::tempdir().unwrap(),
            mode: Mode::Js8,
            slice: "js8".into(),
            dial_hz: 14_078_000,
            assembly: Assembly::default(),
        };
        for utc in [
            datetime!(9999-12-31 23:59:45 -08:00),
            datetime!(0000-01-01 00:00 +01:00),
        ] {
            let slot = Slot {
                utc,
                pcm: vec![0; Mode::Js8.frames_per_slot()],
                clipped: 0,
            };
            let error = backend.decode_slot(slot, &Cancel::new()).unwrap_err();
            assert_eq!(
                error.to_string(),
                "Decoder slots require a UTC year from 0000 through 9999."
            );
        }
    }

    #[test]
    fn slot_outputs_follow_input_order() {
        let utc = datetime!(2026-12-04 12:00 UTC);
        let mut out = Vec::new();
        Assembly::default().push_slot(
            vec![
                (record(utc, 1500), 3, data("STANDALONE")),
                (record(utc, 1600), 2, data("ORPHAN")),
            ],
            &mut out,
        );
        assert_eq!(
            out.iter().map(|r| r.df_hz).collect::<Vec<_>>(),
            [1500, 1600]
        );
    }

    #[cfg(unix)]
    #[test]
    fn line_feeds_survive_checksum_verification_but_render_as_spaces() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        // The 16-bit checksum is LV- for HELLO\nWORLD and 5GA for HELLO WORLD.
        let helper = dir.path().join("js8");
        std::fs::write(
            &helper,
            r#"#!/bin/sh
case "$1" in
  -8) ;;
  --verify)
    test "$2" = 16 && test "$3" = "$(printf 'HELLO\nWORLD LV-')" || exit 1
    printf 'HELLO\nWORLD'
    exit ;;
  *)
    case "$3" in
      Vk64SUuXusa0)
        printf '%s' '{"kind":3,"message":"K1ABC: K2ABC MSG ","compound":"","from":"K1ABC","to":"K2ABC","command":" MSG","extra":"","checksum":16,"cq":false}'
        exit ;;
      tYuLx7kKF+++) message='HELLO\nWORLD' ;;
      tYuLxFOzoX++) message='HELLO\n\nWORLD' ;;
      tYuKxaUvG+++) message='HELLO\u001aWORLD' ;;
      +Gvf59d+++++) message=' LV-' ;;
      *) exit 1 ;;
    esac
    printf '{"kind":4,"message":"%s","compound":"","from":"","to":"","command":"","extra":"","checksum":0,"cq":false}' "$message"
    exit ;;
esac
for wav do :; done
case "$wav" in
  *120000.wav)
    echo '120000  -5  0.0 1500 A  Vk64SUuXusa0         1   '
    echo '120000  -5  0.0 1600 A  tYuLx7kKF+++         3   '
    echo '120000  -5  0.0 1700 A  tYuKxaUvG+++         3   '
    echo '<DecodeFinished>   3' ;;
  *120015.wav)
    echo '120015  -5  0.0 1500 A  tYuLx7kKF+++         0   '
    echo '<DecodeFinished>   1' ;;
  *120030.wav)
    echo '120030  -5  0.0 1500 A  +Gvf59d+++++         2   '
    echo '120030  -5  0.0 1600 A  tYuLxFOzoX++         1   '
    echo '<DecodeFinished>   2' ;;
  *) exit 1 ;;
esac"#,
        )
        .unwrap();
        std::fs::set_permissions(&helper, std::fs::Permissions::from_mode(0o700)).unwrap();
        let mut backend = Js8Backend {
            decoder: helper.clone(),
            text: helper,
            dir,
            mode: Mode::Js8,
            slice: "js8".into(),
            dial_hz: 14_078_000,
            assembly: Assembly::default(),
        };
        let mut decode = |second| {
            let slot = Slot {
                utc: datetime!(2026-12-04 12:00 UTC) + time::Duration::seconds(second),
                pcm: vec![0; Mode::Js8.frames_per_slot()],
                clipped: 0,
            };
            let result = backend.decode_slot(slot, &Cancel::new()).unwrap();
            assert!(result.rejections.is_empty(), "{result:?}");
            result.decodes
        };
        let standalone = decode(0);
        assert!(decode(15).is_empty());
        let directed = decode(30);
        let partial = backend.finish_segment();
        assert_eq!(standalone.len(), 1, "{standalone:?}");
        assert_eq!(standalone[0].message, "HELLO WORLD");
        assert!(standalone[0].js8.as_ref().unwrap().complete);
        assert_eq!(directed.len(), 1, "{directed:?}");
        assert_eq!(directed[0].message, "K1ABC: K2ABC MSG HELLO WORLD");
        let meta = directed[0].js8.as_ref().unwrap();
        assert!(meta.complete && !directed[0].low_confidence);
        assert_eq!(meta.frames.len(), 3);
        assert_eq!(partial.len(), 1, "{partial:?}");
        assert_eq!(partial[0].message, "HELLO  WORLD");
        assert!(partial[0].low_confidence);
    }

    #[cfg(unix)]
    #[test]
    fn nearby_cq_and_heartbeat_do_not_block_a_join_in_decode_slot() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let script = |name: &str, body: &str| {
            let path = dir.path().join(name);
            std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
            path
        };
        let decoder = script(
            "js8",
            r#"for wav do :; done
stamp=${wav#*_}
stamp=${stamp%.wav}
case "$wav" in
  *120000.wav|*120030.wav|*120100.wav)
    printf '%s  -5  0.0 1500 A  DATA00000001         1   \n' "$stamp"
    printf '%s\n' '<DecodeFinished>   1'
    exit ;;
  *120015.wav) token=2URtg4DOPiD1; df=1508; flags=3 ;;
  *120045.wav) token=HEARTBEAT001; df=1508; flags=3 ;;
  *120115.wav) token=DATA00000003; df=1513; flags=2 ;;
  *) exit 1 ;;
esac
printf '%s  -5  0.0 1504 A  DATA00000002         2   \n' "$stamp"
printf '%s  -5  0.0 %s A  %s         %s   \n' "$stamp" "$df" "$token" "$flags"
printf '%s\n' '<DecodeFinished>   2'"#,
        );
        let text = script(
            "text",
            r#"case "$3" in
  DATA00000001) printf '%s\n' '{"kind":4,"message":"HELLO ","compound":"","from":"","to":"","command":"","extra":"","checksum":0,"cq":false}' ;;
  DATA00000002) printf '%s\n' '{"kind":4,"message":"WORLD","compound":"","from":"","to":"","command":"","extra":"","checksum":0,"cq":false}' ;;
  2URtg4DOPiD1) printf '%s\n' '{"kind":0,"message":"K1ABC: @ALLCALL CQ DX FN42 ","compound":"K1ABC","from":"","to":"","command":"","extra":"","checksum":0,"cq":true}' ;;
  HEARTBEAT001) printf '%s\n' '{"kind":0,"message":"K1ABC: @HB HEARTBEAT FN42 ","compound":"K1ABC","from":"","to":"","command":"","extra":"","checksum":0,"cq":false}' ;;
  DATA00000003) printf '%s\n' '{"kind":4,"message":"OTHER","compound":"","from":"","to":"","command":"","extra":"","checksum":0,"cq":false}' ;;
  *) exit 1 ;;
esac"#,
        );
        let mut backend = Js8Backend {
            decoder,
            text,
            dir: tempfile::tempdir().unwrap(),
            mode: Mode::Js8,
            slice: "js8".into(),
            dial_hz: 14_078_000,
            assembly: Assembly::default(),
        };
        let mut decode = |second| {
            backend
                .decode_slot(
                    Slot {
                        utc: datetime!(2026-12-04 12:00 UTC) + time::Duration::seconds(second),
                        pcm: vec![0; Mode::Js8.frames_per_slot()],
                        clipped: 0,
                    },
                    &Cancel::new(),
                )
                .unwrap()
                .decodes
        };
        for (second, message, cq) in [
            (0, "K1ABC: @ALLCALL CQ DX FN42 ", true),
            (30, "K1ABC: @HB HEARTBEAT FN42 ", false),
        ] {
            assert!(decode(second).is_empty());
            let out = decode(second + 15);
            assert_eq!(out.len(), 2, "{out:?}");
            assert_eq!(out[0].message, "HELLO WORLD");
            assert_eq!(out[1].message, message);
            assert_eq!(out[1].js8.as_ref().unwrap().cq, cq);
            assert!(out.iter().all(|r| {
                let meta = r.js8.as_ref().unwrap();
                meta.complete && !r.low_confidence && meta.frames.iter().all(|f| !f.low_confidence)
            }));
        }
        assert!(decode(60).is_empty());
        let competing = decode(75);
        assert_eq!(competing.len(), 2, "{competing:?}");
        assert!(
            competing
                .iter()
                .all(|r| r.low_confidence && !r.js8.as_ref().unwrap().complete)
        );
    }

    #[test]
    fn standalone_allcall_is_not_a_continuation() {
        let utc = datetime!(2026-12-04 12:00 UTC);
        let mut assembly = Assembly::default();
        let mut out = Vec::new();
        assembly.push_slot(vec![(record(utc, 1500), 1, data("HELLO "))], &mut out);
        assembly.push_slot(
            vec![
                (
                    record(utc + time::Duration::seconds(15), 1509),
                    3,
                    FrameText {
                        kind: 3,
                        from: "K1ABC".into(),
                        to: "@ALLCALL".into(),
                        command: " CQ".into(),
                        message: "K1ABC: @ALLCALL CQ ".into(),
                        cq: true,
                        ..Default::default()
                    },
                ),
                (
                    record(utc + time::Duration::seconds(15), 1491),
                    2,
                    data("WORLD"),
                ),
            ],
            &mut out,
        );
        assert_eq!(out.len(), 2, "{out:?}");
        assert!(
            out.iter()
                .all(|record| record.js8.as_ref().unwrap().complete)
        );
        assert_eq!(
            out.iter()
                .find(|record| record.df_hz == 1500)
                .unwrap()
                .message,
            "HELLO WORLD"
        );
        let cq = out.iter().find(|record| record.df_hz == 1509).unwrap();
        assert_eq!(cq.message, "K1ABC: @ALLCALL CQ ");
        assert!(cq.js8.as_ref().unwrap().cq);
    }

    #[cfg(unix)]
    fn fake_backend(decoder: &str, text: &str) -> Js8Backend {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let script = |name: &str, body: &str| {
            let path = dir.path().join(name);
            std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
            path
        };
        Js8Backend {
            decoder: script("js8", decoder),
            text: script("text", text),
            dir,
            mode: Mode::Js8,
            slice: "js8".into(),
            dial_hz: 14_078_000,
            assembly: Assembly::default(),
        }
    }

    #[cfg(unix)]
    fn slot(second: i64) -> Slot {
        Slot {
            utc: datetime!(2026-12-04 12:00 UTC) + time::Duration::seconds(second),
            pcm: vec![0; Mode::Js8.frames_per_slot()],
            clipped: 0,
        }
    }

    #[cfg(unix)]
    #[test]
    fn direct_retry_does_not_join_frames_across_a_helper_failure() {
        let mut backend = fake_backend(
            r#"for wav do :; done
case "$wav" in
  *120000.wav) echo '120000  -5  0.0 1500 A  DATA00000001         1   ' ;;
  *120015.wav)
    if ! test -f retried; then
      : > retried
      echo 'decoder interrupted' >&2
      exit 1
    fi
    echo '120015  -5  0.0 1502 A  DATA00000002         2   ' ;;
  *) exit 1 ;;
esac
echo '<DecodeFinished>   1'"#,
            r#"case "$3" in
  DATA00000001) text=BEFORE ;;
  DATA00000002) text=AFTER ;;
  *) exit 1 ;;
esac
printf '{"kind":4,"message":"%s","compound":"","from":"","to":"","command":"","extra":"","checksum":0,"cq":false}\n' "$text""#,
        );
        let cancel = Cancel::new();
        let start = backend.decode_slot(slot(0), &cancel).unwrap();
        assert!(start.decodes.is_empty());
        let error = backend.decode_slot(slot(15), &cancel).unwrap_err();
        assert!(error.to_string().contains("decoder interrupted"), "{error}");

        let retry = backend.decode_slot(slot(15), &cancel).unwrap();
        assert_eq!(retry.decodes.len(), 1);
        let record = &retry.decodes[0];
        assert_eq!(record.message, "AFTER");
        assert_eq!(record.df_hz, 1502);
        let meta = record.js8.as_ref().unwrap();
        assert!(record.low_confidence && !meta.complete);
        assert_eq!(meta.frames.len(), 1);
    }

    #[cfg(unix)]
    #[test]
    fn failed_slots_preserve_only_previously_accepted_frames() {
        let mut backend = fake_backend(
            r#"for wav do :; done
stamp=${wav#*_}
case "$wav" in
  *120000.wav|*120030.wav)
    printf '%s  -5  0.0 1500 A  DIRECTED0001         1   \n' "${stamp%.wav}" ;;
  *120015.wav) echo 'WAV decoder failed' >&2; exit 1 ;;
  *120045.wav)
    echo '120045  -5  0.0 1504 A  DIRECTED0002         2   '
    echo '120045  -5  0.0 1600 A  DATA00000001         1   '
    echo '<DecodeFinished>   2'
    exit ;;
  *120100.wav) echo '120100  -5  0.0 1600 A  DATA00000002         2   ' ;;
  *) exit 1 ;;
esac
echo '<DecodeFinished>   1'"#,
            r#"if test "$1" = --verify; then echo 'verification failed' >&2; exit 1; fi
case "$3" in
  DIRECTED0001) echo '{"kind":3,"message":"K1ABC: K2ABC MSG ","compound":"","from":"K1ABC","to":"K2ABC","command":" MSG","extra":"","checksum":16,"cq":false}' ;;
  DIRECTED0002|DATA00000001) echo '{"kind":4,"message":"FAILED","compound":"","from":"","to":"","command":"","extra":"","checksum":0,"cq":false}' ;;
  DATA00000002) echo '{"kind":4,"message":"AFTER","compound":"","from":"","to":"","command":"","extra":"","checksum":0,"cq":false}' ;;
  *) exit 1 ;;
esac"#,
        );
        let cancel = Cancel::new();
        for (second, failure) in [(0, "WAV decoder failed"), (30, "verification failed")] {
            let first = slot(second);
            let utc = first.utc;
            let first = backend.decode_slot(first, &cancel).unwrap();
            assert!(first.decodes.is_empty() && first.rejections.is_empty());
            let mut rejected = Vec::new();
            let error = backend
                .decode_with_rejections(slot(second + 15), &cancel, &mut rejected)
                .unwrap_err();
            assert!(rejected.is_empty());
            assert!(error.to_string().contains(failure), "{error}");
            let partials = backend.finish_segment();
            assert_eq!(partials.len(), 1, "{partials:?}");
            let partial = &partials[0];
            assert_eq!(partial.slot_utc, utc);
            assert_eq!(partial.message, "K1ABC: K2ABC MSG ");
            let meta = partial.js8.as_ref().unwrap();
            assert!(partial.low_confidence && !meta.complete);
            assert_eq!(meta.sender.as_deref(), Some("K1ABC"));
            assert_eq!(meta.frames.len(), 1);
            assert_eq!(meta.frames[0].token, "DIRECTED0001");
            assert!(backend.finish_segment().is_empty());
        }
        let next = backend.decode_slot(slot(60), &cancel).unwrap();
        assert!(next.rejections.is_empty());
        assert_eq!(next.decodes.len(), 1);
        let orphan = &next.decodes[0];
        assert_eq!(orphan.message, "AFTER");
        assert!(orphan.low_confidence && !orphan.js8.as_ref().unwrap().complete);
    }

    #[cfg(unix)]
    #[test]
    fn failed_verifier_does_not_restore_an_already_rejected_message() {
        let mut backend = fake_backend(
            r#"for wav do :; done
case "$wav" in
  *120000.wav)
    echo '120000  -5  0.0 1500 A  DIRECTED0001         1   '
    echo '120000  -5  0.0 1600 A  DIRECTED0001         1   ' ;;
  *120015.wav)
    echo '120015  -5  0.0 1502 A  DATA00000001         0   '
    echo '120015  -5  0.0 1602 A  DATA00000002         0   ' ;;
  *120030.wav)
    echo '120030  -5  0.0 1504 A  DATA00000003         2   '
    echo '120030  -5  0.0 1604 A  DATA00000003         2   ' ;;
  *) exit 1 ;;
esac
echo '<DecodeFinished>   2'"#,
            r#"if test "$1" = --verify; then
  case "$3" in
    BADPAYLOADEND) : > rejected; exit 0 ;;
    KEEPEND) test -f rejected && echo 'second verification failed' >&2; exit 1 ;;
    *) exit 1 ;;
  esac
fi
case "$3" in
  DIRECTED0001) echo '{"kind":3,"message":"K1ABC: K2ABC MSG ","compound":"","from":"K1ABC","to":"K2ABC","command":" MSG","extra":"","checksum":16,"cq":false}'; exit 0 ;;
  DATA00000001) text=BADPAYLOAD ;;
  DATA00000002) text=KEEP ;;
  DATA00000003) text=END ;;
  *) exit 1 ;;
esac
printf '{"kind":4,"message":"%s","compound":"","from":"","to":"","command":"","extra":"","checksum":0,"cq":false}\n' "$text""#,
        );
        let cancel = Cancel::new();
        for second in [0, 15] {
            let result = backend.decode_slot(slot(second), &cancel).unwrap();
            assert!(result.decodes.is_empty() && result.rejections.is_empty());
        }
        let mut rejected = Vec::new();
        let error = backend
            .decode_with_rejections(slot(30), &cancel, &mut rejected)
            .unwrap_err();
        assert_eq!(
            rejected,
            [Js8ChecksumRejection {
                slice: "js8".into(),
                slot_utc: slot(0).utc,
                df_hz: 1500,
            }]
        );
        assert!(
            error.to_string().contains("second verification failed"),
            "{error}"
        );
        let partials = backend.finish_segment();
        assert_eq!(partials.len(), 1, "{partials:?}");
        let partial = &partials[0];
        assert_eq!(partial.df_hz, 1600);
        assert_eq!(partial.message, "K1ABC: K2ABC MSG KEEP");
        let meta = partial.js8.as_ref().unwrap();
        assert!(partial.low_confidence && !meta.complete);
        assert_eq!(meta.sender.as_deref(), Some("K1ABC"));
        assert_eq!(meta.frames.len(), 2);
        assert_eq!(meta.frames[1].token, "DATA00000002");
        assert_eq!(meta.frames[1].df_hz, 1602);
        assert!(backend.finish_segment().is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn checksum_rejection_is_not_a_public_decode() {
        let mut backend = fake_backend(
            r#"wav=
for arg in "$@"; do wav=$arg; done
case "$wav" in
  *120015.wav)
    printf '%s\n' '120015  -5  0.0 1500 A  DIRECTED0001         1   ' '<DecodeFinished>   1' ;;
  *120030.wav)
    printf '%s\n' '120030  -5  0.0 1504 A  DIRECTED0002         2   ' '<DecodeFinished>   1' ;;
  *) echo "unexpected $wav" >&2; exit 1 ;;
esac"#,
            r#"if [ "$1" = "--verify" ]; then exit 0; fi
case "$3" in
  DIRECTED0001) printf '%s\n' '{"kind":3,"message":"K1ABC: K2ABC MSG ","compound":"","from":"K1ABC","to":"K2ABC","command":" MSG","extra":"","checksum":16,"cq":false}' ;;
  DIRECTED0002) printf '%s\n' '{"kind":4,"message":"BADPAYLOAD","compound":"","from":"","to":"","command":"","extra":"","checksum":0,"cq":false}' ;;
  *) echo "unexpected token $3" >&2; exit 1 ;;
esac"#,
        );
        let cancel = Cancel::new();
        let first = backend.decode_slot(slot(15), &cancel).unwrap();
        assert!(first.decodes.is_empty(), "{first:?}");
        assert!(first.rejections.is_empty(), "{first:?}");
        let second = backend.decode_slot(slot(30), &cancel).unwrap();
        assert!(
            second.decodes.is_empty(),
            "rejected text must not be a decode: {:?}",
            second.decodes
        );
        assert_eq!(second.rejections.len(), 1);
        assert_eq!(second.rejections[0].slice, "js8");
        assert_eq!(second.rejections[0].df_hz, 1500);
        assert!(!format!("{second:?}").contains("BADPAYLOAD"));
    }

    #[cfg(unix)]
    mod wav_cleanup {
        use super::*;
        use std::os::unix::fs::PermissionsExt;

        fn decode_error(body: &str) -> crate::Error {
            let dir = tempfile::Builder::new()
                .permissions(std::fs::Permissions::from_mode(0o700))
                .tempdir()
                .unwrap();
            let decoder = dir.path().join("js8");
            // Keep the writable executable out of concurrent test forks.
            let status = Command::new("/bin/sh")
                .args(["-c", r#"printf '%s\n' "$1" > "$0" && chmod 700 "$0""#])
                .arg(&decoder)
                .arg(format!(
                    "#!/bin/sh\nset -eu\nfor wav do :; done\ntest -s \"$wav\"\n{body}"
                ))
                .status()
                .unwrap();
            assert!(status.success());
            let mut backend = Js8Backend {
                decoder,
                text: PathBuf::new(),
                dir: tempfile::tempdir_in(dir.path()).unwrap(),
                mode: Mode::Js8,
                slice: "js8".into(),
                dial_hz: 14_078_000,
                assembly: Assembly::default(),
            };
            let slot = Slot {
                utc: datetime!(2026-12-04 12:00 UTC),
                pcm: vec![0; Mode::Js8.frames_per_slot()],
                clipped: 0,
            };
            let error = backend.decode_slot(slot, &Cancel::new()).unwrap_err();
            assert!(backend.dir.path().read_dir().unwrap().next().is_none());
            error
        }

        #[test]
        fn preserves_exit_status_and_stderr_with_or_without_wav() {
            for body in [
                r#"rm "$wav"; echo 'wrapper failed' >&2; exit 23"#,
                "echo 'wrapper failed' >&2; exit 23",
            ] {
                let error = decode_error(body).to_string();
                assert!(error.contains("exit status: 23"), "{error}");
                assert!(error.contains("wrapper failed"), "{error}");
            }
        }

        #[test]
        fn preserves_parse_error_after_wav_removal() {
            let error = decode_error(r#"rm "$wav"; echo '120000 malformed'"#).to_string();
            assert!(error.contains("unexpected JS8 frame"), "{error}");
        }

        #[test]
        fn reports_missing_wav_after_valid_output() {
            let error = decode_error(r#"rm "$wav"; echo '<DecodeFinished> 0'"#);
            assert_eq!(
                error.downcast_ref::<std::io::Error>().unwrap().kind(),
                std::io::ErrorKind::NotFound
            );
        }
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
        NORMAL_FIRST,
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
        patterns: Option<[&'static str; 2]>,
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
            let patterns = self.patterns.unwrap_or(patterns);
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
        replay_patterns(mode, noise, offset, None)
    }

    fn replay_patterns(
        mode: Mode,
        noise: bool,
        offset: i64,
        patterns: Option<[&'static str; 2]>,
    ) -> Vec<Decode> {
        let fixture = Fixture {
            mode,
            next: 0,
            noise,
            phase: 0.0,
            seed: 1337,
            patterns,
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
            .run_with_diagnostics(
                &Cancel::new(),
                |record| records.push(record),
                |diagnostic| eprintln!("{diagnostic}"),
            )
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
            assert!(records[0].js8.as_ref().unwrap().complete);
            assert_eq!(records[0].js8.as_ref().unwrap().frames.len(), 2);
        }
        assert!(replay(Mode::Js8, true, OFFSET).is_empty());
        assert!(replay(Mode::Js8, false, 1000).is_empty());
    }
    #[test]
    #[ignore = "requires the built tdigi-js8-text helper"]
    fn upstream_cq_classification_survives_assembly() {
        let (_, helper) = helpers(&Cancel::new()).unwrap();
        let mut command = Command::new(&helper);
        command.args(["3", "0", "2URtg4DOPiD1"]);
        let output = run_decoder(command, &helper, Duration::from_secs(5), &Cancel::new()).unwrap();
        let text: FrameText = serde_json::from_str(&output).unwrap();
        assert!(text.cq);
        assert_eq!(text.message.trim(), "K1ABC: @ALLCALL CQ DX FN42");
    }

    // Tokens from helpers/js8/fixture.cpp and v2.2 genjs8. The last
    // mutation is an otherwise valid physical frame with a wrong message checksum.
    #[test]
    #[ignore = "requires system JS8Call 2.2 and built tdigi-js8-text helper"]
    fn directed_compound_and_checksum_through_iq() {
        let directed =
            "4256130235111225361402304700762755464256130375606043436704170664400144024256130";
        let data =
            "4256130271066172660350251573550545134256130707266753131645450504307256124256130";
        let compound =
            "4256130122452143524311062454241221064256130123633675204731540541500142464256130";
        let ack = "4256130715022370416363532461437606254256130223651140753317540772500232544256130";
        let invalid_crc =
            "4256130423247534073200402267264166224256130707266753131645450504047216064256130";
        let records = replay_patterns(Mode::Js8, false, OFFSET, Some([directed, data]));
        assert_eq!(records.len(), 1, "{records:?}");
        assert_eq!(records[0].message, "K1ABC: K2ABC MSG RECEIVE ONLY TEST");
        let meta = records[0].js8.as_ref().unwrap();
        assert_eq!(meta.sender.as_deref(), Some("K1ABC"));
        assert!(meta.complete);
        assert_eq!(meta.frames.len(), 2);
        // The encoded checksum covers "TEST\nTEST", with LF still present.
        let multiline =
            "4256130142605002667522254654221121154256130716447544722601024463777261244256130";
        let records = replay_patterns(Mode::Js8, false, OFFSET, Some([directed, multiline]));
        assert_eq!(records.len(), 1, "{records:?}");
        assert_eq!(records[0].message, "K1ABC: K2ABC MSG TEST TEST");
        assert!(records[0].js8.as_ref().unwrap().complete);
        let records = replay_patterns(Mode::Js8, false, OFFSET, Some([compound, ack]));
        assert_eq!(records.len(), 1, "{records:?}");
        assert_eq!(records[0].message, "K1ABC/P: K2ABC/P ACK ");
        assert!(records[0].js8.as_ref().unwrap().complete);
        let records = replay_patterns(Mode::Js8, false, OFFSET, Some([directed, invalid_crc]));
        assert!(records.is_empty(), "{records:?}");
    }
}
