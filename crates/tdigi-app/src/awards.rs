use crate::controller::Controller;
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};
use tdigi_core::{
    adif,
    awards::{AwardStatus, AwardStore, Qso},
    dxcc::{CountryFile, Entity},
};

const STORE_ERROR: &str = "Logbook unavailable. Check storage permissions.";
const ADIF_ERROR: &str = "Import failed. Check the ADIF file and storage permissions.";
const COUNTRY_ERROR: &str = "Import failed. Check both country files and the 5 MB limit.";

pub(crate) fn contact_error(error: tdigi_core::Error, fallback: &'static str) -> &'static str {
    if error.is::<tdigi_core::awards::LocationConflict>() {
        "Duplicate contacts disagree on location. Check the logbook."
    } else {
        fallback
    }
}

pub struct AwardService {
    pub inner: Mutex<AwardData>,
}

pub struct AwardData {
    pub countries: Arc<CountryFile>,
    store: Option<AwardStore>,
    path: PathBuf,
    country_path: PathBuf,
}

struct AwardLock(fs::File);

impl Drop for AwardLock {
    fn drop(&mut self) {
        // A forked decoder can briefly retain a duplicate of this descriptor.
        let _ = self.0.unlock();
    }
}

impl AwardData {
    fn update_store<T>(
        &mut self,
        edit: impl FnOnce(&mut AwardStore, &Path) -> tdigi_core::Result<T>,
    ) -> tdigi_core::Result<T> {
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent)?;
        }
        // The JSON file itself is atomically replaced. Lock a stable sibling
        // across both the read and write, even for the first import.
        let mut name = self.path.as_os_str().to_owned();
        name.push(".lock");
        let lock = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(name)?;
        lock.try_lock()?;
        let _lock = AwardLock(lock);
        let mut latest = AwardStore::load(&self.path)?;
        let result = edit(&mut latest, &self.path)?;
        self.store = Some(latest);
        Ok(result)
    }

    fn merge_adif(&mut self, qsos: Vec<Qso>) -> tdigi_core::Result<usize> {
        self.update_store(|store, path| store.merge_and_save(path, qsos))
    }

    /// Replace QRZ data after all pages and confirmations have been fetched.
    pub fn replace_qrz(&mut self, qsos: Vec<Qso>) -> tdigi_core::Result<usize> {
        self.update_store(|store, path| store.replace_source_and_save(path, "qrz", qsos))
    }
}

#[derive(Serialize, Deserialize)]
struct CountryFiles {
    dat: String,
    csv: String,
}

impl CountryFiles {
    fn parse(&self) -> Result<CountryFile, &'static str> {
        if self.dat.len() > 5_000_000 || self.csv.len() > 5_000_000 {
            return Err(COUNTRY_ERROR);
        }
        let countries =
            CountryFile::parse_with_csv(&self.dat, &self.csv).map_err(|_| COUNTRY_ERROR)?;
        if countries.entity_count() < 300 {
            return Err(COUNTRY_ERROR);
        }
        Ok(countries)
    }
}

impl AwardService {
    pub fn open_for_controller(path: PathBuf, controller: &Controller) -> Self {
        let mut service = Self::open(path);
        controller.set_countries(service.inner.get_mut().unwrap().countries.clone());
        service
    }

    pub fn open(path: PathBuf) -> Self {
        let store = AwardStore::load(&path).ok();
        let country_path = path.with_file_name("cty.json");
        let countries = tdigi_core::regular_file::read(&country_path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<CountryFiles>(&bytes).ok())
            .and_then(|files| files.parse().ok())
            .unwrap_or_else(CountryFile::bundled);
        Self {
            inner: Mutex::new(AwardData {
                countries: Arc::new(countries),
                store,
                path,
                country_path,
            }),
        }
    }

    pub fn clear_qrz(&self) -> Result<(), &'static str> {
        self.inner
            .lock()
            .map_err(|_| STORE_ERROR)?
            .update_store(|store, path| store.remove_source_and_save(path, "qrz"))
            .map_err(|_| STORE_ERROR)
    }

    #[allow(dead_code)]
    pub fn parse_records(&self, input: &str) -> Result<Vec<adif::AdifRecord>, &'static str> {
        let data = self.inner.lock().map_err(|_| STORE_ERROR)?;
        adif::parse_records(input, &data.countries).map_err(|_| ADIF_ERROR)
    }
}

#[tauri::command]
pub fn import_country_files(
    service: tauri::State<'_, AwardService>,
    controller: tauri::State<'_, Controller>,
    dat: String,
    csv: String,
) -> Result<(), &'static str> {
    save_country_files(&service, &controller, dat, csv)
}

pub(crate) fn save_country_files(
    service: &AwardService,
    controller: &Controller,
    dat: String,
    csv: String,
) -> Result<(), &'static str> {
    let files = CountryFiles { dat, csv };
    let countries = files.parse()?;
    let mut data = service.inner.lock().map_err(|_| STORE_ERROR)?;
    let parent = data.country_path.parent().ok_or(COUNTRY_ERROR)?;
    fs::create_dir_all(parent).map_err(|_| COUNTRY_ERROR)?;
    let mut file = tempfile::NamedTempFile::new_in(parent).map_err(|_| COUNTRY_ERROR)?;
    serde_json::to_writer(&mut file, &files).map_err(|_| COUNTRY_ERROR)?;
    file.flush()
        .and_then(|_| file.as_file().sync_all())
        .map_err(|_| COUNTRY_ERROR)?;
    file.persist(&data.country_path)
        .map_err(|_| COUNTRY_ERROR)?;
    // Keep concurrent imports in persistence order. Receive callbacks only use their own Arc.
    let countries = Arc::new(countries);
    controller.set_countries(countries.clone());
    data.countries = countries;
    Ok(())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AwardQuery {
    call: String,
    band: String,
    mode: String,
    #[serde(default)]
    grid: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AwardMatch {
    entity: Option<Entity>,
    status: Option<AwardStatus>,
    extras: AwardExtras,
}

#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct AwardExtras {
    waz_possible: bool,
    waz_unconfirmed_possible: bool,
    vucc_grid_needed: bool,
    vucc_grid_unconfirmed: bool,
    was_unconfirmed_possible: bool,
}

fn grid_square(grid: &str) -> Option<String> {
    let bytes = grid.as_bytes();
    if bytes.len() < 4
        || !bytes[..2]
            .iter()
            .all(|c| (b'A'..=b'R').contains(&c.to_ascii_uppercase()))
        || !bytes[2..4].iter().all(u8::is_ascii_digit)
    {
        return None;
    }
    Some(grid[..4].to_ascii_uppercase())
}

fn extra_awards(
    store: &AwardStore,
    queries: &[AwardQuery],
    countries: &CountryFile,
) -> Vec<AwardExtras> {
    let mut zones = HashMap::<u8, bool>::new();
    let mut grids = HashMap::<(String, String), bool>::new();
    let mut missing_grids = HashSet::new();
    let mut states = HashMap::<&str, bool>::new();
    // State confirmations apply to everyone, but only queried calls need
    // their possible states tracked individually.
    let mut calls: HashMap<_, HashSet<&str>> = queries
        .iter()
        .map(|query| (query.call.to_ascii_uppercase(), HashSet::new()))
        .collect();
    let mut missing_zone = false;
    let mut missing_state = false;
    const STATES: &str = " AL AK AZ AR CA CO CT DE FL GA HI ID IL IN IA KS KY LA ME MD MA MI MN MS MO MT NE NV NH NJ NM NY NC ND OH OK OR PA RI SC SD TN TX UT VT VA WA WV WI WY ";
    for qso in store.qsos() {
        if let Some(zone) = qso.cq_zone {
            *zones.entry(zone).or_default() |= qso.confirmed;
        } else {
            missing_zone = true;
        }
        if matches!(qso.band.as_str(), "6M" | "2M") {
            if let Some(grid) = qso.grid.as_deref().and_then(grid_square) {
                *grids.entry((qso.band.clone(), grid)).or_default() |= qso.confirmed;
            } else {
                missing_grids.insert(qso.band.clone());
            }
        }
        let valid_state = qso.state.as_ref().filter(|state| {
            STATES.contains(&format!(" {state} "))
                && match qso.dxcc {
                    Some(6) => state.as_str() == "AK",
                    Some(110) => state.as_str() == "HI",
                    Some(291) => !matches!(state.as_str(), "AK" | "HI"),
                    _ => false,
                }
        });
        if qso.dxcc.is_none() || (matches!(qso.dxcc, Some(6 | 110 | 291)) && valid_state.is_none())
        {
            missing_state = true;
        }
        if let Some(state) = valid_state {
            *states.entry(state).or_default() |= qso.confirmed;
            if let Some(values) = calls.get_mut(&qso.call) {
                values.insert(state);
            }
        }
    }
    queries
        .iter()
        .map(|query| {
            if !store.is_initialized() {
                return AwardExtras::default();
            }
            let band = query.band.to_ascii_uppercase();
            let zone = countries.lookup(&query.call).map(|entity| entity.cq_zone);
            let waz_possible = !missing_zone && zone.is_some_and(|zone| !zones.contains_key(&zone));
            let waz_unconfirmed_possible =
                !missing_zone && zone.is_some_and(|zone| zones.get(&zone) == Some(&false));
            let grid = query.grid.as_deref().and_then(grid_square);
            let progress = if matches!(band.as_str(), "6M" | "2M") && !missing_grids.contains(&band)
            {
                grid.map(|grid| grids.get(&(band.clone(), grid)).copied())
            } else {
                None
            };
            let call_states = calls.get(&query.call.to_ascii_uppercase());
            let was_unconfirmed_possible = !missing_state
                && call_states.is_some_and(|values| {
                    values.len() == 1
                        && values
                            .iter()
                            .next()
                            .is_some_and(|state| states.get(*state) == Some(&false))
                });
            AwardExtras {
                waz_possible,
                waz_unconfirmed_possible,
                vucc_grid_needed: matches!(progress, Some(None)),
                vucc_grid_unconfirmed: matches!(progress, Some(Some(false))),
                was_unconfirmed_possible,
            }
        })
        .collect()
}

#[tauri::command]
pub fn lookup_awards(
    service: tauri::State<'_, AwardService>,
    queries: Vec<AwardQuery>,
) -> Result<Vec<AwardMatch>, &'static str> {
    if queries.len() > 500 {
        return Err("Too many lookups. Request fewer contacts.");
    }
    let data = service.inner.lock().map_err(|_| STORE_ERROR)?;
    let store = data.store.as_ref().ok_or(STORE_ERROR)?;
    let index = store.index();
    let extras = extra_awards(store, &queries, &data.countries);
    Ok(queries
        .into_iter()
        .zip(extras)
        .map(|(query, extras)| {
            let entity = data.countries.lookup(&query.call);
            let status = entity
                .as_ref()
                .and_then(|e| e.dxcc_code)
                .filter(|_| store.is_initialized() && !query.band.is_empty())
                .map(|code| index.status(code, &query.band, &query.mode));
            AwardMatch {
                entity,
                status,
                extras,
            }
        })
        .collect())
}

#[tauri::command]
pub fn import_adif(
    service: tauri::State<'_, AwardService>,
    input: String,
) -> Result<usize, &'static str> {
    let mut data = service.inner.lock().map_err(|_| STORE_ERROR)?;
    let qsos = adif::parse(&input, &data.countries).map_err(|_| ADIF_ERROR)?;
    if qsos.is_empty() {
        return Err("No contacts found. Check the ADIF file.");
    }
    data.merge_adif(qsos)
        .map_err(|err| contact_error(err, ADIF_ERROR))
}

#[cfg(test)]
mod extra_tests {
    use super::*;

    fn contact(call: &str) -> Qso {
        Qso {
            call: call.into(),
            date: "20261209".into(),
            time: "1234".into(),
            band: "20m".into(),
            mode: "FT8".into(),
            dxcc: Some(291),
            confirmed: true,
            state: None,
            cq_zone: None,
            grid: None,
        }
    }

    #[test]
    fn clearing_qrz_preserves_another_instances_import() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("awards.json");
        let mut other = AwardStore::default();
        other
            .replace_source_and_save(&path, "qrz", [contact("W1AW")])
            .unwrap();
        let service = AwardService::open(path.clone());
        other.merge_and_save(&path, [contact("K1ABC")]).unwrap();

        service.clear_qrz().unwrap();

        let check = |store: &AwardStore| {
            assert_eq!(
                store.qsos().map(|q| q.call.as_str()).collect::<Vec<_>>(),
                ["K1ABC"]
            );
        };
        check(&AwardStore::load(&path).unwrap());
        check(service.inner.lock().unwrap().store.as_ref().unwrap());
    }

    #[test]
    fn clearing_qrz_leaves_an_unreadable_snapshot_untouched() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("awards.json");
        let service = AwardService::open(path.clone());
        fs::write(&path, b"unfinished logbook").unwrap();
        assert!(service.clear_qrz().is_err());
        assert_eq!(fs::read(&path).unwrap(), b"unfinished logbook");
    }

    #[test]
    fn stale_import_and_sync_preserve_changes_from_the_other_window() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("new").join("awards.json");
        let a = AwardService::open(path.clone());
        let b = AwardService::open(path.clone());
        let mut first = a.inner.lock().unwrap();
        first.replace_qrz(vec![contact("W1AW")]).unwrap();
        b.clear_qrz().unwrap();
        first.merge_adif(vec![contact("K1ABC")]).unwrap();
        let calls = || {
            let snapshot = AwardStore::load(&path).unwrap();
            let mut names = snapshot.qsos().map(|q| q.call.clone()).collect::<Vec<_>>();
            names.sort();
            names
        };
        assert_eq!(calls(), ["K1ABC"]);
        b.inner
            .lock()
            .unwrap()
            .replace_qrz(vec![contact("W2XYZ")])
            .unwrap();
        assert_eq!(calls(), ["K1ABC", "W2XYZ"]);
        first.merge_adif(vec![contact("K3DEF")]).unwrap();
        assert_eq!(calls(), ["K1ABC", "K3DEF", "W2XYZ"]);
        assert_eq!(first.store.as_ref().unwrap().qsos().count(), 3);
    }

    #[test]
    fn a_busy_logbook_rejects_edits_without_publishing_them() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("awards.json");
        let service = AwardService::open(path.clone());
        let mut data = service.inner.lock().unwrap();
        data.merge_adif(vec![contact("K1ABC")]).unwrap();
        let saved = fs::read(&path).unwrap();
        let lock = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(dir.path().join("awards.json.lock"))
            .unwrap();
        lock.try_lock().unwrap();
        assert!(data.merge_adif(vec![contact("K2ABC")]).is_err());
        assert!(data.replace_qrz(vec![contact("W1AW")]).is_err());
        assert_eq!(fs::read(&path).unwrap(), saved);
        assert_eq!(data.store.as_ref().unwrap().qsos().count(), 1);
        lock.unlock().unwrap();
        data.merge_adif(vec![contact("K2ABC")]).unwrap();
        assert_eq!(AwardStore::load(&path).unwrap().qsos().count(), 2);
    }

    #[test]
    fn extras_require_evidence_and_stop_claiming_novelty_for_incomplete_logs() {
        let countries = CountryFile::bundled();
        let mut store = AwardStore::default();
        let mut qso = Qso {
            call: "W1AW".into(),
            date: "20261209".into(),
            time: "1234".into(),
            band: "6M".into(),
            mode: "FT8".into(),
            dxcc: Some(291),
            confirmed: false,
            state: Some("CT".into()),
            cq_zone: Some(5),
            grid: Some("FN31".into()),
        };
        let query = || AwardQuery {
            call: "W1AW".into(),
            band: "6m".into(),
            mode: "FT8".into(),
            grid: Some("FN31ab".into()),
        };
        assert!(!extra_awards(&store, &[query()], &countries)[0].vucc_grid_needed);
        store.merge([qso.clone()]).unwrap();
        let results = extra_awards(&store, &[query()], &countries);
        assert!(results[0].waz_unconfirmed_possible);
        assert!(results[0].vucc_grid_unconfirmed);
        assert!(results[0].was_unconfirmed_possible);
        let mut other = query();
        other.grid = Some("FN32".into());
        assert!(extra_awards(&store, &[other], &countries)[0].vucc_grid_needed);
        let mut lower = query();
        lower.call = "w1aw".into();
        let mut other = query();
        other.call = "K1XYZ".into();
        let results = extra_awards(&store, &[lower, other, query()], &countries);
        assert!(results[0].was_unconfirmed_possible);
        assert!(!results[1].was_unconfirmed_possible);
        assert!(results[2].was_unconfirmed_possible);
        let mut elsewhere = qso.clone();
        elsewhere.state = Some("MA".into());
        elsewhere.time = "1235".into();
        let mut ambiguous = store.clone();
        ambiguous.merge([elsewhere]).unwrap();
        assert!(!extra_awards(&ambiguous, &[query()], &countries)[0].was_unconfirmed_possible);
        let mut confirmed = qso.clone();
        confirmed.call = "K1XYZ".into();
        confirmed.confirmed = true;
        let mut worked = store.clone();
        worked.merge([confirmed]).unwrap();
        assert!(!extra_awards(&worked, &[query()], &countries)[0].was_unconfirmed_possible);
        qso.call = "K1ABC".into();
        qso.cq_zone = None;
        qso.grid = None;
        qso.state = None;
        store.merge([qso]).unwrap();
        let results = extra_awards(&store, &[query()], &countries);
        assert!(!results[0].waz_unconfirmed_possible);
        assert!(!results[0].vucc_grid_unconfirmed);
        assert!(!results[0].was_unconfirmed_possible);
    }

    #[cfg(unix)]
    #[test]
    fn startup_rejects_writerless_fifos() {
        use std::{
            env,
            process::{Command, Stdio},
            thread,
            time::{Duration, Instant},
        };

        const CHILD_PATH: &str = "TDIGI_TEST_AWARDS_FIFO";
        if let Some(path) = env::var_os(CHILD_PATH) {
            let path = PathBuf::from(path);
            let stamp = path.with_file_name("qrz-last-sync");
            let data = AwardService::open(path).inner.into_inner().unwrap();
            assert!(data.store.is_none());
            assert_eq!(data.countries.lookup("W1AW").unwrap().dxcc_code, Some(291));
            assert_eq!(crate::qrz_state::read_last_sync(&stamp), None);
            return;
        }

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("awards.json");
        assert!(
            Command::new("mkfifo")
                .arg(&path)
                .arg(dir.path().join("cty.json"))
                .arg(dir.path().join("qrz-last-sync"))
                .status()
                .unwrap()
                .success()
        );
        // Keep a blocking open in any reader from hanging the test suite.
        let mut child = Command::new(env::current_exe().unwrap())
            .args([
                "--exact",
                "awards::extra_tests::startup_rejects_writerless_fifos",
            ])
            .env(CHILD_PATH, path)
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while child.try_wait().unwrap().is_none() {
            if Instant::now() >= deadline {
                let _ = child.kill();
                child.wait().unwrap();
                panic!("award startup blocked on a FIFO");
            }
            thread::sleep(Duration::from_millis(10));
        }
        let output = child.wait_with_output().unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success() && stdout.contains("1 passed"),
            "{stdout}"
        );
    }
}
