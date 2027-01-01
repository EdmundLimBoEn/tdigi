use crate::controller::Controller;
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};
use tauri::async_runtime::{RwLock, Sender, channel, spawn, spawn_blocking};
use tdigi_core::{
    adif,
    awards::{AwardStatus, AwardStore, Qso, VuccIndex, VuccStatus},
    dxcc::{CountryFile, CountryFiles, Entity},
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
    pub inner: Arc<Mutex<AwardData>>,
    jobs: Sender<Box<dyn FnOnce() + Send>>,
    imports: Arc<RwLock<Admission>>,
    lookups: Arc<RwLock<Admission>>,
}

#[derive(Default)]
struct Admission {
    closed: bool,
}

pub struct AwardData {
    pub countries: Arc<CountryFile>,
    store: Option<AwardStore>,
    revision: u64,
    index: std::sync::OnceLock<tdigi_core::awards::AwardIndex>,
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
        self.index.take();
        self.revision += 1;
        self.store = Some(latest);
        Ok(result)
    }

    #[cfg(feature = "audio-output")]
    pub fn grind_history(&self) -> tdigi_core::Result<tdigi_core::grind::History> {
        let mut history = tdigi_core::grind::History::default();
        for qso in self.store.as_ref().ok_or(STORE_ERROR)?.qsos() {
            history.import(qso);
        }
        Ok(history)
    }

    #[cfg(feature = "audio-output")]
    pub fn log_local(
        &mut self,
        qso: &tdigi_core::wsjt_udp::logged::LoggedQso,
    ) -> tdigi_core::Result<()> {
        qso.validate()?;
        self.merge_adif(adif::parse(
            &qso.adif(env!("CARGO_PKG_VERSION")),
            &self.countries,
        )?)?;
        Ok(())
    }

    fn merge_adif(&mut self, qsos: Vec<Qso>) -> tdigi_core::Result<usize> {
        self.update_store(|store, path| store.merge_and_save(path, qsos))
    }

    /// Replace QRZ data after all pages and confirmations have been fetched.
    pub fn replace_qrz(&mut self, qsos: Vec<Qso>) -> tdigi_core::Result<usize> {
        self.update_store(|store, path| store.replace_source_and_save(path, "qrz", qsos))
    }
}

impl AwardService {
    pub fn open_for_controller(path: PathBuf, controller: &Controller) -> Self {
        let service = Self::open(path);
        let countries = service.inner.lock().unwrap().countries.clone();
        controller.set_countries(countries);
        service
    }

    pub fn open(path: PathBuf) -> Self {
        let store = AwardStore::load(&path).ok();
        let country_path = path.with_file_name("cty.json");
        let countries = CountryFile::saved_or_bundled(&country_path);
        // Queue accepted imports before yielding. Closing the invoking WebView
        // cannot cancel a save waiting behind another command.
        let (jobs, mut work) = channel::<Box<dyn FnOnce() + Send>>(4);
        spawn(async move {
            while let Some(job) = work.recv().await {
                let _ = spawn_blocking(job).await;
            }
        });
        Self {
            inner: Arc::new(Mutex::new(AwardData {
                countries: Arc::new(countries),
                store,
                path,
                country_path,
                revision: 0,
                index: Default::default(),
            })),
            jobs,
            // Leave room for both import buttons even during a burst of lookups.
            imports: Arc::new(RwLock::with_max_readers(Admission::default(), 2)),
            lookups: Arc::new(RwLock::with_max_readers(Admission::default(), 2)),
        }
    }

    pub async fn finish_imports(&self) {
        // The write lock waits for accepted saves, including detached blocking work.
        self.imports.write().await.closed = true;
    }

    async fn run<T: Send + 'static>(
        &self,
        slots: &Arc<RwLock<Admission>>,
        error: &'static str,
        work: impl FnOnce(&Mutex<AwardData>) -> Result<T, &'static str> + Send + 'static,
    ) -> Result<T, &'static str> {
        let slot = slots.clone().try_read_owned().map_err(|_| error)?;
        if slot.closed {
            return Err(error);
        }
        let inner = self.inner.clone();
        let (reply, mut response) = channel(1);
        self.jobs
            .try_send(Box::new(move || {
                let result = work(&inner);
                drop(slot);
                let _ = reply.try_send(result);
            }))
            .map_err(|_| error)?;
        response.recv().await.ok_or(error)?
    }

    pub(crate) async fn import_countries(
        &self,
        controller: Controller,
        dat: String,
        csv: String,
    ) -> Result<(), &'static str> {
        if dat.len() > 5_000_000 || csv.len() > 5_000_000 {
            return Err(COUNTRY_ERROR);
        }
        self.run(&self.imports, COUNTRY_ERROR, move |inner| {
            save_countries(inner, &controller, dat, csv)
        })
        .await
    }

    async fn lookup(&self, queries: Vec<AwardQuery>) -> Result<Vec<AwardMatch>, &'static str> {
        if queries.len() > 500 {
            return Err("Too many lookups. Request fewer contacts.");
        }
        self.run(&self.lookups, STORE_ERROR, move |inner| {
            lookup_matches(inner, queries)
        })
        .await
    }

    async fn import_adif(&self, input: String) -> Result<usize, &'static str> {
        self.run(&self.imports, ADIF_ERROR, move |inner| {
            save_adif(inner, &input)
        })
        .await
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
pub async fn import_country_files(
    service: tauri::State<'_, AwardService>,
    controller: tauri::State<'_, Controller>,
    dat: String,
    csv: String,
) -> Result<(), &'static str> {
    service
        .import_countries(controller.inner().clone(), dat, csv)
        .await
}

fn save_countries(
    inner: &Mutex<AwardData>,
    controller: &Controller,
    dat: String,
    csv: String,
) -> Result<(), &'static str> {
    let files = CountryFiles { dat, csv };
    let countries =
        CountryFile::parse_big_cty(&files.dat, &files.csv).map_err(|_| COUNTRY_ERROR)?;
    let mut data = inner.lock().map_err(|_| STORE_ERROR)?;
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
    data.revision += 1;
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

fn extra_awards(
    store: &AwardStore,
    queries: &[AwardQuery],
    countries: &CountryFile,
) -> Vec<AwardExtras> {
    let mut zones = HashMap::<u8, bool>::new();
    let mut vucc = VuccIndex::default();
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
        vucc.record(qso);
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
            let zone = countries.lookup(&query.call).map(|entity| entity.cq_zone);
            let waz_possible = !missing_zone && zone.is_some_and(|zone| !zones.contains_key(&zone));
            let waz_unconfirmed_possible =
                !missing_zone && zone.is_some_and(|zone| zones.get(&zone) == Some(&false));
            let progress = vucc.status(&query.band, query.grid.as_deref());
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
                vucc_grid_needed: progress == Some(VuccStatus::New),
                vucc_grid_unconfirmed: progress == Some(VuccStatus::Unconfirmed),
                was_unconfirmed_possible,
            }
        })
        .collect()
}

#[tauri::command]
pub async fn get_spots(
    controller: tauri::State<'_, Controller>,
    service: tauri::State<'_, AwardService>,
    since: Option<[u64; 3]>,
) -> Result<Option<serde_json::Value>, &'static str> {
    let (feed, grid, config_revision) = controller.spots();
    {
        let state = feed.lock().map_err(|_| STORE_ERROR)?;
        if state.status.is_empty() || state.status == "Off" {
            let revision = [state.revision, 0, 0];
            return Ok((since != Some(revision))
                .then(|| serde_json::json!({"revision":revision,"status":"Off","spots":[]})));
        }
    }
    service
        .run(&service.lookups, STORE_ERROR, move |inner| {
            let data = inner.lock().map_err(|_| STORE_ERROR)?;
            let state = feed.lock().map_err(|_| STORE_ERROR)?;
            let revision = [state.revision, data.revision, config_revision];
            if since == Some(revision) {
                return Ok(None);
            }
            let spots = state
                .recent
                .iter()
                .map(|spot| {
                    let index = data
                        .store
                        .as_ref()
                        .map(|store| data.index.get_or_init(|| store.index()));
                    spot.report(&data.countries, index, &grid)
                })
                .collect::<Vec<_>>();
            Ok(Some(serde_json::json!({
                "revision":revision, "status": state.status, "error":state.error, "spots":spots,
            })))
        })
        .await
}

#[tauri::command]
pub async fn lookup_awards(
    service: tauri::State<'_, AwardService>,
    queries: Vec<AwardQuery>,
) -> Result<Vec<AwardMatch>, &'static str> {
    service.lookup(queries).await
}

fn lookup_matches(
    inner: &Mutex<AwardData>,
    queries: Vec<AwardQuery>,
) -> Result<Vec<AwardMatch>, &'static str> {
    let data = inner.lock().map_err(|_| STORE_ERROR)?;
    let store = data.store.as_ref().ok_or(STORE_ERROR)?;
    let index = data.index.get_or_init(|| store.index());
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
pub async fn import_adif(
    service: tauri::State<'_, AwardService>,
    input: String,
) -> Result<usize, &'static str> {
    service.import_adif(input).await
}

fn save_adif(inner: &Mutex<AwardData>, input: &str) -> Result<usize, &'static str> {
    let mut data = inner.lock().map_err(|_| STORE_ERROR)?;
    let qsos = adif::parse(input, &data.countries).map_err(|_| ADIF_ERROR)?;
    if qsos.is_empty() {
        return Err("No contacts found. Check the ADIF file.");
    }
    data.merge_adif(qsos)
        .map_err(|err| contact_error(err, ADIF_ERROR))
}

#[cfg(test)]
mod command_tests {
    use super::*;
    use std::{
        pin::pin,
        sync::mpsc,
        task::{Context, Poll, Waker},
        thread,
        time::Duration,
    };
    use tauri::async_runtime::block_on;

    const CONTACT: &str = "<CALL:5>T300A<QSO_DATE:8>20261209<TIME_ON:4>1200<BAND:2>6m<MODE:3>FT8<QSL_RCVD:1>Y<GRIDSQUARE:4>FN31<EOR>";

    fn query(call: &str) -> AwardQuery {
        AwardQuery {
            call: call.into(),
            band: "6M".into(),
            mode: "ft8".into(),
            grid: Some("FN32".into()),
        }
    }

    #[test]
    fn contended_commands_yield_and_preserve_import_order_and_results() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("awards.json");
        let service = AwardService::open(path.clone());
        let dat = (1..=300)
            .map(|n| format!("Test {n}:5:8:NA:0:0:0:T{n}:\nT{n};\n"))
            .collect();
        let csv = (1..=300).map(|n| format!("T{n},Test,{n}\n")).collect();
        let queries = || vec![query("T299A"), query("T300A")];

        // Simulate QRZ holding the logbook. The timeout bounds a regression that blocks poll.
        let inner = service.inner.clone();
        let (locked, ready) = mpsc::channel();
        let (release, wait) = mpsc::channel();
        let qrz = thread::spawn(move || {
            let _guard = inner.lock().unwrap();
            locked.send(()).unwrap();
            wait.recv_timeout(Duration::from_secs(10)).unwrap();
        });
        ready.recv().unwrap();
        let mut cx = Context::from_waker(Waker::noop());
        let mut countries = pin!(service.import_countries(Controller::default(), dat, csv));
        let mut adif = pin!(service.import_adif(CONTACT.into()));
        let mut lookup = pin!(service.lookup(queries()));
        let mut next = pin!(service.lookup(queries()));
        assert!(countries.as_mut().poll(&mut cx).is_pending());
        assert!(adif.as_mut().poll(&mut cx).is_pending());
        assert!(lookup.as_mut().poll(&mut cx).is_pending());
        assert!(next.as_mut().poll(&mut cx).is_pending());
        assert_eq!(
            pin!(service.import_adif(CONTACT.into())).poll(&mut cx),
            Poll::Ready(Err(ADIF_ERROR))
        );
        assert!(matches!(
            pin!(service.lookup(queries())).poll(&mut cx),
            Poll::Ready(Err(STORE_ERROR))
        ));
        let mut shutdown = pin!(service.finish_imports());
        assert!(shutdown.as_mut().poll(&mut cx).is_pending());
        release.send(()).unwrap();
        qrz.join().unwrap();

        block_on(countries).unwrap();
        assert_eq!(block_on(adif), Ok(1));
        block_on(shutdown);
        let late = CONTACT.replace("T300A", "T299A");
        assert_eq!(block_on(service.import_adif(late)), Err(ADIF_ERROR));
        let reopened = AwardService::open(path);
        for matches in [
            block_on(lookup),
            block_on(next),
            block_on(reopened.lookup(queries())),
        ] {
            let matches = matches.unwrap();
            assert_eq!(matches.len(), 2);
            assert!(!matches[0].status.unwrap().entity_worked);
            let entity = matches[1].entity.as_ref().unwrap();
            assert_eq!(
                (entity.name.as_str(), entity.dxcc_code),
                ("Test 300", Some(300))
            );
            assert!(matches[1].status.unwrap().band_mode_confirmed);
            assert!(matches[1].extras.vucc_grid_needed);
        }
    }

    #[test]
    fn close_commits_an_accepted_save_even_if_the_queued_caller_is_gone() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("awards.json");
        let service = AwardService::open(path.clone());
        let held = service.inner.lock().unwrap();
        let mut cx = Context::from_waker(Waker::noop());
        let adif = CONTACT.replace("<CALL:5>T300A", "<CALL:4>W1AW<DXCC:3>291");
        let mut first = pin!(service.import_adif(adif.clone()));
        assert!(first.as_mut().poll(&mut cx).is_pending());
        {
            let mut queued = pin!(service.import_adif(adif.replace("6m", "2m")));
            assert!(queued.as_mut().poll(&mut cx).is_pending());
        }
        // Dropping the queued caller must not free its import slot.
        assert_eq!(
            pin!(service.import_adif(adif)).poll(&mut cx),
            Poll::Ready(Err(ADIF_ERROR))
        );
        let mut shutdown = pin!(service.finish_imports());
        assert!(shutdown.as_mut().poll(&mut cx).is_pending());
        drop(held);
        assert_eq!(block_on(first), Ok(1));
        block_on(shutdown);
        let disk = AwardStore::load(&path).unwrap();
        assert!(disk.status(291, "6M", "FT8").band_mode_confirmed);
        assert!(disk.status(291, "2M", "FT8").band_mode_confirmed);
    }

    #[test]
    fn closing_waits_for_an_import_after_its_caller_disconnects() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("awards.json");
        let service = AwardService::open(path.clone());
        let held = service.inner.lock().unwrap();
        let mut cx = Context::from_waker(Waker::noop());
        {
            let adif = CONTACT.replace("<CALL:5>T300A", "<CALL:4>W1AW<DXCC:3>291");
            let mut import = pin!(service.import_adif(adif));
            assert!(import.as_mut().poll(&mut cx).is_pending());
        }
        let mut shutdown = pin!(service.finish_imports());
        assert!(shutdown.as_mut().poll(&mut cx).is_pending());
        // A different window can have written a newer logbook by the time
        // the detached save gets its turn.
        let other = AwardService::open(path.clone());
        let contact = CONTACT.replace("<CALL:5>T300A", "<CALL:5>9V1AA<DXCC:3>381");
        assert_eq!(block_on(other.import_adif(contact)), Ok(1));
        drop(held);
        block_on(shutdown);
        let disk = AwardStore::load(&path).unwrap();
        assert!(disk.status(291, "6M", "FT8").band_mode_confirmed);
        assert!(disk.status(381, "6M", "FT8").band_mode_confirmed);
    }

    #[test]
    fn validation_and_failed_saves_keep_private_data_out_of_errors() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("private.json");
        let service = AwardService::open(path.clone());
        let too_many = (0..501).map(|_| query("T300A")).collect();
        assert_eq!(
            block_on(service.lookup(too_many)).err(),
            Some("Too many lookups. Request fewer contacts.")
        );
        assert_eq!(
            block_on(service.import_adif(String::new())),
            Err("No contacts found. Check the ADIF file.")
        );
        assert_eq!(
            block_on(service.import_adif("<CALL:5>T300A".into())),
            Err(ADIF_ERROR)
        );
        assert_eq!(
            block_on(service.import_countries(
                Controller::default(),
                "Test:5:8:NA:0:0:0:T:\nT;".into(),
                "T,Test,1".into()
            )),
            Err(COUNTRY_ERROR)
        );
        fs::create_dir(path).unwrap();
        assert_eq!(
            block_on(service.import_adif(CONTACT.into())),
            Err(ADIF_ERROR)
        );
        assert!(
            block_on(service.lookup(vec![query("9V1AA")])).unwrap()[0]
                .status
                .is_none()
        );
    }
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
            let service = AwardService::open(path);
            let data = service.inner.lock().unwrap();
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
