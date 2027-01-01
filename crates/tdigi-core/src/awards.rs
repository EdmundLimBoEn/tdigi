//! Award status from the operator's own QSOs.
//!
//! Merge contacts using [`AwardStore::merge`], then save the store. Callers may
//! query [`AwardStore::status`] with an ADIF DXCC code and the individual
//! decode's band and mode. A confirmed duplicate upgrades an unconfirmed QSO
//! only when their known locations agree.

use serde::{Deserialize, Serialize, de};
use std::{
    collections::{HashMap, HashSet},
    fs,
    io::Write,
    path::Path,
};

/// A duplicate within one source gives conflicting location details.
#[derive(Debug)]
pub struct LocationConflict(&'static str);

impl std::fmt::Display for LocationConflict {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}

impl std::error::Error for LocationConflict {}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Qso {
    pub call: String,
    pub date: String,
    pub time: String,
    pub band: String,
    pub mode: String,
    /// ADIF defines 0 as known to be outside any entity. None means unknown.
    pub dxcc: Option<u16>,
    pub confirmed: bool,
    #[serde(default)]
    pub state: Option<String>,
    #[serde(default)]
    pub cq_zone: Option<u8>,
    #[serde(default)]
    pub grid: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AwardStatus {
    pub entity_worked: bool,
    pub entity_confirmed: bool,
    pub band_worked: bool,
    pub band_confirmed: bool,
    pub mode_worked: bool,
    pub mode_confirmed: bool,
    pub band_mode_worked: bool,
    pub band_mode_confirmed: bool,
}

fn deserialize_sources<'de, D: de::Deserializer<'de>>(
    deserializer: D,
) -> Result<HashMap<String, Vec<Qso>>, D::Error> {
    use std::collections::hash_map::Entry;

    struct Sources;
    impl<'de> de::Visitor<'de> for Sources {
        type Value = HashMap<String, Vec<Qso>>;

        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("a map of contacts with unique source names")
        }

        fn visit_map<M: de::MapAccess<'de>>(self, mut map: M) -> Result<Self::Value, M::Error> {
            let mut sources = HashMap::new();
            while let Some(name) = map.next_key::<String>()? {
                let Entry::Vacant(slot) = sources.entry(name) else {
                    return Err(de::Error::custom("duplicate award source"));
                };
                slot.insert(map.next_value()?);
            }
            Ok(sources)
        }
    }
    deserializer.deserialize_map(Sources)
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AwardStore {
    #[serde(deserialize_with = "deserialize_sources")]
    sources: HashMap<String, Vec<Qso>>,
}

pub struct AwardIndex {
    labels: HashMap<Box<str>, usize>,
    entities: HashMap<u16, bool>,
    bands: HashMap<(u16, usize), bool>,
    modes: HashMap<(u16, usize), bool>,
    band_modes: HashMap<(u16, usize, usize), bool>,
}

mod lookup;

fn valid_source_name(source: &str) -> bool {
    !source.is_empty()
        && source.len() <= 32
        && source
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VuccStatus {
    New,
    Unconfirmed,
    Confirmed,
    Unknown,
}

#[derive(Default)]
pub struct VuccIndex {
    grids: HashMap<(&'static str, String), bool>,
    incomplete: HashSet<&'static str>,
}

fn vucc_band(band: &str) -> Option<&'static str> {
    match band {
        "6M" | "6m" => Some("6m"),
        "2M" | "2m" => Some("2m"),
        _ => None,
    }
}

fn grid_square(grid: &str) -> Option<String> {
    crate::reporter::normalize_grid(grid.get(..4)?)
}

impl VuccIndex {
    pub fn record(&mut self, qso: &Qso) {
        let Some(band) = vucc_band(&qso.band) else {
            return;
        };
        if let Some(grid) = qso.grid.as_deref().and_then(grid_square) {
            *self.grids.entry((band, grid)).or_default() |= qso.confirmed;
        } else {
            self.incomplete.insert(band);
        }
    }

    /// None outside 6 m and 2 m. Incomplete grid data affects only its own band.
    pub fn status(&self, band: &str, grid: Option<&str>) -> Option<VuccStatus> {
        let band = vucc_band(band)?;
        let Some(grid) = grid
            .and_then(grid_square)
            .filter(|_| !self.incomplete.contains(band))
        else {
            return Some(VuccStatus::Unknown);
        };
        Some(match self.grids.get(&(band, grid)) {
            None => VuccStatus::New,
            Some(false) => VuccStatus::Unconfirmed,
            Some(true) => VuccStatus::Confirmed,
        })
    }
}

impl AwardStore {
    /// False until an ADIF import or source replacement has been saved.
    pub fn is_initialized(&self) -> bool {
        !self.sources.is_empty()
    }
    /// Iterate across all sources. The same QSO can occur in more than one source.
    pub fn qsos(&self) -> impl Iterator<Item = &Qso> {
        self.sources.values().flatten()
    }

    /// Build an index once when looking up a batch of decoded stations.
    pub fn index(&self) -> AwardIndex {
        let mut index = AwardIndex {
            labels: HashMap::new(),
            entities: HashMap::new(),
            bands: HashMap::new(),
            modes: HashMap::new(),
            band_modes: HashMap::new(),
        };
        for qso in self.qsos() {
            if let Some(code) = qso.award_entity() {
                let band = index.intern(&qso.band);
                for mode in qso.award_modes() {
                    let mode = index.intern(mode);
                    *index.band_modes.entry((code, band, mode)).or_default() |= qso.confirmed;
                }
            }
        }
        // Each distinct combination contributes once, even across overlapping sources.
        for (&(code, band, mode), &confirmed) in &index.band_modes {
            *index.entities.entry(code).or_default() |= confirmed;
            *index.bands.entry((code, band)).or_default() |= confirmed;
            *index.modes.entry((code, mode)).or_default() |= confirmed;
        }
        index
    }
    /// Missing files represent an empty store. Other I/O and format errors are returned.
    pub fn load(path: &Path) -> crate::Result<Self> {
        match crate::regular_file::read(path) {
            Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(error.into()),
        }
    }

    /// Replace the on-disk snapshot atomically in the same directory.
    pub fn save(&self, path: &Path) -> crate::Result<()> {
        let parent = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        fs::create_dir_all(parent)?;
        let mut file = tempfile::NamedTempFile::new_in(parent)?;
        {
            let mut writer = std::io::BufWriter::new(&mut file);
            serde_json::to_writer(&mut writer, self)?;
            writer.flush()?;
        }
        file.as_file().sync_all()?;
        file.persist(path)?;
        Ok(())
    }

    /// Merge contacts transactionally. A malformed contact leaves the store unchanged.
    pub fn merge(&mut self, incoming: impl IntoIterator<Item = Qso>) -> crate::Result<usize> {
        let mut staged = self.clone();
        let count = staged.merge_source("adif", incoming)?;
        *self = staged;
        Ok(count)
    }

    /// Merge an ADIF import and publish it only after the snapshot is saved.
    pub fn merge_and_save(
        &mut self,
        path: &Path,
        incoming: impl IntoIterator<Item = Qso>,
    ) -> crate::Result<usize> {
        let mut staged = self.clone();
        let count = staged.merge_source("adif", incoming)?;
        staged.save(path)?;
        *self = staged;
        Ok(count)
    }

    /// Replace one source only after all records validate and the snapshot is saved.
    /// A failed or interrupted fetch must not call this method with partial records.
    pub fn replace_source_and_save(
        &mut self,
        path: &Path,
        source: &str,
        incoming: impl IntoIterator<Item = Qso>,
    ) -> crate::Result<usize> {
        if source == "adif" || !valid_source_name(source) {
            return Err("invalid award source".into());
        }
        let mut staged = self.clone();
        staged.sources.remove(source);
        let count = staged.merge_source(source, incoming)?;
        staged.save(path)?;
        *self = staged;
        Ok(count)
    }

    pub fn remove_source_and_save(&mut self, path: &Path, source: &str) -> crate::Result<()> {
        let mut staged = self.clone();
        staged.sources.remove(source);
        staged.save(path)?;
        *self = staged;
        Ok(())
    }

    fn merge_source(
        &mut self,
        source: &str,
        incoming: impl IntoIterator<Item = Qso>,
    ) -> crate::Result<usize> {
        let mut incoming: Vec<Qso> = incoming.into_iter().collect();
        for qso in &mut incoming {
            qso.normalize()?;
        }
        let qsos = self.sources.entry(source.to_string()).or_default();
        let mut index: HashMap<_, _> = qsos
            .iter()
            .enumerate()
            .map(|(i, qso)| (qso.key(), i))
            .collect();
        let count = incoming.len();
        for qso in incoming {
            if let Some(&i) = index.get(&qso.key()) {
                qsos[i].merge_duplicate(qso)?;
            } else {
                index.insert(qso.key(), qsos.len());
                qsos.push(qso);
            }
        }
        Ok(count)
    }

    pub fn status(&self, dxcc: u16, band: &str, mode: &str) -> AwardStatus {
        let mut result = AwardStatus::default();
        for qso in self.qsos().filter(|qso| qso.award_entity() == Some(dxcc)) {
            result.entity_worked = true;
            result.entity_confirmed |= qso.confirmed;
            let same_band = qso.band.eq_ignore_ascii_case(band);
            let same_mode = qso
                .award_modes()
                .any(|name| name.eq_ignore_ascii_case(mode));
            result.band_worked |= same_band;
            result.band_confirmed |= same_band && qso.confirmed;
            result.mode_worked |= same_mode;
            result.mode_confirmed |= same_mode && qso.confirmed;
            result.band_mode_worked |= same_band && same_mode;
            result.band_mode_confirmed |= same_band && same_mode && qso.confirmed;
        }
        result
    }
}

impl AwardIndex {
    fn intern(&mut self, label: &str) -> usize {
        if let Some(&id) = self.labels.get(label) {
            return id;
        }
        let id = self.labels.len();
        *self
            .labels
            .entry(label.to_ascii_uppercase().into_boxed_str())
            .or_insert(id)
    }

    pub fn status(&self, dxcc: u16, band: &str, mode: &str) -> AwardStatus {
        let band = self.labels.get(band.to_ascii_uppercase().as_str()).copied();
        let mode = self.labels.get(mode.to_ascii_uppercase().as_str()).copied();
        let entity = self.entities.get(&dxcc);
        let band_match = band.and_then(|band| self.bands.get(&(dxcc, band)));
        let mode_match = mode.and_then(|mode| self.modes.get(&(dxcc, mode)));
        let both = band
            .zip(mode)
            .and_then(|(band, mode)| self.band_modes.get(&(dxcc, band, mode)));
        AwardStatus {
            entity_worked: entity.is_some(),
            entity_confirmed: entity.copied().unwrap_or(false),
            band_worked: band_match.is_some(),
            band_confirmed: band_match.copied().unwrap_or(false),
            mode_worked: mode_match.is_some(),
            mode_confirmed: mode_match.copied().unwrap_or(false),
            band_mode_worked: both.is_some(),
            band_mode_confirmed: both.copied().unwrap_or(false),
        }
    }
}

// Older stores may contain malformed extensions. Only complete Maidenhead
// pairs can establish a location or increase its precision.
pub(crate) fn grid_prefix(grid: &str) -> &str {
    let mut end = 0;
    let (pairs, _) = grid.as_bytes().as_chunks::<2>();
    for (i, pair) in pairs.iter().take(6).enumerate() {
        if !pair.iter().all(|b| match i {
            0 => matches!(b.to_ascii_uppercase(), b'A'..=b'R'),
            2 | 4 => matches!(b.to_ascii_uppercase(), b'A'..=b'X'),
            _ => b.is_ascii_digit(),
        }) {
            break;
        }
        end += 2;
    }
    &grid[..end]
}

impl Qso {
    fn award_modes(&self) -> impl Iterator<Item = &str> {
        std::iter::once(self.mode.as_str()).chain(crate::adif::extended_submode_parent(&self.mode))
    }

    fn award_entity(&self) -> Option<u16> {
        self.dxcc.filter(|&code| code != 0)
    }

    /// ADIF 3.1.6 Date and Time types, https://www.adif.org/316/ADIF_316.htm
    pub(crate) fn validate_timestamp(&self) -> crate::Result<()> {
        use time::{Date, Time, macros::format_description};

        let clock = match self.time.len() {
            4 => format_description!("[hour][minute]"),
            6 => format_description!("[hour][minute][second]"),
            _ => return Err("invalid QSO".into()),
        };
        if self.date.len() != 8
            || !Date::parse(&self.date, format_description!("[year][month][day]"))
                .is_ok_and(|date| date.year() >= 1930)
            || Time::parse(&self.time, clock).is_err()
        {
            return Err("invalid QSO".into());
        }
        Ok(())
    }

    fn merge_duplicate(&mut self, other: Self) -> crate::Result<()> {
        if self.dxcc.zip(other.dxcc).is_some_and(|(a, b)| a != b) {
            return Err(LocationConflict("conflicting DXCC for duplicate QSO").into());
        }
        // A confirmation applies to the whole contact, including its location.
        let current = grid_prefix(self.grid.as_deref().unwrap_or_default());
        let incoming = other.grid.as_deref().unwrap_or_default();
        if self.cq_zone.zip(other.cq_zone).is_some_and(|(a, b)| a != b)
            || self
                .state
                .as_ref()
                .zip(other.state.as_ref())
                .is_some_and(|(a, b)| !a.eq_ignore_ascii_case(b))
            || current
                .bytes()
                .zip(incoming.bytes())
                .any(|(a, b)| !a.eq_ignore_ascii_case(&b))
        {
            return Err(LocationConflict("conflicting location for duplicate QSO").into());
        }
        if !incoming.is_empty() && incoming.len() >= current.len() {
            self.grid = other.grid;
        }
        self.confirmed |= other.confirmed;
        self.dxcc = self.dxcc.or(other.dxcc);
        self.state = self.state.take().or(other.state);
        self.cq_zone = self.cq_zone.or(other.cq_zone);
        Ok(())
    }

    pub(crate) fn normalize(&mut self) -> crate::Result<()> {
        self.call = self.call.trim().to_ascii_uppercase();
        self.band = self.band.trim().to_ascii_uppercase();
        self.mode = self.mode.trim().to_ascii_uppercase();
        self.date = self.date.trim().to_string();
        self.time = self.time.trim().to_string();
        self.validate_timestamp()?;
        self.state = self
            .state
            .take()
            .map(|s| s.trim().to_ascii_uppercase())
            .filter(|s| !s.is_empty());
        self.grid = self
            .grid
            .take()
            .map(|s| s.trim().to_ascii_uppercase())
            .filter(|s| !s.is_empty());
        if self.call.is_empty()
            || self.call.len() > 64
            || !self
                .call
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'/')
            || self.band.is_empty()
            || self.band.len() > 16
            || (!self.band.bytes().all(|c| c.is_ascii_alphanumeric())
                && !crate::adif::is_standard_band(&self.band))
            || self.mode.is_empty()
            || self.mode.len() > 32
            || (!self
                .mode
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'-')
                && crate::adif::extended_submode_parent(&self.mode).is_none())
            || self.cq_zone.is_some_and(|n| !(1..=40).contains(&n))
            || self
                .state
                .as_ref()
                .is_some_and(|s| s.len() > 16 || !s.bytes().all(|c| c.is_ascii_alphanumeric()))
            || self.grid.as_deref().is_some_and(|s| grid_prefix(s) != s)
        {
            return Err("invalid QSO".into());
        }
        Ok(())
    }

    fn key_parts(&self) -> [&str; 5] {
        [&self.call, &self.date, &self.time, &self.band, &self.mode]
    }

    fn key(&self) -> [String; 5] {
        self.key_parts().map(str::to_owned)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duplicate_source_names_block_qrz_clear_without_rewriting_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("awards.json");
        let repeated = r#"{"sources":{"adif":[
            {"call":"W1AW","date":"20261209","time":"1200","band":"20M",
             "mode":"FT8","dxcc":291,"confirmed":true}
        ],"adif":[]}}"#;
        let escaped = r#"{"sources":{"old log":[],"old\u0020log":[]}}"#;
        for json in [repeated, escaped] {
            fs::write(&path, json).unwrap();
            let clear = AwardStore::load(&path)
                .and_then(|mut store| store.remove_source_and_save(&path, "qrz"));
            assert!(clear.is_err());
            assert_eq!(fs::read_to_string(&path).unwrap(), json);
            assert!(serde_json::from_str::<AwardStore>(json).is_err());
        }
    }

    #[test]
    fn shared_contacts_and_empty_sources_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("awards.json");
        let contact = qso("9v1aa", "20m", "ft8", true);
        let store = AwardStore {
            sources: HashMap::from([
                ("adif".into(), vec![contact.clone()]),
                ("qrz".into(), vec![contact]),
                ("ADIF".into(), vec![]),
                ("old log".into(), vec![]),
            ]),
        };
        store.save(&path).unwrap();
        assert_eq!(AwardStore::load(&path).unwrap().sources, store.sources);
    }

    fn qso(call: &str, band: &str, mode: &str, confirmed: bool) -> Qso {
        Qso {
            call: call.into(),
            date: "20261209".into(),
            time: "1200".into(),
            band: band.into(),
            mode: mode.into(),
            dxcc: Some(381),
            confirmed,
            state: None,
            cq_zone: Some(28),
            grid: Some("OJ11".into()),
        }
    }

    #[test]
    fn invalid_utc_cannot_replace_saved_contacts() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("contacts.json");
        let mut store = AwardStore::default();
        let original = qso("9V1ABC", "20M", "FT8", true);
        store
            .replace_source_and_save(&path, "qrz", [original.clone()])
            .unwrap();
        let saved = fs::read(&path).unwrap();
        let mut invalid = qso("9V1BAD", "40M", "FT4", true);
        invalid.time = "240000".into();
        let replacement = [qso("9V1NEW", "40M", "FT4", false), invalid];
        assert!(
            store
                .replace_source_and_save(&path, "qrz", replacement)
                .is_err()
        );
        assert_eq!(fs::read(&path).unwrap(), saved);
        assert!(store.qsos().eq([&original]));
    }

    #[test]
    fn olivia_import_preserves_profiles_and_confirmation_across_sources() {
        let countries = crate::dxcc::CountryFile::bundled();
        let contacts = concat!(
            "<CALL:4>W1AW<QSO_DATE:8>20261209<TIME_ON:4>1200<BAND:3>20m<MODE:3>FT8<EOR>",
            "<CALL:4>W1AW<QSO_DATE:8>20261209<TIME_ON:4>1201<BAND:3>20m<MODE:6>OLIVIA<SUBMODE:12>Olivia 8/500<EOR>",
            "<CALL:4>W1AW<QSO_DATE:8>20261209<TIME_ON:4>1201<BAND:3>20m<MODE:6>OLIVIA<SUBMODE:13>OLIVIA 16/500<EOR>",
        );
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("contacts.json");
        let mut store = AwardStore::default();
        let rows = crate::adif::parse(contacts, &countries).unwrap();
        let mut confirmed = rows[1].clone();
        confirmed.confirmed = true;
        store.merge_and_save(&path, rows).unwrap();
        store
            .replace_source_and_save(&path, "qrz", [confirmed])
            .unwrap();
        let loaded = AwardStore::load(&path).unwrap();
        assert_eq!(loaded.qsos().count(), 4);
        let index = loaded.index();
        for (mode, worked, confirmed) in [
            ("Olivia", true, true),
            ("OLIVIA 8/500", true, true),
            ("olivia 16/500", true, false),
            ("OLIVIA 4/125", false, false),
            ("FT8", true, false),
        ] {
            let status = loaded.status(291, "20m", mode);
            assert_eq!(index.status(291, "20m", mode), status);
            assert_eq!(status.band_mode_worked, worked, "{mode}");
            assert_eq!(status.band_mode_confirmed, confirmed, "{mode}");
            assert!(!index.status(291, "40m", mode).band_mode_worked);
        }
    }

    #[test]
    fn submode_separators_do_not_admit_free_text_or_control_characters() {
        for (submode, parent) in [
            ("olivia 32/1000", "Olivia"),
            ("JT9E FAST", "JT9"),
            ("RIBBIT_PIX", "OFDM"),
            ("ribbit_sms", "OFDM"),
            ("SCAMP_OO_SLW", "MTONE"),
            ("SCAMP_FAST", "FSK"),
            ("VARA FM 1200", "DYNAMIC"),
        ] {
            let mut store = AwardStore::default();
            store.merge([qso("9V1AA", "40m", submode, true)]).unwrap();
            assert!(store.status(381, "40m", parent).band_mode_confirmed);
            assert!(
                store
                    .index()
                    .status(381, "40m", submode)
                    .band_mode_confirmed
            );
        }
        let mut store = AwardStore::default();
        for invalid in [
            "OLIVIA 8/0",
            "OLIVIA 8//500",
            "OLIVIA\t8/500",
            "SCAMP_?",
            "JT9 FAST",
        ] {
            let partial = qso("9V1AA", "20m", "OLIVIA 4/125", true);
            assert!(
                store
                    .merge([partial, qso("9V1AA", "20m", invalid, true)])
                    .is_err()
            );
            assert!(!store.is_initialized());
        }
    }

    #[test]
    fn only_a_missing_file_opens_as_a_new_store() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("awards.json");
        assert!(!AwardStore::load(&path).unwrap().is_initialized());
        fs::write(&path, []).unwrap();
        assert!(AwardStore::load(&path).is_err());
        assert!(AwardStore::load(dir.path()).is_err());
    }

    #[test]
    fn source_replacement_is_atomic_and_preserves_local_contacts() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("awards.json");
        let mut store = AwardStore::default();
        store.merge([qso("9V1AA", "20m", "FT8", false)]).unwrap();
        store
            .replace_source_and_save(&path, "qrz", [qso("9V1BB", "40m", "FT4", true)])
            .unwrap();
        let status = AwardStore::load(&path).unwrap().status(381, "40m", "FT4");
        assert!(status.entity_confirmed && status.band_mode_confirmed);
        let indexed = store.index().status(381, "20m", "FT8");
        assert!(
            indexed.entity_confirmed && indexed.band_mode_worked && !indexed.band_mode_confirmed
        );
        assert!(!store.index().status(291, "20m", "FT8").entity_worked);
        assert!(!store.status(381, "20m", "FT8").band_mode_confirmed);
        let mut invalid = qso("9V1CC", "40m", "FT8", false);
        invalid.date = "bad".into();
        assert!(
            store
                .replace_source_and_save(&path, "qrz", [invalid])
                .is_err()
        );
        assert!(
            AwardStore::load(&path)
                .unwrap()
                .status(381, "40m", "FT4")
                .band_mode_confirmed
        );
        store.replace_source_and_save(&path, "qrz", []).unwrap();
        let loaded = AwardStore::load(&path).unwrap();
        assert!(loaded.status(381, "20m", "FT8").band_mode_worked);
        assert!(!loaded.status(381, "40m", "FT4").band_worked);
    }

    #[test]
    fn merge_and_save_rolls_back_conflicts_and_save_failures_before_retry() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("awards.json");
        let mut store = AwardStore::default();
        store.merge([qso("9V1AA", "20m", "FT8", false)]).unwrap();
        let qrz = qso("9V1BB", "40M", "FT4", true);
        store
            .replace_source_and_save(&path, "qrz", [qrz.clone()])
            .unwrap();
        let original = AwardStore::load(&path).unwrap();
        let saved = fs::read(&path).unwrap();

        let upgrade = qso("9V1AA", "20M", "FT8", true);
        let added = qso("9V1CC", "40M", "FT8", false);
        let batch = [upgrade.clone(), added.clone(), added.clone()];
        let mut conflicting = batch.clone();
        conflicting[2].dxcc = Some(291);
        let error = store.merge_and_save(&path, conflicting).unwrap_err();
        assert_eq!(error.to_string(), "conflicting DXCC for duplicate QSO");
        assert_eq!(store.sources, original.sources);
        assert_eq!(fs::read(&path).unwrap(), saved);

        let directory = tempfile::tempdir_in(dir.path()).unwrap();
        let failed_save = store.merge_and_save(directory.path(), batch.clone());
        assert!(failed_save.is_err());
        assert_eq!(store.sources, original.sources);
        assert_eq!(fs::read(&path).unwrap(), saved);

        assert_eq!(store.merge_and_save(&path, batch).unwrap(), 3);
        assert_eq!(store.sources["adif"], [upgrade, added]);
        assert_eq!(store.sources["qrz"], [qrz]);
        assert_eq!(AwardStore::load(&path).unwrap().sources, store.sources);
    }

    #[test]
    fn decimal_bands_survive_a_mixed_adif_import_and_confirmation_update() {
        use crate::{adif, dxcc::CountryFile};

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("awards.json");
        let countries = CountryFile::bundled();
        let contact = "<CALL:4>W1AW<QSO_DATE:8>20240229<TIME_ON:6>160123<MODE:3>FT8<DXCC:3>291";
        let log = format!(
            "{contact}<BAND:3>20m<EOR>\n\
             {contact}<BAND:5>1.25m<EOR>\n\
             {contact}<BAND:6>1.25Cm<EOR>\n\
             {contact}<BAND:5>2.5mm<QSL_RCVD:1>Y<EOR>"
        );
        let mut store = AwardStore::default();
        let records = adif::parse(&log, &countries).unwrap();
        store.merge_and_save(&path, records).unwrap();

        let update = format!("{contact}<BAND:5>1.25M<LOTW_QSL_RCVD:1>Y<EOR>");
        store
            .merge_and_save(&path, adif::parse(&update, &countries).unwrap())
            .unwrap();
        let loaded = AwardStore::load(&path).unwrap();
        assert_eq!(loaded.qsos().count(), 4);
        let index = loaded.index();
        for (band, confirmed) in [
            ("20M", false),
            ("1.25m", true),
            ("1.25CM", false),
            ("2.5mm", true),
        ] {
            let status = index.status(291, band, "FT8");
            assert!(status.band_mode_worked, "{band}");
            assert_eq!(status.band_mode_confirmed, confirmed, "{band}");
        }
    }

    #[test]
    fn decimal_band_typos_do_not_partially_replace_qrz_contacts() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("awards.json");
        let mut store = AwardStore::default();
        store
            .replace_source_and_save(&path, "qrz", [qso("9V1AA", "1.25m", "FT8", true)])
            .unwrap();
        let original = fs::read(&path).unwrap();
        for band in ["1.25", ".25M", "1..25m", "1.2m", "1.25mm", "2.5cm", "20m."] {
            let rows = [
                qso("9V1BB", "20m", "FT4", true),
                qso("9V1CC", band, "FT4", true),
            ];
            assert!(
                store.replace_source_and_save(&path, "qrz", rows).is_err(),
                "{band}"
            );
            assert!(store.status(381, "1.25m", "FT8").band_mode_confirmed);
            assert!(!store.status(381, "20m", "FT4").band_worked);
            assert_eq!(fs::read(&path).unwrap(), original);
        }
    }

    #[test]
    fn removing_qrz_source_returns_an_uninitialized_store_without_erasing_imports() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("awards.json");
        let mut store = AwardStore::default();
        store.replace_source_and_save(&path, "qrz", []).unwrap();
        assert!(store.is_initialized());
        store.remove_source_and_save(&path, "qrz").unwrap();
        assert!(!AwardStore::load(&path).unwrap().is_initialized());
        store
            .merge_and_save(&path, [qso("W1AW", "20m", "FT8", true)])
            .unwrap();
        store
            .replace_source_and_save(&path, "qrz", [qso("K1ABC", "40m", "FT8", false)])
            .unwrap();
        store.remove_source_and_save(&path, "qrz").unwrap();
        let restored = AwardStore::load(&path).unwrap();
        assert!(restored.is_initialized());
        assert_eq!(
            restored.qsos().map(|q| q.call.as_str()).collect::<Vec<_>>(),
            vec!["W1AW"]
        );
    }

    #[test]
    fn explicit_no_entity_keeps_the_contact_without_awarding_its_prefix() {
        use crate::{adif::parse, dxcc::CountryFile};

        let countries = CountryFile::bundled();
        let fields = "<QSO_DATE:8>20261209<TIME_ON:4>1234<BAND:3>20m<MODE:3>FT8<QSL_RCVD:1>Y";
        let input = format!("<CALL:4>W1AW{fields}<DXCC:1>0<EOR><CALL:6>9V1ABC{fields}<EOR>");
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("awards.json");
        AwardStore::default()
            .merge_and_save(&path, parse(&input, &countries).unwrap())
            .unwrap();
        let mut store = AwardStore::load(&path).unwrap();
        let index = store.index();
        assert_eq!(store.qsos().count(), 2);
        assert!(store.qsos().any(|q| q.call == "W1AW" && q.confirmed));
        for (code, confirmed) in [(0, false), (291, false), (381, true)] {
            let status = store.status(code, "20m", "FT8");
            assert_eq!(status.entity_worked, confirmed, "{code}");
            assert_eq!(status.band_mode_confirmed, confirmed, "{code}");
            assert_eq!(index.status(code, "20m", "FT8"), status);
        }

        // A later import must not attach the confirmation to a different entity.
        let conflicting = format!("<CALL:4>W1AW{fields}<DXCC:3>291<EOR>");
        assert!(
            store
                .merge(parse(&conflicting, &countries).unwrap())
                .is_err()
        );
        assert!(!store.status(291, "20m", "FT8").entity_worked);
    }

    #[test]
    fn invalid_or_conflicting_merge_does_not_partially_change_store() {
        let mut store = AwardStore::default();
        let original = qso("9V1AA", "20m", "FT8", false);
        store.merge([original.clone()]).unwrap();
        let mut conflicting = original;
        conflicting.dxcc = Some(291);
        assert!(
            store
                .merge([qso("9V1BB", "40m", "FT4", true), conflicting])
                .is_err()
        );
        assert!(!store.status(381, "40m", "FT4").band_worked);
    }

    #[test]
    fn indexed_status_matches_scan_across_sources() {
        let mut store = AwardStore::default();
        let mut other = qso("W1AW", "20m", "FT8", false);
        other.dxcc = Some(291);
        let mut unknown = qso("N0CALL", "6m", "CW", true);
        unknown.dxcc = None;
        store
            .merge([
                qso("9V1AA", "20m", "FT8", false),
                qso("9V1BB", "20m", "CW", true),
                qso("9V1CC", "40m", "FT8", false),
                qso("9V1DD", "40m", "FT4", true),
                qso("9V1EE", "15m", "FT4", false),
                qso("9V1FF", "20m", "SSB", false),
                other,
                unknown,
            ])
            .unwrap();
        store
            .merge_source(
                "qrz",
                [
                    qso("9V1CC", "40M", "ft8", true),
                    qso("9V1DD", "40M", "ft4", false),
                ],
            )
            .unwrap();

        // Saved logbooks can contain raw labels that have not gone through merge.
        store.sources.insert(
            "legacy".into(),
            vec![
                qso("9V1GG", "15m", "ft4", true),
                qso("9V1HH", "6m", "cW", false),
            ],
        );
        let index = store.index();
        for code in [381, 291, 0] {
            for band in ["20m", "40M", "15m", "6m"] {
                for mode in ["Ft8", "fT4", "cW", "Ssb", "AM"] {
                    assert_eq!(
                        index.status(code, band, mode),
                        store.status(code, band, mode),
                        "{code} {band} {mode}"
                    );
                }
            }
        }
        drop(store);
        assert!(index.status(381, "40m", "FT8").band_mode_confirmed);
        assert!(index.status(381, "15M", "FT4").band_mode_confirmed);
        assert!(index.status(381, "6m", "cw").band_mode_worked);
    }

    #[test]
    fn conflicting_locations_cannot_transfer_a_confirmation() {
        use crate::{adif::parse, dxcc::CountryFile};

        let countries = CountryFile::bundled();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("awards.json");
        let contact = |location: &str, qsl: char| {
            let record = format!(
                "<CALL:4>W1AW<QSO_DATE:8>20261208<TIME_ON:4>0400<BAND:2>6M\
                 <MODE:3>FT8<DXCC:3>291{location}<QSL_RCVD:1>{qsl}<EOR>"
            );
            parse(&record, &countries).unwrap().pop().unwrap()
        };
        for (first, second) in [
            ("<GRIDSQUARE:4>FN31", "<GRIDSQUARE:4>FN32"),
            ("<STATE:2>CT", "<STATE:2>MA"),
            ("<CQZ:1>5", "<CQZ:1>4"),
        ] {
            let mut store = AwardStore::default();
            let original = contact(first, 'N');
            let confirmed = contact(second, 'Y');
            store.merge_and_save(&path, [original.clone()]).unwrap();
            let bytes = fs::read(&path).unwrap();
            let batch = [qso("9V1AA", "20m", "CW", true), confirmed.clone()];
            let err = store.merge_and_save(&path, batch).unwrap_err();
            assert!(err.is::<LocationConflict>(), "{first}: {err}");
            assert!(
                store
                    .replace_source_and_save(&path, "qrz", [confirmed.clone(), original.clone()])
                    .is_err()
            );
            assert_eq!(fs::read(&path).unwrap(), bytes);
            assert_eq!(store.qsos().collect::<Vec<_>>(), [&original]);

            store
                .replace_source_and_save(&path, "qrz", [confirmed])
                .unwrap();
            assert_eq!(AwardStore::load(&path).unwrap().qsos().count(), 2);
        }
    }

    #[test]
    fn malformed_grid_cannot_displace_a_valid_square_or_block_a_later_confirmation() {
        let mut store = AwardStore::default();
        let mut contact = qso("W1AW", "6M", "FT8", false);
        contact.dxcc = Some(291);
        contact.cq_zone = Some(5);
        contact.grid = Some("FN31".into());
        store.merge([contact.clone()]).unwrap();
        for grid in [
            "SN",
            "FN3",
            "FN3A",
            "FN31ZZ",
            "FN31PR0X",
            "FN31PR00A9",
            "FN31PR00XXZZ",
        ] {
            let mut bad = contact.clone();
            bad.grid = Some(grid.into());
            let error = store.merge([bad]).unwrap_err();
            assert!(!error.is::<LocationConflict>(), "{grid}");
            assert!(store.qsos().eq([&contact]));
        }
        contact.grid = Some("fn31pr".into());
        contact.confirmed = true;
        store.merge([contact.clone()]).unwrap();
        let saved = store.qsos().next().unwrap();
        assert!(saved.confirmed);
        assert_eq!(saved.grid.as_deref(), Some("FN31PR"));
        for grid in ["FN", "FN31PR09", "FN31PR09ax", "FN31PR09AX56"] {
            contact.grid = Some(grid.into());
            store.merge([contact.clone()]).unwrap();
        }
        assert_eq!(
            store.qsos().next().unwrap().grid.as_deref(),
            Some("FN31PR09AX56")
        );
    }

    #[test]
    fn legacy_invalid_suffix_keeps_its_square_and_accepts_a_correction() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("awards.json");
        let mut old = qso("W1AW", "6M", "FT8", false);
        old.dxcc = Some(291);
        old.cq_zone = Some(5);
        old.grid = Some("FN31ZZ".into());
        let mut store = AwardStore::default();
        store.sources.insert("adif".into(), vec![old.clone()]);
        store.save(&path).unwrap();
        let mut store = AwardStore::load(&path).unwrap();
        let mut confirmed = old.clone();
        confirmed.confirmed = true;
        confirmed.grid = Some("FN32".into());
        assert!(
            store
                .merge_and_save(&path, [confirmed.clone()])
                .unwrap_err()
                .is::<LocationConflict>()
        );
        assert!(store.qsos().eq([&old]));
        confirmed.grid = Some("FN31PR".into());
        store.merge_and_save(&path, [confirmed.clone()]).unwrap();
        assert!(AwardStore::load(&path).unwrap().qsos().eq([&confirmed]));

        // A corrupt extension does not erase a known subsquare.
        old.grid = Some("FN31PRZZ".into());
        store.sources.insert("adif".into(), vec![old.clone()]);
        confirmed.grid = Some("FN31PS".into());
        assert!(
            store
                .merge([confirmed])
                .unwrap_err()
                .is::<LocationConflict>()
        );
        assert!(store.qsos().eq([&old]));
    }

    #[test]
    fn compatible_location_details_still_upgrade_a_contact() {
        let mut coarse = qso("W1AW", "6M", "FT8", false);
        coarse.dxcc = Some(291);
        coarse.cq_zone = None;
        coarse.grid = Some("fn31".into());
        coarse.state = Some("ct".into());
        let mut detailed = coarse.clone();
        detailed.grid = Some("FN31PR".into());
        detailed.state = None;
        detailed.cq_zone = Some(5);
        detailed.confirmed = true;
        for pair in [[coarse.clone(), detailed.clone()], [detailed, coarse]] {
            let mut store = AwardStore::default();
            store.merge(pair).unwrap();
            assert_eq!(store.qsos().count(), 1);
            let q = store.qsos().next().unwrap();
            assert!(q.confirmed);
            assert_eq!(q.state.as_deref(), Some("CT"));
            assert_eq!(q.cq_zone, Some(5));
            assert_eq!(q.grid.as_deref(), Some("FN31PR"));
            let mut conflicting = q.clone();
            conflicting.grid = Some("FN31PS".into());
            assert!(
                store
                    .merge([conflicting])
                    .unwrap_err()
                    .is::<LocationConflict>()
            );
            assert_eq!(store.qsos().next().unwrap().grid.as_deref(), Some("FN31PR"));
        }
    }
}
