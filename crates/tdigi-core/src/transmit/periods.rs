//! UTC period selection for FT8/FT4 and summaries of the displayed decodes.
use super::{Parity, StandardMessage, text};
use crate::{decoder::Mode, settings::TransmitParity};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use time::OffsetDateTime;

impl Parity {
    pub fn observed(mode: Mode, utc: OffsetDateTime) -> Option<Self> {
        if mode.period_nanos() == 0 {
            return None;
        }
        let index = utc.unix_timestamp_nanos().div_euclid(mode.period_nanos());
        Some(if index.rem_euclid(2) == 0 {
            Self::Even
        } else {
            Self::Odd
        })
    }

    pub fn opposite(self) -> Self {
        match self {
            Self::Even => Self::Odd,
            Self::Odd => Self::Even,
        }
    }
}

/// One live capture on one dial and mode. Decoder workers may finish out of order.
#[derive(Default)]
pub struct TxPeriods {
    latest: HashMap<String, (OffsetDateTime, Parity)>,
    even: usize,
    odd: usize,
}

impl TxPeriods {
    pub fn observe(&mut self, mode: Mode, utc: OffsetDateTime, sender: Option<&str>) {
        let Some(period) = Parity::observed(mode, utc) else {
            return;
        };
        match period {
            Parity::Even => self.even += 1,
            Parity::Odd => self.odd += 1,
        }
        if let Some(sender) = sender {
            let last = self
                .latest
                .entry(sender.to_ascii_uppercase())
                .or_insert((utc, period));
            if utc > last.0 {
                *last = (utc, period);
            }
        }
    }

    pub fn select(
        &self,
        message: &StandardMessage,
        cq: Option<Parity>,
        tie: TransmitParity,
    ) -> Result<Parity, &'static str> {
        let recipient = message.as_str().split_once(' ').unwrap().0;
        if recipient == "CQ" {
            return Ok(cq.unwrap_or(match self.even.cmp(&self.odd) {
                std::cmp::Ordering::Less => Parity::Even,
                std::cmp::Ordering::Greater => Parity::Odd,
                std::cmp::Ordering::Equal => match tie {
                    TransmitParity::Even => Parity::Even,
                    TransmitParity::Odd => Parity::Odd,
                },
            }));
        }
        if cq.is_some() {
            return Err(text::CQ_ONLY);
        }
        self.latest
            .get(recipient)
            .map(|(_, p)| p.opposite())
            .ok_or(text::NO_OBSERVATION)
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Sample {
    pub period: Parity,
    pub prefix: Option<String>,
    pub distance_km: Option<u32>,
    pub approximate: bool,
}

#[derive(Default, Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Summary {
    pub count: usize,
    pub new_dxcc: Option<usize>,
    pub rare: Option<usize>,
    pub median_km: Option<f64>,
    pub approximate: bool,
}

#[derive(Default, Serialize, Debug)]
pub struct Breakdown {
    pub even: Summary,
    pub odd: Summary,
}

// CTY primary prefixes for the February 2026 CQ-PA top ten (source in SETTINGS.md).
const RARE: [&str; 10] = [
    "3Y/P", "BS7", "BV9P", "CE0X", "FT/G", "FT/X", "KH3", "KH7K", "P5", "YV0",
];

/// New entities count once across the pane. Rare entities count once per period.
pub fn summarize(samples: impl IntoIterator<Item = Sample>) -> Breakdown {
    let mut seen = HashSet::new();
    let mut rare = [HashSet::new(), HashSet::new()];
    let mut result = Breakdown::default();
    let mut even = Vec::new();
    let mut odd = Vec::new();
    for sample in samples {
        let (stats, distances) = match sample.period {
            Parity::Even => (&mut result.even, &mut even),
            Parity::Odd => (&mut result.odd, &mut odd),
        };
        stats.count += 1;
        if let Some(prefix) = sample.prefix.filter(|p| !p.is_empty()) {
            let prefix = prefix.to_ascii_uppercase();
            let entities = &mut rare[usize::from(sample.period == Parity::Odd)];
            if RARE.contains(&prefix.as_str()) {
                entities.insert(prefix.clone());
            }
            stats.rare = Some(entities.len());
            *stats.new_dxcc.get_or_insert(0) += usize::from(seen.insert(prefix));
        }
        if let Some(km) = sample.distance_km {
            stats.approximate |= sample.approximate;
            distances.push(km);
        }
    }
    for (stats, mut distances) in [(&mut result.even, even), (&mut result.odd, odd)] {
        if !distances.is_empty() {
            distances.sort_unstable();
            let n = distances.len();
            stats.median_km =
                Some((f64::from(distances[(n - 1) / 2]) + f64::from(distances[n / 2])) / 2.0);
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transmit::schedule_slot;
    use std::time::Instant;
    use time::macros::datetime;

    #[test]
    fn js8_uses_the_decode_speed_and_streaming_modes_have_no_slot() {
        let start = datetime!(2027-01-01 00:00 UTC);
        for (mode, seconds) in [
            (Mode::Js8, 15),
            (Mode::Js8Fast, 10),
            (Mode::Js8Turbo, 6),
            (Mode::Js8Slow, 30),
        ] {
            let next = start + time::Duration::seconds(seconds);
            assert_eq!(
                Parity::observed(mode, next - time::Duration::NANOSECOND),
                Some(Parity::Even)
            );
            assert_eq!(Parity::observed(mode, next), Some(Parity::Odd));
            assert_eq!(
                Parity::observed(mode, next + time::Duration::seconds(seconds)),
                Some(Parity::Even)
            );
        }
        assert_eq!(Parity::observed(Mode::Cw, start), None);
    }

    #[test]
    fn directed_calls_follow_the_newest_sender_through_midnight() {
        let start = datetime!(2026-12-31 23:59:30 UTC);
        for (mode, ms) in [(Mode::Ft8, 15_000), (Mode::Ft4, 7_500)] {
            let step = time::Duration::milliseconds(ms);
            let mut heard = TxPeriods::default();
            for (incoming, outgoing, offset) in [
                ("CQ K1ABC FN42", "K1ABC K0EDL OJ11", 0),
                ("K0EDL K1ABC -09", "K1ABC K0EDL R-10", 1),
            ] {
                let utc = start + step * offset;
                let parsed = crate::reporter::parse_message(incoming).unwrap();
                heard.observe(mode, utc, Some(&parsed.sender));
                heard.observe(mode, utc - step, Some("K1ABC"));
                heard.observe(mode, utc + step, Some("W9XYZ"));
                let msg = StandardMessage::parse(outgoing).unwrap();
                let parity = heard.select(&msg, None, TransmitParity::Even).unwrap();
                let clock = Instant::now();
                let now = utc + time::Duration::seconds(1);
                let slot = schedule_slot(mode, parity, now, clock).unwrap();
                assert_eq!(slot.slot_utc, utc + step);
                assert_eq!(
                    slot.audio_start - clock,
                    std::time::Duration::from_millis(ms as u64 - 500)
                );
                assert_eq!(
                    heard.select(&msg, Some(Parity::Even), TransmitParity::Even),
                    Err(text::CQ_ONLY)
                );
            }
            let msg = StandardMessage::parse("W1XYZ K0EDL -09").unwrap();
            assert_eq!(
                heard.select(&msg, None, TransmitParity::Odd),
                Err(text::NO_OBSERVATION)
            );
        }
    }

    #[test]
    fn cq_can_override_the_quieter_period() {
        let start = datetime!(2027-01-01 00:00 UTC);
        for (mode, ms) in [(Mode::Ft8, 15_000), (Mode::Ft4, 7_500)] {
            let mut heard = TxPeriods::default();
            heard.observe(mode, start, Some("K1ABC"));
            let msg = StandardMessage::parse("CQ DX K0EDL OJ11").unwrap();
            for (choice, delay) in [(None, ms), (Some(Parity::Even), 0), (Some(Parity::Odd), ms)] {
                let parity = heard.select(&msg, choice, TransmitParity::Even).unwrap();
                let slot = schedule_slot(mode, parity, start, Instant::now()).unwrap();
                assert_eq!(slot.slot_utc, start + time::Duration::milliseconds(delay));
            }
        }
    }

    #[test]
    fn counts_prefix_once_and_uses_only_known_distances() {
        use Parity::*;
        let rows = [
            (Even, Some("JA"), Some(900)),
            (Odd, Some("JA"), Some(500)),
            (Even, None, None),
            (Even, Some("VK"), Some(101)),
        ];
        let stats = summarize(rows.map(|(period, prefix, distance_km)| Sample {
            period,
            prefix: prefix.map(String::from),
            distance_km,
            approximate: distance_km == Some(101),
        }));
        assert_eq!(stats.even.count, 3);
        assert_eq!(stats.even.new_dxcc, Some(2));
        assert_eq!(stats.odd.new_dxcc, Some(0));
        assert_eq!(stats.even.median_km, Some(500.5));
        assert!(stats.even.approximate);
        assert_eq!(stats.odd.median_km, Some(500.0));
        assert_eq!(stats.odd.rare, Some(0));
        let unknown = summarize([Sample {
            period: Odd,
            prefix: None,
            distance_km: None,
            approximate: false,
        }]);
        assert_eq!(unknown.odd.new_dxcc, None);
        assert_eq!(unknown.odd.rare, None);
        assert_eq!(unknown.odd.median_km, None);
    }
}
