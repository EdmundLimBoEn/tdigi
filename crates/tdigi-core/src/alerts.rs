use serde::{Deserialize, Serialize};
use std::{collections::HashMap, time::Duration};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AlertSettings {
    pub dedupe_seconds: u32,
    pub rules: Vec<AlertRule>,
}

impl Default for AlertSettings {
    fn default() -> Self {
        Self {
            dedupe_seconds: 300,
            rules: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AlertRule {
    pub enabled: bool,
    pub notification: bool,
    pub sound: bool,
    pub condition: Condition,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum Condition {
    Mode(String),
    Callsign(String),
    Entity(u16),
    Grid(String),
    NewDxcc,
    NewBandEntity,
    NewModeEntity,
    Band(String),
    Channel(String),
    Radio(String),
}

impl AlertSettings {
    pub fn validate(&self) -> crate::Result<()> {
        if self.dedupe_seconds > 86_400 || self.rules.len() > 128 {
            return Err("pending:alerts.invalid_settings".into());
        }
        for rule in &self.rules {
            let valid_text = |s: &str| {
                !s.is_empty()
                    && s.len() <= 64
                    && s.bytes()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b'/'))
            };
            let valid = match &rule.condition {
                Condition::Callsign(pattern) => valid_pattern(pattern),
                Condition::Grid(prefix) => {
                    !prefix.is_empty()
                        && prefix.len() <= 6
                        && prefix.is_ascii()
                        && prefix.bytes().all(|c| c.is_ascii_alphanumeric())
                }
                Condition::Mode(value) | Condition::Channel(value) | Condition::Radio(value) => {
                    valid_text(value)
                }
                Condition::Entity(code) => *code != 0,
                Condition::Band(band) => BANDS
                    .iter()
                    .any(|(name, _, _)| name.eq_ignore_ascii_case(band)),
                Condition::NewDxcc | Condition::NewBandEntity | Condition::NewModeEntity => true,
            };
            if !valid {
                return Err("pending:alerts.invalid_rule".into());
            }
        }
        Ok(())
    }
}

fn valid_pattern(pattern: &str) -> bool {
    !pattern.is_empty()
        && pattern.len() <= 64
        && pattern
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'/' | b'*' | b'?'))
}

/// Matches a whole callsign, with `*` for zero or more and `?` for one ASCII character.
pub fn wildcard_matches(pattern: &str, call: &str) -> bool {
    if !valid_pattern(pattern) || !call.is_ascii() || call.len() > 64 {
        return false;
    }
    let p = pattern.as_bytes();
    let s = call.as_bytes();
    let (mut i, mut j, mut star, mut retry) = (0, 0, None, 0);
    while j < s.len() {
        if i < p.len() && (p[i] == b'?' || p[i].eq_ignore_ascii_case(&s[j])) {
            i += 1;
            j += 1;
        } else if i < p.len() && p[i] == b'*' {
            star = Some(i);
            i += 1;
            retry = j;
        } else if let Some(position) = star {
            retry += 1;
            j = retry;
            i = position + 1;
        } else {
            return false;
        }
    }
    while i < p.len() && p[i] == b'*' {
        i += 1;
    }
    i == p.len()
}

#[derive(Clone, Copy, Debug, Default)]
pub struct EntityStatus {
    pub code: Option<u16>,
    pub new_dxcc: bool,
    pub new_band_entity: bool,
    pub new_mode_entity: bool,
}

pub trait EntityLookup {
    fn status(&self, call: &str, band: Option<&str>, mode: &str) -> EntityStatus;
}

pub struct AwardLookup<'a> {
    pub countries: &'a crate::dxcc::CountryFile,
    pub awards: Option<&'a crate::awards::AwardIndex>,
}

fn mode_identity(mode: &str) -> String {
    let mode = mode.to_ascii_uppercase();
    if mode == "JS8CALL" {
        "JS8".into()
    } else {
        mode
    }
}

impl EntityLookup for AwardLookup<'_> {
    fn status(&self, call: &str, band: Option<&str>, mode: &str) -> EntityStatus {
        let Some(code) = self
            .countries
            .lookup(call)
            .and_then(|entity| entity.dxcc_code)
        else {
            return EntityStatus::default();
        };
        let Some(awards) = self.awards else {
            return EntityStatus {
                code: Some(code),
                ..EntityStatus::default()
            };
        };
        let status = awards.status(code, band.unwrap_or_default(), &mode_identity(mode));
        EntityStatus {
            code: Some(code),
            new_dxcc: !status.entity_worked,
            new_band_entity: band.is_some() && !status.band_worked,
            new_mode_entity: !status.mode_worked,
        }
    }
}

pub struct Decode<'a> {
    pub call: &'a str,
    pub mode: &'a str,
    pub grid: Option<&'a str>,
    pub band: Option<&'a str>,
    pub channel: Option<&'a str>,
    pub radio: Option<&'a str>,
}

// ADIF 3.1.5 band enumeration; these ranges identify bands, not operating privileges.
const BANDS: &[(&str, i64, i64)] = &[
    ("2190m", 135_700, 137_800),
    ("630m", 472_000, 479_000),
    ("560m", 501_000, 504_000),
    ("160m", 1_800_000, 2_000_000),
    ("80m", 3_500_000, 4_000_000),
    ("60m", 5_060_000, 5_450_000),
    ("40m", 7_000_000, 7_300_000),
    ("30m", 10_100_000, 10_150_000),
    ("20m", 14_000_000, 14_350_000),
    ("17m", 18_068_000, 18_168_000),
    ("15m", 21_000_000, 21_450_000),
    ("12m", 24_890_000, 24_990_000),
    ("10m", 28_000_000, 29_700_000),
    ("8m", 40_000_000, 45_000_000),
    ("6m", 50_000_000, 54_000_000),
    ("5m", 54_000_001, 69_900_000),
    ("4m", 70_000_000, 71_000_000),
    ("2m", 144_000_000, 148_000_000),
    ("1.25m", 222_000_000, 225_000_000),
    ("70cm", 420_000_000, 450_000_000),
    ("33cm", 902_000_000, 928_000_000),
    ("23cm", 1_240_000_000, 1_300_000_000),
    ("13cm", 2_300_000_000, 2_450_000_000),
    ("9cm", 3_300_000_000, 3_500_000_000),
    ("6cm", 5_650_000_000, 5_925_000_000),
    ("3cm", 10_000_000_000, 10_500_000_000),
    ("1.25cm", 24_000_000_000, 24_250_000_000),
    ("6mm", 47_000_000_000, 47_200_000_000),
    ("4mm", 75_500_000_000, 81_000_000_000),
    ("2.5mm", 119_980_000_000, 123_000_000_000),
    ("2mm", 134_000_000_000, 149_000_000_000),
    ("1mm", 241_000_000_000, 250_000_000_000),
    ("submm", 300_000_000_000, 7_500_000_000_000),
];

/// Resolve the ADIF band from the received signal frequency, not the active VFO.
pub fn decode_band(dial_hz: i64, audio_hz: i64) -> Option<&'static str> {
    let hz = dial_hz.checked_add(audio_hz)?;
    BANDS
        .iter()
        .find_map(|&(band, low, high)| (low..=high).contains(&hz).then_some(band))
}

#[derive(Debug, PartialEq, Eq)]
pub struct Alert {
    pub rule_indices: Vec<usize>,
    pub notification: bool,
    pub sound: bool,
}

#[derive(Default)]
pub struct AlertEngine {
    recent: HashMap<(String, Option<String>, String), Duration>,
}

impl AlertEngine {
    pub fn evaluate(
        &mut self,
        settings: &AlertSettings,
        decode: &Decode<'_>,
        lookup: &impl EntityLookup,
        now: Duration,
    ) -> Option<Alert> {
        if !crate::reporter::valid_call(decode.call) {
            return None;
        }
        let status = if settings.rules.iter().any(|rule| {
            rule.enabled
                && matches!(
                    rule.condition,
                    Condition::Entity(_)
                        | Condition::NewDxcc
                        | Condition::NewBandEntity
                        | Condition::NewModeEntity
                )
        }) {
            lookup.status(decode.call, decode.band, decode.mode)
        } else {
            EntityStatus::default()
        };
        let mut alert = Alert {
            rule_indices: Vec::new(),
            notification: false,
            sound: false,
        };
        for (index, rule) in settings
            .rules
            .iter()
            .enumerate()
            .filter(|(_, rule)| rule.enabled)
        {
            let matches = match &rule.condition {
                Condition::Mode(mode) => mode_identity(mode) == mode_identity(decode.mode),
                Condition::Callsign(pattern) => wildcard_matches(pattern, decode.call),
                Condition::Entity(code) => status.code == Some(*code),
                Condition::Grid(prefix) => decode.grid.is_some_and(|grid| {
                    grid.to_ascii_uppercase()
                        .starts_with(&prefix.to_ascii_uppercase())
                }),
                Condition::NewDxcc => status.code.is_some() && status.new_dxcc,
                Condition::NewBandEntity => {
                    status.code.is_some() && decode.band.is_some() && status.new_band_entity
                }
                Condition::NewModeEntity => status.code.is_some() && status.new_mode_entity,
                Condition::Band(band) => decode
                    .band
                    .is_some_and(|value| value.eq_ignore_ascii_case(band)),
                Condition::Channel(channel) => decode
                    .channel
                    .is_some_and(|value| value.eq_ignore_ascii_case(channel)),
                Condition::Radio(radio) => decode
                    .radio
                    .is_some_and(|value| value.eq_ignore_ascii_case(radio)),
            };
            if matches {
                alert.rule_indices.push(index);
                alert.notification |= rule.notification;
                alert.sound |= rule.sound;
            }
        }
        if alert.rule_indices.is_empty() {
            return None;
        }
        let window = Duration::from_secs(u64::from(settings.dedupe_seconds));
        self.recent
            .retain(|_, last| now.checked_sub(*last).is_some_and(|age| age < window));
        let key = (
            decode.call.to_ascii_uppercase(),
            decode.band.map(str::to_ascii_uppercase),
            mode_identity(decode.mode),
        );
        if self.recent.contains_key(&key) {
            return None;
        }
        if self.recent.len() >= 8192
            && let Some(oldest) = self
                .recent
                .iter()
                .min_by_key(|(_, time)| *time)
                .map(|(key, _)| key.clone())
        {
            self.recent.remove(&oldest);
        }
        self.recent.insert(key, now);
        Some(alert)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Countries;
    impl EntityLookup for Countries {
        fn status(&self, call: &str, band: Option<&str>, mode: &str) -> EntityStatus {
            match call.to_ascii_uppercase().as_str() {
                "W1AW" => EntityStatus {
                    code: Some(291),
                    new_dxcc: false,
                    new_band_entity: band == Some("40m"),
                    new_mode_entity: mode.eq_ignore_ascii_case("FT4"),
                },
                "JA1ABC" => EntityStatus {
                    code: Some(339),
                    new_dxcc: true,
                    new_band_entity: true,
                    new_mode_entity: true,
                },
                _ => EntityStatus::default(),
            }
        }
    }

    fn rule(condition: Condition) -> AlertRule {
        AlertRule {
            enabled: true,
            notification: true,
            sound: false,
            condition,
        }
    }

    fn decode<'a>(call: &'a str, mode: &'a str, band: Option<&'a str>) -> Decode<'a> {
        Decode {
            call,
            mode,
            band,
            grid: Some("FN31aa"),
            channel: Some("slice-a"),
            radio: Some("radio-1"),
        }
    }

    #[test]
    fn rules_match_decoded_fields_and_unknowns() {
        let cases = [
            (Condition::Mode("ft4".into()), true),
            (Condition::Mode("JS8".into()), false),
            (Condition::Callsign("w?aw".into()), true),
            (Condition::Callsign("JA*".into()), false),
            (Condition::Entity(291), true),
            (Condition::Entity(339), false),
            (Condition::Grid("fn31".into()), true),
            (Condition::Grid("FN32".into()), false),
            (Condition::NewDxcc, false),
            (Condition::NewBandEntity, true),
            (Condition::NewModeEntity, true),
            (Condition::Band("40M".into()), true),
            (Condition::Band("20m".into()), false),
            (Condition::Channel("SLICE-A".into()), true),
            (Condition::Radio("RADIO-1".into()), true),
        ];
        for (condition, expected) in cases {
            let settings = AlertSettings {
                rules: vec![rule(condition.clone())],
                ..Default::default()
            };
            let got = AlertEngine::default()
                .evaluate(
                    &settings,
                    &decode("W1AW", "FT4", Some("40m")),
                    &Countries,
                    Duration::ZERO,
                )
                .is_some();
            assert_eq!(got, expected, "{condition:?}");
        }
        let settings = AlertSettings {
            rules: vec![rule(Condition::NewBandEntity)],
            ..Default::default()
        };
        assert!(
            AlertEngine::default()
                .evaluate(
                    &settings,
                    &decode("JA1ABC", "FT4", None),
                    &Countries,
                    Duration::ZERO
                )
                .is_none()
        );
        assert!(
            AlertEngine::default()
                .evaluate(
                    &settings,
                    &decode("K1XYZ", "FT4", Some("20m")),
                    &Countries,
                    Duration::ZERO
                )
                .is_none()
        );
    }

    #[test]
    fn novelty_uses_worked_awards_for_the_decodes_band_and_mode() {
        use crate::awards::{AwardStore, Qso};
        let countries = crate::dxcc::CountryFile::bundled();
        let mut awards = AwardStore::default();
        awards
            .merge([Qso {
                call: "W1AW".into(),
                date: "20261209".into(),
                time: "1200".into(),
                band: "20M".into(),
                mode: "FT8".into(),
                dxcc: Some(291),
                confirmed: false,
                state: None,
                cq_zone: None,
                grid: None,
            }])
            .unwrap();
        let index = awards.index();
        let lookup = AwardLookup {
            countries: &countries,
            awards: Some(&index),
        };
        let settings = AlertSettings {
            rules: vec![
                rule(Condition::NewDxcc),
                rule(Condition::NewBandEntity),
                rule(Condition::NewModeEntity),
            ],
            ..Default::default()
        };
        let cases = [
            ("W1AW", "FT8", Some("20m"), vec![]),
            ("W1AW", "FT8", Some("40m"), vec![1]),
            ("W1AW", "FT4", Some("20m"), vec![2]),
            ("W1AW", "FT4", Some("40m"), vec![1, 2]),
            ("JA1ABC", "FT4", Some("20m"), vec![0, 1, 2]),
            ("W1AW", "FT8", None, vec![]),
        ];
        for (call, mode, band, expected) in cases {
            let got = AlertEngine::default()
                .evaluate(
                    &settings,
                    &decode(call, mode, band),
                    &lookup,
                    Duration::ZERO,
                )
                .map(|alert| alert.rule_indices)
                .unwrap_or_default();
            assert_eq!(got, expected, "{call} {mode} {band:?}");
        }
        let unavailable = AwardLookup {
            countries: &countries,
            awards: None,
        };
        assert!(
            AlertEngine::default()
                .evaluate(
                    &settings,
                    &decode("JA1ABC", "FT4", Some("20m")),
                    &unavailable,
                    Duration::ZERO
                )
                .is_none()
        );
    }

    #[test]
    fn band_comes_from_each_received_signal_frequency() {
        for (dial, audio, expected) in [
            (14_074_000, 1_200, Some("20m")),
            (7_047_500, 1_200, Some("40m")),
            (3_950_000, 1_000, Some("80m")),
            (50_313_000, 1_000, Some("6m")),
            (432_100_000, 1_000, Some("70cm")),
            (222_000_000, 1_000, Some("1.25m")),
            (14_349_900, 1_000, None),
            (i64::MAX, 1, None),
        ] {
            assert_eq!(decode_band(dial, audio), expected);
        }
    }

    #[test]
    fn stream_only_emits_matching_nonduplicate_stations() {
        let mut sound = rule(Condition::NewDxcc);
        sound.notification = false;
        sound.sound = true;
        let settings = AlertSettings {
            dedupe_seconds: 60,
            rules: vec![rule(Condition::Mode("FT4".into())), sound],
        };
        let stream = [
            (0, "W1AW", "FT8", "20m"),
            (1, "W1AW", "FT4", "20m"),
            (2, "w1aw", "ft4", "20m"),
            (3, "JA1ABC", "FT4", "20m"),
            (4, "W1AW", "FT4", "40m"),
            (61, "W1AW", "FT4", "20m"),
        ];
        let mut engine = AlertEngine::default();
        let emitted: Vec<_> = stream
            .into_iter()
            .filter_map(|(at, call, mode, band)| {
                engine
                    .evaluate(
                        &settings,
                        &decode(call, mode, Some(band)),
                        &Countries,
                        Duration::from_secs(at),
                    )
                    .map(|alert| (at, alert.rule_indices, alert.notification, alert.sound))
            })
            .collect();
        assert_eq!(
            emitted,
            vec![
                (1, vec![0], true, false),
                (3, vec![0, 1], true, true),
                (4, vec![0], true, false),
                (61, vec![0], true, false)
            ]
        );
        let settings = AlertSettings {
            rules: vec![rule(Condition::Mode("JS8".into()))],
            ..Default::default()
        };
        let mut engine = AlertEngine::default();
        assert!(
            engine
                .evaluate(
                    &settings,
                    &decode("W1AW", "JS8Call", Some("20m")),
                    &Countries,
                    Duration::ZERO
                )
                .is_some()
        );
        assert!(
            engine
                .evaluate(
                    &settings,
                    &decode("W1AW", "JS8", Some("20m")),
                    &Countries,
                    Duration::from_secs(1)
                )
                .is_none()
        );
    }

    #[test]
    fn wildcard_examples_and_adversarial_oracle() {
        for (pattern, call, expected) in [
            ("*", "W1AW", true),
            ("W?AW", "w1aw", true),
            ("W*AW", "WAW", true),
            ("W*AW", "W1ABC", false),
            ("EA8/*", "EA8/W1AW", true),
            ("W1AW", "W1AW/P", false),
            ("[W]*", "W1AW", false),
            ("?", "", false),
            ("*", "é", false),
        ] {
            assert_eq!(
                wildcard_matches(pattern, call),
                expected,
                "{pattern} {call}"
            );
        }
        fn oracle(pattern: &[u8], call: &[u8]) -> bool {
            let mut table = vec![vec![false; call.len() + 1]; pattern.len() + 1];
            table[0][0] = true;
            for i in 1..=pattern.len() {
                for j in 0..=call.len() {
                    table[i][j] = if pattern[i - 1] == b'*' {
                        table[i - 1][j] || (j > 0 && table[i][j - 1])
                    } else {
                        j > 0
                            && (pattern[i - 1] == b'?' || pattern[i - 1] == call[j - 1])
                            && table[i - 1][j - 1]
                    };
                }
            }
            table[pattern.len()][call.len()]
        }
        let mut seed = 0x1234_5678u32;
        for _ in 0..20_000 {
            let mut next = || {
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                seed
            };
            let pattern: String = (0..(next() % 16 + 1))
                .map(|_| b"AB12/*?"[(next() % 7) as usize] as char)
                .collect();
            let call: String = (0..(next() % 16))
                .map(|_| b"AB12/"[(next() % 5) as usize] as char)
                .collect();
            assert_eq!(
                wildcard_matches(&pattern, &call),
                oracle(pattern.as_bytes(), call.as_bytes()),
                "{pattern} {call}"
            );
        }
    }

    #[test]
    fn old_profiles_default_to_no_rules_and_roundtrip() {
        let old = crate::settings::Settings::parse("version: 1\nswl: true\n").unwrap();
        assert_eq!(old.alerts, AlertSettings::default());
        let mut settings = old;
        settings
            .alerts
            .rules
            .push(rule(Condition::Callsign("EA8/*".into())));
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.yaml");
        let mut file = crate::settings::SettingsFile::load(&path).unwrap();
        file.save(settings.clone()).unwrap();
        assert_eq!(
            crate::settings::SettingsFile::load(&path)
                .unwrap()
                .settings
                .alerts,
            settings.alerts
        );
        settings.alerts.rules[0].condition = Condition::Callsign("[invalid]".into());
        assert!(file.save(settings).is_err());
        assert_eq!(
            crate::settings::SettingsFile::load(&path)
                .unwrap()
                .settings
                .alerts
                .rules[0]
                .condition,
            Condition::Callsign("EA8/*".into())
        );
    }
}
