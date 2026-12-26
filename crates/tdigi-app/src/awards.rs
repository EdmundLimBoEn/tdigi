use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    fs,
    io::Write,
    path::PathBuf,
    sync::Mutex,
};
use tdigi_core::{
    adif,
    awards::{AwardStatus, AwardStore, Qso},
    dxcc::{CountryFile, Entity},
};

const STORE_ERROR: &str = "Logbook unavailable. Check storage permissions.";
const ADIF_ERROR: &str = "Import failed. Check the ADIF file and storage permissions.";
const COUNTRY_ERROR: &str = "Import failed. Check both country files and the 5 MB limit.";

pub struct AwardService {
    pub inner: Mutex<AwardData>,
}

pub struct AwardData {
    pub countries: CountryFile,
    pub store: Option<AwardStore>,
    pub path: PathBuf,
    pub country_path: PathBuf,
}

#[derive(Serialize, Deserialize)]
struct CountryFiles {
    dat: String,
    csv: String,
}

impl AwardService {
    pub fn open(path: PathBuf) -> Self {
        let store = AwardStore::load(&path).ok();
        let country_path = path.with_file_name("cty.json");
        let countries = tdigi_core::regular_file::read(&country_path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<CountryFiles>(&bytes).ok())
            .and_then(|files| CountryFile::parse_with_csv(&files.dat, &files.csv).ok())
            .unwrap_or_else(CountryFile::bundled);
        Self {
            inner: Mutex::new(AwardData {
                countries,
                store,
                path,
                country_path,
            }),
        }
    }

    /// Replace QRZ data after all pages and confirmations have been fetched.
    #[allow(dead_code)]
    pub fn replace_qrz(&self, qsos: Vec<Qso>) -> Result<usize, &'static str> {
        let mut data = self.inner.lock().map_err(|_| STORE_ERROR)?;
        let path = data.path.clone();
        data.store
            .as_mut()
            .ok_or(STORE_ERROR)?
            .replace_source_and_save(&path, "qrz", qsos)
            .map_err(|_| STORE_ERROR)
    }

    pub fn clear_qrz(&self) -> Result<(), &'static str> {
        let mut data = self.inner.lock().map_err(|_| STORE_ERROR)?;
        let path = data.path.clone();
        data.store
            .as_mut()
            .ok_or(STORE_ERROR)?
            .remove_source_and_save(&path, "qrz")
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
    dat: String,
    csv: String,
) -> Result<(), &'static str> {
    if dat.len() > 5_000_000 || csv.len() > 5_000_000 {
        return Err(COUNTRY_ERROR);
    }
    let countries = CountryFile::parse_with_csv(&dat, &csv).map_err(|_| COUNTRY_ERROR)?;
    if countries.entity_count() < 300 {
        return Err(COUNTRY_ERROR);
    }
    let mut data = service.inner.lock().map_err(|_| STORE_ERROR)?;
    let parent = data.country_path.parent().ok_or(COUNTRY_ERROR)?;
    fs::create_dir_all(parent).map_err(|_| COUNTRY_ERROR)?;
    let mut file = tempfile::NamedTempFile::new_in(parent).map_err(|_| COUNTRY_ERROR)?;
    serde_json::to_writer(&mut file, &CountryFiles { dat, csv }).map_err(|_| COUNTRY_ERROR)?;
    file.flush()
        .and_then(|_| file.as_file().sync_all())
        .map_err(|_| COUNTRY_ERROR)?;
    file.persist(&data.country_path)
        .map_err(|_| COUNTRY_ERROR)?;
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
    let mut states = HashMap::<String, bool>::new();
    let mut calls = HashMap::<String, HashSet<String>>::new();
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
            *states.entry(state.clone()).or_default() |= qso.confirmed;
            calls
                .entry(qso.call.clone())
                .or_default()
                .insert(state.clone());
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
                            .is_some_and(|state| states.get(state) == Some(&false))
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
    let path = data.path.clone();
    let store = data.store.as_mut().ok_or(STORE_ERROR)?;
    store.merge_and_save(&path, qsos).map_err(|_| ADIF_ERROR)
}

#[cfg(test)]
mod extra_tests {
    use super::*;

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
