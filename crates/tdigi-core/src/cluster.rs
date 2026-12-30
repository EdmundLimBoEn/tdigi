//! Read-only DX cluster feed shared by the desktop and CLI.
mod connection;
use crate::{
    adif,
    awards::{AwardIndex, AwardStatus},
    dxcc::CountryFile,
    reporter::normalize_grid,
};
pub use connection::{Event, Login};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;

pub const SARTS: &str = "dxc.sarts.dcs1.biz:7300";

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct ClusterSettings {
    #[serde(deserialize_with = "crate::settings::strict_bool")]
    pub enabled: bool,
    pub custom: Option<String>,
    #[serde(deserialize_with = "crate::settings::strict_bool")]
    pub backfill: bool,
}

impl ClusterSettings {
    pub fn login(&self, call: &str) -> crate::Result<Login> {
        Login::new(self.custom.as_deref().unwrap_or(SARTS), call, self.backfill)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Spot {
    pub spotter: String,
    pub frequency_hz: u64,
    pub call: String,
    pub comment: String,
    pub utc: String,
    pub locator: Option<String>,
    pub mode: Option<&'static str>,
    pub band: Option<&'static str>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Message {
    Spot(Spot),
    Propagation {
        service: String,
        station: String,
        report: String,
    },
}

fn station(token: &str) -> Option<String> {
    let token = token.trim_end_matches(':');
    ((3..=32).contains(&token.len())
        && token.bytes().any(|b| b.is_ascii_digit())
        && token.bytes().any(|b| b.is_ascii_alphabetic())
        && token
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"/-#".contains(&b)))
    .then(|| token.to_ascii_uppercase())
}

fn mode(comment: &str) -> Option<&'static str> {
    comment
        .split(|c: char| !c.is_ascii_alphanumeric())
        .find_map(|word| match word.to_ascii_uppercase().as_str() {
            "USB" | "LSB" => Some("SSB"),
            "JS8CALL" => Some("JS8"),
            _ => [
                "FT8", "FT4", "CW", "SSB", "RTTY", "FM", "AM", "PSK31", "JS8", "OLIVIA", "MSK144",
                "JT65", "FT2",
            ]
            .into_iter()
            .find(|m| word.eq_ignore_ascii_case(m)),
        })
}

fn frequency(khz: &str) -> Option<u64> {
    let (whole, fraction) = khz.split_once('.').unwrap_or((khz, ""));
    if whole.is_empty()
        || fraction.len() > 3
        || !whole
            .bytes()
            .chain(fraction.bytes())
            .all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let hz = whole
        .parse::<u64>()
        .ok()?
        .checked_mul(1000)?
        .checked_add(format!("{fraction:0<3}").parse().ok()?)?;
    (1..=1_000_000_000_000).contains(&hz).then_some(hz)
}

fn time(token: &str) -> Option<String> {
    let digits = token.strip_suffix(['Z', 'z'])?;
    (digits.len() == 4
        && digits.bytes().all(|b| b.is_ascii_digit())
        && &digits[..2] < "24"
        && &digits[2..] < "60")
        .then(|| format!("{}:{}Z", &digits[..2], &digits[2..]))
}

pub fn parse(line: &str) -> Option<Message> {
    let line = line.trim_matches(|c: char| c.is_control() || c.is_whitespace());
    let mut words = line.split_ascii_whitespace();
    let first = words.next()?;
    let (spotter, freq, call, comment, utc, locator) = if first.as_bytes()[0].is_ascii_digit() {
        // DXSpider sh/dx uses frequency first and encloses the spotter in <>.
        let call = station(words.next()?)?;
        let date = words.next()?;
        if !date.contains('-') {
            return None;
        }
        let utc = time(words.next()?)?;
        let spotter = station(words.next_back()?.strip_prefix('<')?.strip_suffix('>')?)?;
        (spotter, first, call, words.collect::<Vec<_>>(), utc, None)
    } else {
        if !words.next()?.eq_ignore_ascii_case("de") {
            return None;
        }
        if first.eq_ignore_ascii_case("WWV") || first.eq_ignore_ascii_case("WCY") {
            let station = station(words.next()?)?;
            let report = words.collect::<Vec<_>>().join(" ");
            return (!report.is_empty()).then(|| Message::Propagation {
                service: first.to_ascii_uppercase(),
                station,
                report,
            });
        }
        if !first.eq_ignore_ascii_case("DX") {
            return None;
        }
        let token = words.next()?;
        let (spotter, rest) = token.split_once(':').unwrap_or((token, ""));
        let mut freq = if rest.is_empty() { words.next()? } else { rest };
        if freq == ":" {
            freq = words.next()?;
        }
        let call = station(words.next()?)?;
        let last = words.next_back()?;
        let locator = normalize_grid(last);
        let utc = time(if locator.is_some() {
            words.next_back()?
        } else {
            last
        })?;
        (
            station(spotter)?,
            freq,
            call,
            words.collect::<Vec<_>>(),
            utc,
            locator,
        )
    };
    let frequency_hz = frequency(freq)?;
    let comment = comment.join(" ");
    Some(Message::Spot(Spot {
        spotter,
        frequency_hz,
        call,
        mode: mode(&comment),
        comment,
        utc,
        locator,
        band: adif::band_from_hz(frequency_hz),
    }))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Credit {
    Needed,
    NewBand,
    NewMode,
    Worked,
    Unknown,
}

#[derive(Serialize)]
pub struct Report<'a> {
    #[serde(flatten)]
    pub spot: &'a Spot,
    pub frequency_khz: f64,
    pub entity: Option<String>,
    pub distance_km: Option<u32>,
    pub bearing_deg: Option<u16>,
    pub dxcc: Option<u16>,
    pub awards: Option<AwardStatus>,
    pub credit: Credit,
    pub needed: bool,
}

impl Spot {
    pub fn report(
        &self,
        countries: &CountryFile,
        index: Option<&AwardIndex>,
        own_grid: &str,
    ) -> Report<'_> {
        let entity = countries.lookup(&self.call);
        let dxcc = entity
            .as_ref()
            .and_then(|e| e.dxcc_code)
            .filter(|&code| code != 0);
        let awards = dxcc.zip(index).map(|(code, index)| {
            index.status(
                code,
                self.band.unwrap_or_default(),
                self.mode.unwrap_or_default(),
            )
        });
        let credit = match awards {
            None => Credit::Unknown,
            Some(s) if !s.entity_worked => Credit::Needed,
            Some(s) if self.band.is_some() && !s.band_worked => Credit::NewBand,
            Some(s) if self.mode.is_some() && !s.mode_worked => Credit::NewMode,
            Some(_) => Credit::Worked,
        };
        // The trailing locator can be the spotter's. Use the DX entity centre.
        let dx = entity.map(|e| crate::dx_info::for_entity(e, &self.call, None, own_grid));
        Report {
            spot: self,
            frequency_khz: self.frequency_hz as f64 / 1000.,
            distance_km: dx.as_ref().and_then(|info| info.distance_km),
            bearing_deg: dx.as_ref().and_then(|info| info.bearing_deg),
            entity: dx.map(|info| info.entity),
            dxcc,
            awards,
            credit,
            needed: !matches!(credit, Credit::Worked | Credit::Unknown),
        }
    }
}

#[derive(Default)]
pub struct Recent(VecDeque<Spot>);

impl Recent {
    pub fn push(&mut self, spot: Spot) {
        if self.0.len() == 300 {
            self.0.pop_back();
        }
        self.0.push_front(spot);
    }
    pub fn iter(&self) -> impl Iterator<Item = &Spot> {
        self.0.iter()
    }
}

#[cfg(test)]
mod tests;
