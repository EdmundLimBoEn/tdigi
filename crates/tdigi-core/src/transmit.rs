//! Transmit scheduling and signal preparation.

pub mod controller;
pub mod playback;
pub mod resample;
pub mod rigctld;
pub mod safety;
pub mod text;

use crate::{Cancel, Result, decoder::Mode, decoder_process::ProcessTree};
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};
use time::{OffsetDateTime, UtcOffset};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Parity {
    Even,
    Odd,
}

/// First slot boundary of the chosen parity at or after `earliest`.
pub fn next_slot(mode: Mode, parity: Parity, earliest: OffsetDateTime) -> Result<OffsetDateTime> {
    let period = match mode {
        Mode::Ft8 | Mode::Ft4 => mode.period_nanos(),
        _ => return Err("mode does not support timed transmission".into()),
    };
    let nanos = earliest.unix_timestamp_nanos();
    let mut index = nanos.div_euclid(period);
    if nanos.rem_euclid(period) != 0 {
        index += 1;
    }
    let desired = match parity {
        Parity::Even => 0,
        Parity::Odd => 1,
    };
    if index.rem_euclid(2) != desired {
        index += 1;
    }
    Ok(OffsetDateTime::from_unix_timestamp_nanos(index * period)?.to_offset(UtcOffset::UTC))
}

#[derive(Clone, Copy, Debug)]
pub struct SlotSchedule {
    pub slot_utc: OffsetDateTime,
    pub audio_start: Instant,
}

/// Map a UTC slot to a monotonic audio start using a simultaneous clock sample.
pub fn schedule_slot(
    mode: Mode,
    parity: Parity,
    utc_now: OffsetDateTime,
    monotonic_now: Instant,
) -> Result<SlotSchedule> {
    let slot_utc = next_slot(mode, parity, utc_now)?;
    let delay = slot_utc - utc_now + time::Duration::milliseconds(500);
    let delay = Duration::try_from(delay)?;
    let audio_start = monotonic_now
        .checked_add(delay)
        .ok_or("transmit schedule overflow")?;
    Ok(SlotSchedule {
        slot_utc,
        audio_start,
    })
}

/// A standard FT8/FT4 message whose fields can be sent without truncation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StandardMessage(String);

impl StandardMessage {
    pub fn parse(input: &str) -> Result<Self> {
        if input.len() > 35 || !input.is_ascii() || input.bytes().any(|b| b.is_ascii_control()) {
            return Err("invalid standard message".into());
        }
        let normalized = input.to_ascii_uppercase();
        let fields: Vec<_> = normalized
            .split(' ')
            .filter(|part| !part.is_empty())
            .collect();
        let (recipient, sender, extra) = match fields.as_slice() {
            ["CQ", modifier, sender, extra] if cq_modifier(modifier) => {
                (format!("CQ {modifier}"), *sender, Some(*extra))
            }
            ["CQ", modifier, sender]
                if cq_modifier(modifier) && standard_call(sender).is_some() =>
            {
                (format!("CQ {modifier}"), *sender, None)
            }
            [recipient, sender] => (recipient.to_string(), *sender, None),
            [recipient, sender, extra] => (recipient.to_string(), *sender, Some(*extra)),
            _ => return Err("invalid standard message fields".into()),
        };

        let is_cq = recipient == "CQ" || recipient.starts_with("CQ ");
        let recipient_call = standard_call(&recipient);
        let sender_call = standard_call(sender).ok_or("invalid sender callsign")?;
        if !is_cq && recipient != "DE" && recipient != "QRZ" && recipient_call.is_none() {
            return Err("invalid recipient callsign".into());
        }
        if recipient_call
            .is_some_and(|suffix| suffix != b' ' && sender_call != b' ' && suffix != sender_call)
        {
            return Err("incompatible callsign suffixes".into());
        }
        if let Some(extra) = extra
            && !(grid4(extra) || (!is_cq && report(extra)))
        {
            return Err("invalid standard message exchange".into());
        }
        Ok(Self(fields.join(" ")))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

fn cq_modifier(value: &str) -> bool {
    (value.len() == 3 && value.bytes().all(|b| b.is_ascii_digit()))
        || ((1..=4).contains(&value.len()) && value.bytes().all(|b| b.is_ascii_uppercase()))
}

fn standard_call(value: &str) -> Option<u8> {
    let (base, suffix) = if let Some(base) = value.strip_suffix("/P") {
        (base, b'P')
    } else if let Some(base) = value.strip_suffix("/R") {
        (base, b'R')
    } else {
        (value, b' ')
    };
    let b = base.as_bytes();
    let valid = if let Some(suffix) = base.strip_prefix("3DA0") {
        (1..=3).contains(&suffix.len()) && suffix.bytes().all(|c| c.is_ascii_uppercase())
    } else if b.len() >= 5
        && base.starts_with("3X")
        && b[2].is_ascii_uppercase()
        && b[3].is_ascii_digit()
    {
        (5..=7).contains(&b.len()) && b[4..].iter().all(u8::is_ascii_uppercase)
    } else {
        let digit = if b.len() >= 3 && b[1].is_ascii_digit() {
            1
        } else if b.len() >= 4 && b[2].is_ascii_digit() {
            2
        } else {
            return None;
        };
        (1..=3).contains(&(b.len() - digit - 1))
            && b[..digit].iter().all(u8::is_ascii_alphanumeric)
            && b[..digit].iter().any(u8::is_ascii_uppercase)
            && b[digit + 1..].iter().all(u8::is_ascii_uppercase)
    };
    valid.then_some(suffix)
}

fn grid4(value: &str) -> bool {
    let b = value.as_bytes();
    b.len() == 4
        && (b'A'..=b'R').contains(&b[0])
        && (b'A'..=b'R').contains(&b[1])
        && b[2].is_ascii_digit()
        && b[3].is_ascii_digit()
}

fn report(value: &str) -> bool {
    if matches!(value, "RRR" | "RR73" | "73") {
        return true;
    }
    let report = value.strip_prefix('R').unwrap_or(value);
    let b = report.as_bytes();
    if b.len() != 3 || !matches!(b[0], b'+' | b'-') || !b[1..].iter().all(u8::is_ascii_digit) {
        return false;
    }
    report.parse::<i32>().is_ok_and(|n| (-50..=49).contains(&n))
}

pub struct WaveEncoder {
    executable: PathBuf,
}

impl WaveEncoder {
    pub fn new(executable: &Path) -> Result<Self> {
        Ok(Self {
            executable: crate::decoder::resolve_executable(executable)?,
        })
    }

    /// Prepare mono 12 kHz samples before any PTT operation.
    pub fn encode(
        &self,
        mode: Mode,
        message: &StandardMessage,
        frequency_hz: f32,
        level: f32,
        cancel: &Cancel,
    ) -> Result<Vec<f32>> {
        let (mode_arg, frames) = match mode {
            Mode::Ft8 => ("8", 151_680),
            Mode::Ft4 => ("4", 60_480),
            _ => return Err("unsupported transmit mode".into()),
        };
        if !frequency_hz.is_finite()
            || !(100.0..=3000.0).contains(&frequency_hz)
            || !level.is_finite()
            || !(0.0..=1.0).contains(&level)
            || level == 0.0
        {
            return Err("invalid transmit audio settings".into());
        }
        if cancel.is_cancelled() {
            return Err("transmit encoding cancelled".into());
        }
        let workdir = tempfile::Builder::new().prefix("tdigi-tx-").tempdir()?;
        let output = workdir.path().join("wave.pcm");
        let mut command = Command::new(&self.executable);
        command
            .current_dir(workdir.path())
            .args([
                "--tdigi-tx-wave",
                mode_arg,
                message.as_str(),
                &frequency_hz.to_string(),
                &level.to_string(),
            ])
            .arg(&output)
            .env("LC_ALL", "C")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        #[cfg(target_os = "linux")]
        crate::decoder::isolate_host_decoder(&mut command, &self.executable);
        let (mut child, mut tree) = ProcessTree::spawn(&mut command)?;
        let deadline = Instant::now() + Duration::from_secs(10);
        let result: Result<()> = loop {
            match tree.has_exited(&mut child) {
                Ok(true) => break Ok(()),
                Err(error) => break Err(error.into()),
                Ok(false) => {}
            }
            if cancel.is_cancelled() {
                break Err("transmit encoding cancelled".into());
            }
            if Instant::now() >= deadline {
                break Err("transmit encoding timed out".into());
            }
            thread::sleep(Duration::from_millis(10));
        };
        if tree.reaped() {
            return Err("transmit encoder was reaped by another process handler".into());
        }
        let terminated = tree.terminate();
        if result.is_err() {
            let _ = child.kill();
        }
        let status = child.wait()?;
        result?;
        terminated?;
        if !status.success() {
            return Err(format!("transmit encoder exited with {status}").into());
        }
        let mut bytes = Vec::with_capacity(frames * 2);
        fs::File::open(output)?
            .take((frames * 2 + 1) as u64)
            .read_to_end(&mut bytes)?;
        decode_pcm(&bytes, frames)
    }
}

fn decode_pcm(bytes: &[u8], frames: usize) -> Result<Vec<f32>> {
    if bytes.len() != frames * 2 {
        return Err("transmit encoder produced an invalid audio length".into());
    }
    let samples: Vec<_> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|sample| i16::from_le_bytes(*sample) as f32 / 32767.0)
        .collect();
    if !valid_waveform(&samples) {
        return Err(
            "Transmit audio is silent or out of range. Check the level and encoder.".into(),
        );
    }
    Ok(samples)
}

fn valid_waveform(samples: &[f32]) -> bool {
    samples.iter().any(|&sample| sample != 0.0) && samples.iter().all(|sample| sample.abs() <= 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::macros::datetime;

    #[test]
    fn tx_pcm_must_retain_a_signal_after_quantization() {
        for frames in [60_480, 151_680] {
            let mut pcm = vec![0_u8; frames * 2];
            assert!(decode_pcm(&pcm, frames).is_err());

            // A single quantization step must survive without amplification.
            let last = (frames - 1) * 2;
            pcm[last..].copy_from_slice(&(-1_i16).to_le_bytes());
            let audio = decode_pcm(&pcm, frames).unwrap();
            assert_eq!(audio.len(), frames);
            assert_eq!(audio[frames - 1], -1.0 / 32767.0);
            assert!(audio[..frames - 1].iter().all(|&sample| sample == 0.0));
            assert!(decode_pcm(&pcm[..last], frames).is_err());

            pcm[..2].copy_from_slice(&i16::MIN.to_le_bytes());
            assert!(decode_pcm(&pcm, frames).is_err());
        }
    }

    #[test]
    fn ft8_slots_are_aligned_and_alternate_across_midnight() {
        let t = datetime!(2026-12-04 23:59:45 UTC);
        assert_eq!(next_slot(Mode::Ft8, Parity::Odd, t).unwrap(), t);
        assert_eq!(
            next_slot(Mode::Ft8, Parity::Even, t).unwrap(),
            datetime!(2026-12-05 00:00:00 UTC)
        );
        assert_eq!(
            next_slot(Mode::Ft8, Parity::Odd, t + time::Duration::nanoseconds(1)).unwrap(),
            datetime!(2026-12-05 00:00:15 UTC)
        );
    }

    #[test]
    fn ft4_slots_keep_half_second_boundaries_and_use_utc() {
        let t = datetime!(2026-12-05 08:00:00.1 +08:00);
        assert_eq!(
            next_slot(Mode::Ft4, Parity::Odd, t).unwrap(),
            datetime!(2026-12-05 00:00:07.5 UTC)
        );
        assert_eq!(
            next_slot(Mode::Ft4, Parity::Even, t).unwrap(),
            datetime!(2026-12-05 00:00:15 UTC)
        );
    }

    #[test]
    fn scheduled_audio_uses_the_next_utc_slot_with_nominal_delay() {
        let now = datetime!(2026-12-05 00:00:06.25 UTC);
        let clock = Instant::now();
        let schedule = schedule_slot(Mode::Ft4, Parity::Odd, now, clock).unwrap();
        assert_eq!(schedule.slot_utc, datetime!(2026-12-05 00:00:07.5 UTC));
        assert_eq!(
            schedule.audio_start.duration_since(clock),
            Duration::from_millis(1750)
        );
    }

    #[test]
    fn pre_epoch_and_streaming_modes() {
        let t = datetime!(1969-12-31 23:59:52.5 UTC);
        assert_eq!(next_slot(Mode::Ft4, Parity::Odd, t).unwrap(), t);
        assert_eq!(
            next_slot(Mode::Ft4, Parity::Even, t).unwrap(),
            datetime!(1970-01-01 00:00:00 UTC)
        );
        assert!(next_slot(Mode::Cw, Parity::Even, t).is_err());
    }

    #[test]
    fn slot_selection_stays_aligned_for_varied_timestamps() {
        let mut seed = 0x9e37_79b9_u64;
        for _ in 0..10_000 {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            let nanos = (seed as i64 as i128) % 10_000_000_000_000_000;
            let earliest = OffsetDateTime::from_unix_timestamp_nanos(nanos).unwrap();
            for (mode, period) in [(Mode::Ft8, 15_000_000_000), (Mode::Ft4, 7_500_000_000)] {
                for (parity, target) in [(Parity::Even, 0), (Parity::Odd, 1)] {
                    let chosen = next_slot(mode, parity, earliest)
                        .unwrap()
                        .unix_timestamp_nanos();
                    assert!(chosen >= nanos && chosen - nanos < 2 * period);
                    assert_eq!(chosen.rem_euclid(period), 0);
                    assert_eq!((chosen / period).rem_euclid(2), target);
                }
            }
        }
    }

    #[test]
    fn standard_messages_are_normalized_without_losing_fields() {
        for (input, expected) in [
            (" cq  k0edl oj11 ", "CQ K0EDL OJ11"),
            ("CQ DX K1ABC FN42", "CQ DX K1ABC FN42"),
            ("CQ DX K1ABC", "CQ DX K1ABC"),
            ("K1ABC K0EDL R-12", "K1ABC K0EDL R-12"),
            ("K1ABC/P K0EDL/P RR73", "K1ABC/P K0EDL/P RR73"),
            ("CQ 3DA0ABC KG53", "CQ 3DA0ABC KG53"),
        ] {
            assert_eq!(StandardMessage::parse(input).unwrap().as_str(), expected);
        }
    }

    #[test]
    fn rejects_messages_that_could_be_truncated_or_changed() {
        for input in [
            "",
            "CQ K0EDL OJ11 EXTRA",
            "CQ K0EDL OJ11EXTRA",
            "CQ K0EDL ZZ99",
            "CQ K0EDL -12",
            "K1ABC K0EDL R-99",
            "K1ABC/R K0EDL/P 73",
            "CQ K0EDL/QRPP OJ11",
            "CQ K0EDL OJ11\n",
            "CQ K0EDL ØJ11",
        ] {
            assert!(StandardMessage::parse(input).is_err(), "{input:?}");
        }
    }

    #[test]
    fn arbitrary_message_inputs_never_panic() {
        let alphabet = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789/ +-?\n\0";
        let mut seed = 1234_u64;
        for _ in 0..20_000 {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            let len = (seed as usize) % 48;
            let mut input = String::new();
            for _ in 0..len {
                seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
                input.push(char::from(alphabet[(seed >> 32) as usize % alphabet.len()]));
            }
            if let Ok(message) = StandardMessage::parse(&input) {
                assert_eq!(StandardMessage::parse(message.as_str()).unwrap(), message);
            }
        }
    }

    #[test]
    #[ignore = "requires TDIGI_TEST_TX_JT9 pointing to the rebuilt bundled jt9"]
    fn loopback_waveforms_decode_with_bundled_jt9() {
        use crate::{decoder::Jt9Backend, radio::loopback::LoopbackTx, slot::Slot};

        let executable = std::env::var_os("TDIGI_TEST_TX_JT9").unwrap();
        let path = Path::new(&executable);
        let encoder = WaveEncoder::new(path).unwrap();
        let message = StandardMessage::parse("CQ K0EDL OJ11").unwrap();
        let cancel = Cancel::new();
        for mode in [Mode::Ft8, Mode::Ft4] {
            assert!(
                encoder
                    .encode(mode, &message, 1500.0, 0.000001, &cancel)
                    .is_err()
            );
            let quiet = encoder
                .encode(mode, &message, 1500.0, 0.00002, &cancel)
                .unwrap();
            assert!(quiet.contains(&(1.0 / 32767.0)));
            assert!(quiet.contains(&(-1.0 / 32767.0)));

            let radio = LoopbackTx::default();
            let controller = controller::Controller::new(
                std::sync::Arc::new(radio.ptt()),
                Duration::from_secs(20),
            )
            .unwrap();
            let mut settings = crate::settings::Settings::default();
            settings.transmit.enabled = true;
            settings.station.call = "K0EDL".into();
            controller.enable(&settings).unwrap();
            let mut sink = radio.audio_sink(12_000).unwrap();
            let samples = encoder
                .encode(mode, &message, 1500.0, 0.5, &cancel)
                .unwrap();
            controller
                .transmit(
                    &mut sink,
                    &samples,
                    Instant::now() + Duration::from_millis(20),
                )
                .unwrap();
            let captured = radio.captured_audio().unwrap();
            assert!(!radio.is_keyed());
            let mut pcm = vec![0_i16; mode.frames_per_slot()];
            for (dst, sample) in pcm[6000..].iter_mut().zip(captured) {
                *dst = (sample * 32767.0).round() as i16;
            }
            let slot = Slot {
                utc: datetime!(2026-12-05 00:00 UTC),
                pcm,
                clipped: 0,
            };
            let mut decoder =
                Jt9Backend::with_mode(path, "loopback".into(), 14_074_000, mode).unwrap();
            let rows = decoder.decode_slot(slot, &cancel).unwrap();
            assert!(
                rows.iter()
                    .any(|row| row.message == message.as_str() && row.df_hz.abs_diff(1500) <= 4),
                "{rows:?}"
            );
        }
    }
}
