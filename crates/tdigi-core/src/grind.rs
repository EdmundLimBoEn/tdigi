//! FT sequencing shared by supervised contacts, auto-reply and the Grind simulator.
//! A proposal is inert. Only confirmed sends open a partner's reply window.
pub mod sim;
#[cfg(test)]
mod tests;

use crate::{
    Result, adif,
    awards::Qso,
    decoder::Mode,
    dxcc::CountryFile,
    reporter::{normalize_grid, parse_message},
    transmit::{Parity, StandardMessage, next_slot},
    wsjt_udp::logged::LoggedQso,
};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use time::{Duration, OffsetDateTime};

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Options {
    pub ft8: bool,
    pub ft4: bool,
    pub auto_reply: bool,
    pub idle_cq: bool,
    pub cq_odd: Option<bool>,
    pub max_qsos: u32,
    pub seconds: u32,
    pub repeats: u16,
    pub slots: u16,
    pub cooldown_minutes: u16,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            ft8: true,
            ft4: true,
            auto_reply: false,
            idle_cq: false,
            cq_odd: None,
            max_qsos: 5,
            seconds: 900,
            repeats: 3,
            slots: 6,
            cooldown_minutes: 10,
        }
    }
}

impl Options {
    pub fn validate(&self, simulation: bool) -> Result<()> {
        if (!self.ft8 && !self.ft4)
            || self.repeats == 0
            || self.slots == 0
            || self.cooldown_minutes == 0
        {
            return Err("Choose an FT mode and positive retry and cooldown limits.".into());
        }
        if !simulation
            && (!(1..=50).contains(&self.max_qsos) || !(1..=3600).contains(&self.seconds))
        {
            return Err("Supervised sessions require 1–50 QSOs and 1–3600 seconds.".into());
        }
        Ok(())
    }

    fn enabled(&self, mode: Mode) -> bool {
        matches!(mode, Mode::Ft8) && self.ft8 || matches!(mode, Mode::Ft4) && self.ft4
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Slice {
    pub name: String,
    pub mode: Mode,
    pub dial_hz: u64,
}

impl Slice {
    pub fn period(&self) -> Duration {
        Duration::nanoseconds(self.mode.period_nanos() as i64)
    }
}

#[derive(Clone, Debug)]
pub struct Signal {
    pub slice: Slice,
    pub utc: OffsetDateTime,
    pub hz: u32,
    pub snr: i32,
    pub message: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Proposal {
    pub slice: Slice,
    pub hz: u32,
    pub odd: bool,
    pub message: String,
}

impl Proposal {
    pub fn next(&self, now: OffsetDateTime) -> Result<OffsetDateTime> {
        next_slot(
            self.slice.mode,
            if self.odd { Parity::Odd } else { Parity::Even },
            now,
        )
    }
}

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Stats {
    pub qsos: u32,
    pub attempts: u32,
    pub per_hour: f64,
    pub success_percent: f64,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Key {
    call: String,
    band: String,
    mode: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    Grid,
    Report,
    RogerReport,
    Roger73,
    SignOff,
}

struct Partner {
    key: Key,
    grid: String,
    sent: String,
    received: String,
    step: Step,
    last_heard: OffsetDateTime,
    first: Option<OffsetDateTime>,
    waiting: Option<OffsetDateTime>,
    repeats: u16,
    slots: u16,
}

#[derive(Default)]
pub struct History {
    worked: HashSet<Key>,
    entities: HashSet<u16>,
    squares: HashSet<String>,
    cooldown: HashMap<Key, OffsetDateTime>,
}

impl History {
    /// Read the local log at session start, including imports and manual edits.
    /// A field installation may have only the older award store.
    pub fn import_local(&mut self, countries: &CountryFile) -> Result<()> {
        let path = dirs::data_dir()
            .ok_or("Missing application data directory")?
            .join("org.tdigi.desktop")
            .join("contacts.sqlite3");
        self.read_contacts(&path, countries)
    }

    fn read_contacts(&mut self, path: &std::path::Path, countries: &CountryFile) -> Result<()> {
        if !path.try_exists()? {
            return Ok(());
        }
        let db = rusqlite::Connection::open_with_flags(
            path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )?;
        let mut stmt = db.prepare("SELECT fields FROM contacts")?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let fields = serde_json::from_str(&row.get::<_, String>(0)?)?;
            self.import(&adif::to_qso(&fields, countries)?);
        }
        Ok(())
    }

    pub fn import(&mut self, qso: &Qso) {
        self.worked.insert(Key {
            call: qso.call.clone(),
            band: qso.band.to_ascii_lowercase(),
            mode: qso.mode.clone(),
        });
        self.entities.extend(qso.dxcc.filter(|n| *n != 0));
        if let Some(grid) = qso.grid.as_deref().and_then(|s| s.get(..4)) {
            self.squares.insert(grid.to_ascii_uppercase());
        }
    }

    /// Clear only the chosen partner's timeout. Never erase a logged contact.
    pub fn retry(&mut self, call: &str, band: &str, mode: Mode) {
        self.cooldown.remove(&Key {
            call: call.to_ascii_uppercase(),
            band: band.to_ascii_lowercase(),
            mode: mode.to_string(),
        });
    }
}

pub struct Sequencer {
    options: Options,
    my_call: String,
    my_grid: String,
    pub history: History,
    countries: CountryFile,
    last_timeout: Option<(String, String, Mode)>,
    partner: Option<Partner>,
    proposal: Option<Proposal>,
    idle_until: Option<OffsetDateTime>,
    stats: Stats,
}

pub fn report(snr: i32) -> String {
    format!("{:+03}", snr.clamp(-30, 30))
}

fn odd(utc: OffsetDateTime, mode: Mode) -> bool {
    utc.unix_timestamp_nanos()
        .div_euclid(mode.period_nanos())
        .rem_euclid(2)
        == 1
}

impl Sequencer {
    pub fn new(options: Options, call: &str, grid: &str, history: History) -> Result<Self> {
        options.validate(true)?;
        let grid = normalize_grid(grid).ok_or("Set a valid station grid.")?;
        let my_grid = grid[..4].to_string();
        let my_call = StandardMessage::parse(&format!("CQ {call} {my_grid}"))?
            .sender()
            .to_owned();
        Ok(Self {
            options,
            my_call,
            my_grid,
            history,
            countries: CountryFile::bundled(),
            last_timeout: None,
            partner: None,
            proposal: None,
            idle_until: None,
            stats: Stats::default(),
        })
    }

    pub fn stats(&self, elapsed: Duration) -> Stats {
        let mut stats = self.stats.clone();
        stats.per_hour = 3600.0 * f64::from(stats.qsos) / elapsed.as_seconds_f64().max(1.0);
        stats.success_percent = 100.0 * f64::from(stats.qsos) / f64::from(stats.attempts.max(1));
        stats
    }

    pub fn capped(&self) -> bool {
        self.options.max_qsos != 0 && self.stats.qsos >= self.options.max_qsos
    }

    pub fn proposal(&self) -> Option<&Proposal> {
        self.proposal
            .as_ref()
            .filter(|_| self.partner.as_ref().is_none_or(|p| p.waiting.is_none()))
    }

    pub fn last_timeout(&mut self) -> Option<(String, String, Mode)> {
        self.last_timeout.take()
    }

    pub fn in_contact(&self) -> bool {
        self.partner.is_some()
    }

    /// Pass only current, enabled receiver slices and reliable decodes from their current RF epoch.
    /// Returns a feed note when a partner is abandoned.
    pub fn scan(
        &mut self,
        now: OffsetDateTime,
        slices: &[Slice],
        rows: &[Signal],
    ) -> Result<Option<String>> {
        self.scan_with_latency(now, slices, rows, Duration::ZERO)
    }

    /// Live JT9 results can arrive after the receiver has collected the full period.
    pub fn scan_live(
        &mut self,
        now: OffsetDateTime,
        slices: &[Slice],
        rows: &[Signal],
    ) -> Result<Option<String>> {
        self.scan_with_latency(now, slices, rows, Duration::seconds(3))
    }

    fn scan_with_latency(
        &mut self,
        now: OffsetDateTime,
        slices: &[Slice],
        rows: &[Signal],
        latency: Duration,
    ) -> Result<Option<String>> {
        if self.capped() {
            return Ok(None);
        }
        let current = |row: &&Signal| {
            self.options.enabled(row.slice.mode)
                && slices.contains(&row.slice)
                && row.utc <= now
                && now - row.utc <= row.slice.period() * 3
                && row
                    .utc
                    .unix_timestamp_nanos()
                    .rem_euclid(row.slice.mode.period_nanos())
                    == 0
                && (200..=2900).contains(&row.hz)
        };
        let rows: Vec<_> = rows
            .iter()
            .filter(current)
            .filter_map(|r| Some((r, parse_message(&r.message)?)))
            .collect();
        if let Some(p) = &mut self.partner {
            let plan = self.proposal.as_mut().unwrap();
            if !slices.contains(&plan.slice) {
                return Err("Active slice was lost.".into());
            }
            let other = rows.iter().any(|(r, m)| {
                r.slice == plan.slice
                    && m.sender == p.key.call
                    && m.addressee.as_ref().is_some_and(|to| to != &self.my_call)
            });
            let latest = rows
                .iter()
                .filter(|(r, m)| r.slice == plan.slice && m.sender == p.key.call)
                .map(|(r, _)| r.utc)
                .max();
            if let Some(utc) = latest {
                p.last_heard = p.last_heard.max(utc);
                plan.odd = !odd(p.last_heard, plan.slice.mode);
            } else if p.first.is_none() {
                self.partner = None;
                self.proposal = None;
                return Ok(None);
            }
            let mut abandon = other;
            if !other && let Some(sent) = p.waiting {
                let reply = sent + plan.slice.period();
                let extra = rows.iter().find_map(|(r, m)| {
                    (r.utc == reply
                        && r.slice == plan.slice
                        && m.sender == p.key.call
                        && m.addressee.as_ref() == Some(&self.my_call))
                    .then(|| StandardMessage::parse(&r.message).ok())?
                    .map(|message| {
                        message
                            .as_str()
                            .split_whitespace()
                            .nth(2)
                            .unwrap_or("")
                            .to_owned()
                    })
                });
                if extra.is_none() && now < reply + plan.slice.period() + latency {
                    return Ok(None);
                }
                p.waiting = None;
                let next = match (p.step, extra.as_deref()) {
                    (Step::Grid, Some(value)) if value.starts_with(['+', '-']) => {
                        p.received = value.into();
                        Some((Step::RogerReport, format!("R{}", p.sent)))
                    }
                    (Step::Report, Some(value))
                        if value.starts_with("R+") || value.starts_with("R-") =>
                    {
                        p.received = value[1..].into();
                        Some((Step::Roger73, "RR73".into()))
                    }
                    (Step::RogerReport, Some("RR73" | "RRR")) => Some((Step::SignOff, "73".into())),
                    _ => None,
                };
                if let Some((step, field)) = next {
                    p.step = step;
                    plan.message = format!("{} {} {field}", p.key.call, self.my_call);
                    p.repeats = 0;
                    p.slots = 0;
                } else {
                    // Charge just this confirmed addressed TX and its RX window, once.
                    p.slots = p.slots.saturating_add(2);
                    p.repeats = if extra.is_some() {
                        p.repeats.saturating_add(1)
                    } else {
                        0
                    };
                    abandon = p.repeats >= self.options.repeats || p.slots >= self.options.slots;
                }
            }
            if abandon {
                let call = p.key.call.clone();
                if p.first.is_some() {
                    self.last_timeout =
                        Some((p.key.call.clone(), p.key.band.clone(), plan.slice.mode));
                    self.history.cooldown.insert(
                        p.key.clone(),
                        now + Duration::minutes(self.options.cooldown_minutes.into()),
                    );
                }
                self.partner = None;
                self.proposal = None;
                return Ok(Some(format!(
                    "{call} · {}",
                    if other {
                        "Working another station"
                    } else {
                        "Gave up: not copying us"
                    }
                )));
            }
            return Ok(None);
        }
        self.history.cooldown.retain(|_, until| *until > now);
        let best = rows
            .iter()
            .filter_map(|(row, m)| {
                let directed = m.addressee.as_ref() == Some(&self.my_call);
                if m.sender == self.my_call
                    || !(directed || m.cq && !self.options.auto_reply)
                    || now - row.utc > row.slice.period() * 2 + latency
                    || StandardMessage::parse(&row.message).is_err()
                    || rows.iter().any(|(r, other)| {
                        r.slice == row.slice && other.sender == m.sender && r.utc > row.utc
                    })
                    || rows.iter().any(|(_, busy)| {
                        !busy.cq
                            && (busy.sender == m.sender
                                && busy.addressee.as_ref() != Some(&self.my_call)
                                || busy.addressee.as_ref() == Some(&m.sender))
                    })
                {
                    return None;
                }
                let field = row.message.split_whitespace().nth(2).unwrap_or("");
                if directed && m.grid.is_none() && !field.starts_with(['+', '-']) {
                    return None;
                }
                let key = Key {
                    call: m.sender.clone(),
                    band: adif::band_from_hz(row.slice.dial_hz)?.into(),
                    mode: row.slice.mode.to_string(),
                };
                if self.history.worked.contains(&key) || self.history.cooldown.contains_key(&key) {
                    return None;
                }
                let entity = self.countries.lookup(&m.sender).and_then(|e| e.dxcc_code);
                let rank = (
                    directed,
                    entity.is_some_and(|e| !self.history.entities.contains(&e)),
                    m.grid
                        .as_ref()
                        .is_some_and(|g| !self.history.squares.contains(g)),
                    row.snr,
                    row.utc,
                );
                Some((rank, key, *row, m, field))
            })
            .max_by_key(|entry| entry.0);
        if let Some((_, key, row, m, field)) = best {
            let sent = report(row.snr);
            let (step, text, received) = if m.cq {
                (Step::Grid, self.my_grid.clone(), String::new())
            } else if m.grid.is_some() {
                (Step::Report, sent.clone(), String::new())
            } else {
                (Step::RogerReport, format!("R{sent}"), field.to_owned())
            };
            let message = format!("{} {} {text}", key.call, self.my_call);
            StandardMessage::parse(&message)?;
            self.proposal = Some(Proposal {
                slice: row.slice.clone(),
                hz: row.hz,
                odd: !odd(row.utc, row.slice.mode),
                message,
            });
            self.partner = Some(Partner {
                key,
                grid: m.grid.clone().unwrap_or_default(),
                sent,
                received,
                step,
                last_heard: row.utc,
                first: None,
                waiting: None,
                repeats: 0,
                slots: 0,
            });
        } else if self.options.idle_cq
            && self.idle_until.is_none_or(|at| now >= at)
            && let Some(slice) = slices.iter().find(|s| self.options.enabled(s.mode))
        {
            let traffic = |parity| {
                rows.iter()
                    .filter(|(r, _)| r.slice == *slice && odd(r.utc, slice.mode) == parity)
                    .count()
            };
            let cq_odd = self
                .options
                .cq_odd
                .unwrap_or_else(|| traffic(true) < traffic(false));
            self.proposal = Some(Proposal {
                slice: slice.clone(),
                hz: 1500,
                odd: cq_odd,
                message: format!("CQ {} {}", self.my_call, self.my_grid),
            });
        }
        Ok(None)
    }

    /// Commit only after the sender confirms playback and PTT release.
    pub fn sent(&mut self, slot: OffsetDateTime, hz: u32) -> Result<Option<LoggedQso>> {
        let plan = self.proposal().ok_or("No pending FT message.")?;
        if plan.next(slot)? != slot || !(100..=3000).contains(&hz) {
            return Err("Invalid FT slot or offset.".into());
        }
        let slice = plan.slice.clone();
        let Some(p) = self.partner.as_mut() else {
            self.idle_until = Some(slot + slice.period() * 2);
            self.proposal = None;
            return Ok(None);
        };
        if p.first.is_none() {
            self.stats.attempts += 1;
        }
        let time_on = *p.first.get_or_insert(slot);
        if !matches!(p.step, Step::Roger73 | Step::SignOff) {
            p.waiting = Some(slot);
            return Ok(None);
        }
        use time::format_description::well_known::Rfc3339;
        let log: LoggedQso = serde_json::from_value(serde_json::json!({
            "dxCall": p.key.call, "dxGrid": p.grid, "mode": slice.mode,
            "txFrequencyHz": slice.dial_hz + u64::from(hz),
            "reportSent": p.sent, "reportReceived": p.received,
            "timeOn": time_on.format(&Rfc3339)?,
            "timeOff": (slot + slice.period()).format(&Rfc3339)?,
            "operatorCall": self.my_call, "myCall": self.my_call, "myGrid": self.my_grid
        }))?;
        log.validate()?;
        self.history.worked.insert(p.key.clone());
        self.history
            .entities
            .extend(self.countries.lookup(&p.key.call).and_then(|e| e.dxcc_code));
        self.history.squares.insert(p.grid.clone());
        self.stats.qsos += 1;
        self.partner = None;
        self.proposal = None;
        Ok(Some(log))
    }
}
