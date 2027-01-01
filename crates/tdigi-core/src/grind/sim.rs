//! Accelerated FT slots. No hardware handles, saved transmitter settings or reporters.
use super::*;
use crate::{
    Cancel, Decode,
    decoder::{Depth, Jt9Backend},
    radio::{interfaces::RigControl, loopback::LoopbackRadio},
    settings::Settings,
    slot::Slot,
    source::SourceInfo,
    transmit::{WaveEncoder, controller::Controller},
};
use std::{path::Path, sync::Arc, time::Instant};

const CALL: &str = "K0EDL";
const GRID: &str = "OJ11";
// First four stations per mode from the FT demo, with FT4 moved to a second band.
const FT8: [(&str, &str, u32); 4] = [
    ("K1ABC", "FN42", 775),
    ("JA2XYZ", "PM85", 1230),
    ("VK3ABC", "QF22", 2050),
    ("W9XYZ", "EN52", 2650),
];

const FT4: [(&str, &str, u32); 4] = [
    ("N6ABC", "CM87", 620),
    ("JH1DX", "PM95", 1180),
    ("ZL2ABC", "RE78", 1970),
    ("DU1DX", "PK04", 2460),
];

#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Event {
    pub text: String,
    pub utc_millis: i64,
    pub stats: Stats,
    pub log: Option<LoggedQso>,
}

struct Air<'a> {
    encoder: WaveEncoder,
    path: &'a Path,
    cancel: &'a Cancel,
}

impl Air<'_> {
    fn wave(&self, slice: &Slice, text: &str, hz: u32) -> Result<Vec<f32>> {
        self.encoder.encode(
            slice.mode,
            &StandardMessage::parse(text)?,
            hz as f32,
            0.25,
            self.cancel,
        )
    }

    fn decode(
        &self,
        slice: &Slice,
        utc: OffsetDateTime,
        waves: &[Vec<f32>],
    ) -> Result<Vec<Decode>> {
        let mut seed = utc.unix_timestamp() as u32;
        let mut pcm: Vec<_> = (0..slice.mode.frames_per_slot())
            .map(|_| {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                (seed >> 20) as i16 - 2048
            })
            .collect();
        for wave in waves {
            for (sample, x) in pcm[6000..].iter_mut().zip(wave) {
                *sample = sample.saturating_add((x * 32767.0) as i16);
            }
        }
        Jt9Backend::with_depth(
            self.path,
            slice.name.clone(),
            slice.dial_hz as i64,
            slice.mode,
            Depth::Fast,
        )?
        .decode_slot(
            Slot {
                utc,
                pcm,
                clipped: 0,
            },
            self.cancel,
        )
    }

    fn receive(
        &self,
        slice: &Slice,
        utc: OffsetDateTime,
        messages: &[(String, u32)],
    ) -> Result<Vec<Signal>> {
        let waves = messages
            .iter()
            .map(|(text, hz)| self.wave(slice, text, *hz))
            .collect::<Result<Vec<_>>>()?;
        Ok(self
            .decode(slice, utc, &waves)?
            .into_iter()
            .filter(|r| !r.low_confidence)
            .map(|r| Signal {
                slice: slice.clone(),
                utc: r.slot_utc,
                hz: r.df_hz,
                snr: r.snr_db,
                message: r.message,
            })
            .collect())
    }

    fn send(&self, plan: &Proposal, utc: OffsetDateTime) -> Result<Decode> {
        let slice = &plan.slice;
        let wave = self.wave(slice, &plan.message, plan.hz)?;
        let mut radio = LoopbackRadio::new(
            SourceInfo {
                rate_hz: 12000,
                rf_center_hz: slice.dial_hz as i64,
                start_utc: utc,
            },
            vec![],
        )?;
        let mut settings = Settings::default();
        settings.station.call = CALL.into();
        settings.transmit.enabled = true;
        let controller =
            Controller::new(Arc::new(radio.ptt()), std::time::Duration::from_secs(15))?
                .with_parent_cancel(self.cancel.clone());
        controller.enable(&settings)?;
        controller.transmit(
            &mut radio,
            &wave,
            Instant::now() + std::time::Duration::from_millis(205),
        )?;
        let rig = radio.state()?;
        if rig.ptt != Some(false) || rig.frequency_hz != slice.dial_hz || rig.split {
            return Err("Loopback rig fault.".into());
        }
        self.decode(slice, utc, &[radio.captured_audio()?])?
            .into_iter()
            .find(|r| !r.low_confidence && r.message == plan.message)
            .ok_or_else(|| "Loopback could not decode the transmitted FT message.".into())
    }
}

fn stations(round: usize, mode: Mode) -> Vec<(String, &'static str, u32)> {
    (if mode == Mode::Ft4 { FT4 } else { FT8 })
        .iter()
        .enumerate()
        .map(|(i, &(call, grid, hz))| {
            if round == 0 {
                return (call.to_owned(), grid, hz);
            }
            let n = (round - 1) * 4 + i;
            let suffix: String = [676, 26, 1]
                .into_iter()
                .map(|d| (b'A' + (n / d % 26) as u8) as char)
                .collect();
            (format!("N{}{suffix}", n / 17576 % 10), grid, hz)
        })
        .collect()
}

fn answers(heard: &Decode, field: &[(String, &str, u32)]) -> Vec<(String, u32)> {
    let mut words = heard.message.split_whitespace();
    let target = words.next().unwrap_or_default();
    let extra = words.nth(1).unwrap_or_default();
    field
        .iter()
        .filter_map(|(call, grid, hz)| {
            let value = if call == "W9XYZ" {
                return None;
            } else if target == "CQ" {
                grid.to_string()
            } else if target != call || extra == "73" {
                return None;
            } else if matches!(extra, "RR73" | "RRR") {
                "73".into()
            } else if extra.starts_with("R+") || extra.starts_with("R-") {
                "RR73".into()
            } else if extra.starts_with(['+', '-']) {
                format!("R{}", report(heard.snr_db))
            } else {
                report(heard.snr_db)
            };
            Some((format!("{CALL} {call} {value}"), *hz))
        })
        .take(3)
        .collect()
}

pub fn run(
    path: &Path,
    options: Options,
    cancel: &Cancel,
    mut emit: impl FnMut(Event) -> Result<()>,
) -> Result<()> {
    options.validate(true)?;
    let start = Instant::now();
    let session = cancel.child();
    let limit = std::time::Duration::from_secs(options.seconds.into());
    std::thread::scope(|scope| {
        let (finish, wait) = std::sync::mpsc::channel::<()>();
        let token = session.clone();
        if !limit.is_zero() {
            scope.spawn(move || {
                if matches!(
                    wait.recv_timeout(limit),
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout)
                ) {
                    token.cancel();
                }
            });
        }
        let result = simulate(path, options, &session, &mut emit);
        drop(finish);
        if cancel.is_cancelled() || (!limit.is_zero() && start.elapsed() >= limit) {
            return Ok(());
        }
        result
    })
}

fn simulate(
    path: &Path,
    options: Options,
    cancel: &Cancel,
    emit: &mut impl FnMut(Event) -> Result<()>,
) -> Result<()> {
    let mut seq = Sequencer::new(options, CALL, GRID, History::default())?;
    let air = Air {
        encoder: WaveEncoder::new(path)?,
        path,
        cancel,
    };
    let slices: Vec<_> = [(Mode::Ft8, 14_074_000), (Mode::Ft4, 7_047_500)]
        .into_iter()
        .filter(|(mode, _)| options.enabled(*mode))
        .map(|(mode, dial_hz)| Slice {
            name: format!("sim-{mode}"),
            mode,
            dial_hz,
        })
        .collect();
    let start = next_slot(Mode::Ft8, Parity::Even, OffsetDateTime::now_utc())?;
    let mut now = start;
    let mut round = 0;
    let mut rows = Vec::new();
    while !seq.capped() && !cancel.is_cancelled() {
        if !seq.in_contact() && rows.is_empty() {
            now = next_slot(Mode::Ft8, Parity::Even, now)? + Duration::seconds(30);
            for slice in &slices {
                for i in [0, 1] {
                    let utc = now - slice.period() * (2 - i);
                    let messages: Vec<_> = stations(round, slice.mode)
                        .iter()
                        .enumerate()
                        .filter(|(j, _)| *j % 2 == i as usize)
                        .map(|(_, (call, grid, hz))| {
                            (
                                format!(
                                    "{} {call} {grid}",
                                    if options.auto_reply { CALL } else { "CQ" }
                                ),
                                *hz,
                            )
                        })
                        .collect();
                    rows.extend(air.receive(slice, utc, &messages)?);
                }
            }
            if rows.is_empty() {
                return Err("No simulated stations decoded.".into());
            }
        }
        for row in &rows {
            emit(Event {
                utc_millis: (row.utc.unix_timestamp_nanos() / 1_000_000) as i64,
                text: format!("RX {} {} Hz · {}", row.slice.mode, row.hz, row.message),
                stats: seq.stats(now - start),
                log: None,
            })?;
        }
        let note = seq.scan(now, &slices, &rows)?;
        rows.clear();
        if let Some(text) = note {
            emit(Event {
                utc_millis: (now.unix_timestamp_nanos() / 1_000_000) as i64,
                text,
                stats: seq.stats(now - start),
                log: None,
            })?;
            continue;
        }
        if !seq.in_contact() {
            round += 1;
            if round > 43940 {
                return Err("Simulator calls exhausted.".into());
            }
        }
        let Some(plan) = seq.proposal().cloned() else {
            continue;
        };
        let slot = plan.next(now)?;
        let heard = air.send(&plan, slot)?;
        if cancel.is_cancelled() {
            break;
        }
        let mut log = seq.sent(slot, plan.hz)?;
        if let Some(qso) = &mut log {
            qso.comments = "SIM".into();
        }
        now = slot + plan.slice.period();
        emit(Event {
            utc_millis: (slot.unix_timestamp_nanos() / 1_000_000) as i64,
            text: format!(
                "TX {} {} {} Hz · {}",
                plan.slice.mode,
                if plan.odd { "odd" } else { "even" },
                plan.hz,
                heard.message
            ),
            stats: seq.stats(now - start),
            log,
        })?;
        if seq.capped() {
            break;
        }
        let messages = answers(&heard, &stations(round, plan.slice.mode));
        if !messages.is_empty() {
            rows = air.receive(&plan.slice, now, &messages)?;
        }
        now += plan.slice.period();
    }
    Ok(())
}
