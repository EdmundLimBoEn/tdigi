use crate::{awards::AwardService, qrz};
use serde::Serialize;
use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tauri::{AppHandle, Emitter, Manager};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};
use zeroize::Zeroizing;

#[derive(Clone, Default)]
pub struct QrzService(Arc<Mutex<Runtime>>);

#[derive(Default)]
struct Runtime {
    last_attempt: Option<Instant>,
}

impl Runtime {
    fn begin_sync(&mut self, now: Instant) -> Result<(), &'static str> {
        if self.last_attempt.is_some_and(|last| {
            now.checked_duration_since(last)
                .is_none_or(|elapsed| elapsed < Duration::from_secs(60))
        }) {
            return Err("pending:qrz.rate_limited");
        }
        self.last_attempt = Some(now);
        Ok(())
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    has_key: bool,
    last_sync: Option<String>,
}

fn map_error(error: qrz::Error) -> &'static str {
    match error {
        qrz::Error::Network => "pending:qrz.network_error",
        qrz::Error::Authentication => "pending:qrz.auth_error",
        qrz::Error::Service => "pending:qrz.service_error",
        qrz::Error::Malformed => "pending:qrz.invalid_response",
        qrz::Error::Keychain => "pending:qrz.keychain_unavailable",
        qrz::Error::InvalidKey => "pending:qrz.invalid_key",
    }
}

fn cache_path(app: &AppHandle) -> Result<PathBuf, &'static str> {
    Ok(app
        .path()
        .app_data_dir()
        .map_err(|_| "pending:qrz.cache_error")?
        .join("qrz-last-sync"))
}

fn status(app: &AppHandle) -> Result<Status, &'static str> {
    let has_key = qrz::load_key().map_err(map_error)?.is_some();
    let last_sync = std::fs::read_to_string(cache_path(app)?)
        .ok()
        .filter(|value| value.len() < 64 && OffsetDateTime::parse(value, &Rfc3339).is_ok());
    Ok(Status { has_key, last_sync })
}

fn clear_cache(app: &AppHandle) -> Result<(), &'static str> {
    app.state::<AwardService>()
        .clear_qrz()
        .map_err(|_| "pending:qrz.cache_error")?;
    let _ = app.emit_to("main", "tdigi-awards-changed", ());
    match std::fs::remove_file(cache_path(app)?) {
        Ok(()) => (),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => (),
        Err(_) => return Err("pending:qrz.cache_error"),
    }
    Ok(())
}

pub(crate) fn records_to_qsos(
    records: Vec<qrz::Record>,
    parse: impl FnOnce(&str) -> Result<Vec<tdigi_core::adif::AdifRecord>, &'static str>,
) -> Result<Vec<tdigi_core::awards::Qso>, &'static str> {
    let input: String = records.iter().map(|record| record.adif.as_str()).collect();
    let parsed = parse(&input).map_err(|_| "pending:qrz.invalid_response")?;
    if parsed.len() != records.len() {
        return Err("pending:qrz.invalid_response");
    }
    let mut qsos = Vec::with_capacity(records.len());
    for (record, parsed) in records.into_iter().zip(parsed) {
        if parsed.qrz_log_id != Some(record.logid) {
            return Err("pending:qrz.invalid_response");
        }
        let mut qso = parsed.qso;
        qso.confirmed = record.confirmed;
        qsos.push(qso);
    }
    Ok(qsos)
}

impl QrzService {
    fn lock(&self) -> Result<std::sync::MutexGuard<'_, Runtime>, &'static str> {
        self.0.try_lock().map_err(|_| "pending:qrz.busy")
    }

    pub fn status(&self, app: &AppHandle) -> Result<Status, &'static str> {
        let _guard = self.lock()?;
        status(app)
    }

    pub fn save(&self, app: &AppHandle, key: Zeroizing<String>) -> Result<Status, &'static str> {
        let _guard = self.lock()?;
        qrz::validate_key(&key).map_err(map_error)?;
        let previous = qrz::load_key().map_err(map_error)?;
        if previous.as_deref().map(|value| value.as_str()) != Some(key.as_str()) {
            clear_cache(app)?;
        }
        qrz::save_key(&key).map_err(map_error)?;
        status(app)
    }

    pub fn delete(&self, app: &AppHandle) -> Result<Status, &'static str> {
        let _guard = self.lock()?;
        qrz::load_key().map_err(map_error)?;
        clear_cache(app)?;
        qrz::delete_key().map_err(map_error)?;
        status(app)
    }

    pub fn sync(&self, app: &AppHandle) -> Result<Status, &'static str> {
        let mut guard = self.lock()?;
        let key = qrz::load_key()
            .map_err(map_error)?
            .ok_or("pending:qrz.no_key")?;
        guard.begin_sync(Instant::now())?;
        let mut client = qrz::Client::new().map_err(map_error)?;
        let records = client.fetch(&key).map_err(map_error)?;
        let awards = app.state::<AwardService>();
        {
            let mut data = awards.inner.lock().map_err(|_| "pending:qrz.cache_error")?;
            let qsos = records_to_qsos(records, |adif| {
                tdigi_core::adif::parse_records(adif, &data.countries)
                    .map_err(|_| "pending:qrz.invalid_response")
            })?;
            let path = data.path.clone();
            data.store
                .as_mut()
                .ok_or("pending:qrz.cache_error")?
                .replace_source_and_save(&path, "qrz", qsos)
                .map_err(|_| "pending:qrz.cache_error")?;
        }
        let _ = app.emit_to("main", "tdigi-awards-changed", ());
        let path = cache_path(app)?;
        let parent = path.parent().ok_or("pending:qrz.cache_error")?;
        std::fs::create_dir_all(parent).map_err(|_| "pending:qrz.cache_error")?;
        let mut file =
            tempfile::NamedTempFile::new_in(parent).map_err(|_| "pending:qrz.cache_error")?;
        use std::io::Write;
        let now = OffsetDateTime::now_utc()
            .format(&Rfc3339)
            .map_err(|_| "pending:qrz.cache_error")?;
        file.write_all(now.as_bytes())
            .map_err(|_| "pending:qrz.cache_error")?;
        file.persist(path).map_err(|_| "pending:qrz.cache_error")?;
        status(app)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cooldown_rejects_rapid_and_backward_attempts_without_extending_the_window() {
        let start = Instant::now();
        let mut runtime = Runtime::default();
        assert!(runtime.begin_sync(start).is_ok());
        assert!(runtime.begin_sync(start + Duration::from_secs(59)).is_err());
        assert!(runtime.begin_sync(start - Duration::from_secs(1)).is_err());
        assert!(runtime.begin_sync(start + Duration::from_secs(60)).is_ok());
        let mut last_accepted = start + Duration::from_secs(60);
        let mut seed = 12345_u64;
        for step in 61..10_061 {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            let now = start + Duration::from_secs(step + seed % 3);
            if runtime.begin_sync(now).is_ok() {
                assert!(now.duration_since(last_accepted) >= Duration::from_secs(60));
                last_accepted = now;
            }
        }
    }
}
