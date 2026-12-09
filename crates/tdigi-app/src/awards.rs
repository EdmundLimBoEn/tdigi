use serde::{Deserialize, Serialize};
use std::{fs, io::Write, path::PathBuf, sync::Mutex};
use tdigi_core::{
    adif,
    awards::{AwardStatus, AwardStore, Qso},
    dxcc::{CountryFile, Entity},
};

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
        let countries = fs::read(&country_path)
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
        let mut data = self.inner.lock().map_err(|_| "pending:dxcc.store_error")?;
        let path = data.path.clone();
        data.store
            .as_mut()
            .ok_or("pending:dxcc.store_error")?
            .replace_source_and_save(&path, "qrz", qsos)
            .map_err(|_| "pending:dxcc.store_error")
    }

    #[allow(dead_code)]
    pub fn parse_records(&self, input: &str) -> Result<Vec<adif::AdifRecord>, &'static str> {
        let data = self.inner.lock().map_err(|_| "pending:dxcc.store_error")?;
        adif::parse_records(input, &data.countries).map_err(|_| "pending:dxcc.import_error")
    }
}

#[tauri::command]
pub fn import_country_files(
    service: tauri::State<'_, AwardService>,
    dat: String,
    csv: String,
) -> Result<(), &'static str> {
    if dat.len() > 5_000_000 || csv.len() > 5_000_000 {
        return Err("pending:dxcc.country_error");
    }
    let countries =
        CountryFile::parse_with_csv(&dat, &csv).map_err(|_| "pending:dxcc.country_error")?;
    if countries.entity_count() < 300 {
        return Err("pending:dxcc.country_error");
    }
    let mut data = service
        .inner
        .lock()
        .map_err(|_| "pending:dxcc.store_error")?;
    let parent = data
        .country_path
        .parent()
        .ok_or("pending:dxcc.country_error")?;
    fs::create_dir_all(parent).map_err(|_| "pending:dxcc.country_error")?;
    let mut file =
        tempfile::NamedTempFile::new_in(parent).map_err(|_| "pending:dxcc.country_error")?;
    serde_json::to_writer(&mut file, &CountryFiles { dat, csv })
        .map_err(|_| "pending:dxcc.country_error")?;
    file.flush()
        .and_then(|_| file.as_file().sync_all())
        .map_err(|_| "pending:dxcc.country_error")?;
    file.persist(&data.country_path)
        .map_err(|_| "pending:dxcc.country_error")?;
    data.countries = countries;
    Ok(())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AwardQuery {
    call: String,
    band: String,
    mode: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AwardMatch {
    entity: Option<Entity>,
    status: Option<AwardStatus>,
}

#[tauri::command]
pub fn lookup_awards(
    service: tauri::State<'_, AwardService>,
    queries: Vec<AwardQuery>,
) -> Result<Vec<AwardMatch>, &'static str> {
    if queries.len() > 500 {
        return Err("pending:dxcc.too_many_queries");
    }
    let data = service
        .inner
        .lock()
        .map_err(|_| "pending:dxcc.store_error")?;
    let store = data.store.as_ref().ok_or("pending:dxcc.store_error")?;
    let index = store.index();
    Ok(queries
        .into_iter()
        .map(|query| {
            let entity = data.countries.lookup(&query.call);
            let status = entity
                .as_ref()
                .and_then(|e| e.dxcc_code)
                .filter(|_| store.is_initialized() && !query.band.is_empty())
                .map(|code| index.status(code, &query.band, &query.mode));
            AwardMatch { entity, status }
        })
        .collect())
}

#[tauri::command]
pub fn import_adif(
    service: tauri::State<'_, AwardService>,
    input: String,
) -> Result<usize, &'static str> {
    let mut data = service
        .inner
        .lock()
        .map_err(|_| "pending:dxcc.store_error")?;
    let qsos = adif::parse(&input, &data.countries).map_err(|_| "pending:dxcc.import_error")?;
    if qsos.is_empty() {
        return Err("pending:dxcc.empty_import");
    }
    let path = data.path.clone();
    let store = data.store.as_mut().ok_or("pending:dxcc.store_error")?;
    store
        .merge_and_save(&path, qsos)
        .map_err(|_| "pending:dxcc.import_error")
}
