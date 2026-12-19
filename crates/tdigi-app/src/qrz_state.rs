use crate::{awards::AwardService, qrz};
use serde::Serialize;
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tauri::{AppHandle, Emitter, Manager};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};
use zeroize::Zeroizing;

const INVALID_RESPONSE: &str = "Unexpected QRZ response. Try again later.";
const CACHE_ERROR: &str = "QRZ cache unavailable. Check storage permissions.";
const BUSY: &str = "Sync in progress. Try again shortly.";
const KEY_CHANGED: &str = "QRZ key changed during sync. Check the key and sync again.";

#[derive(Clone, Default)]
pub struct QrzService(Arc<Mutex<Runtime>>);

#[derive(Default)]
struct Runtime {
    last_attempt: Option<Instant>,
}

struct QrzWriter<'a> {
    runtime: std::sync::MutexGuard<'a, Runtime>,
    file: fs::File,
}

impl Drop for QrzWriter<'_> {
    fn drop(&mut self) {
        // A decoder that forked during the fetch can still hold a duplicate descriptor.
        let _ = self.file.unlock();
    }
}

impl Runtime {
    fn fetch_current(
        &mut self,
        load_key: impl Fn() -> Result<Option<Zeroizing<String>>, qrz::Error>,
        fetch: impl FnOnce(&str) -> Result<Vec<qrz::Record>, qrz::Error>,
    ) -> Result<Vec<qrz::Record>, &'static str> {
        let key = load_key()
            .map_err(map_error)?
            .ok_or("No key saved. Enter a QRZ API key.")?;
        self.begin_sync(Instant::now())?;
        let records = fetch(&key).map_err(map_error)?;
        // Keychain changes outside this profile do not take the QRZ lock.
        if load_key().map_err(map_error)?.as_deref() != Some(&*key) {
            return Err(KEY_CHANGED);
        }
        Ok(records)
    }

    fn begin_sync(&mut self, now: Instant) -> Result<(), &'static str> {
        if self.last_attempt.is_some_and(|last| {
            now.checked_duration_since(last)
                .is_none_or(|elapsed| elapsed < Duration::from_secs(60))
        }) {
            return Err("QRZ request limit reached. Try again later.");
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
        qrz::Error::Network => "QRZ connection failed. Check your network.",
        qrz::Error::Authentication => "QRZ denied access. Check your API key.",
        qrz::Error::Service => "QRZ service error. Try again later.",
        qrz::Error::Malformed => INVALID_RESPONSE,
        qrz::Error::Keychain => "Keychain unavailable. Unlock it and try again.",
        qrz::Error::InvalidKey => "Invalid QRZ key. Check the key and try again.",
    }
}

fn cache_path(app: &AppHandle) -> Result<PathBuf, &'static str> {
    Ok(app
        .path()
        .app_data_dir()
        .map_err(|_| CACHE_ERROR)?
        .join("qrz-last-sync"))
}

pub(crate) fn read_last_sync(path: &std::path::Path) -> Option<String> {
    use std::io::Read;
    const LIMIT: usize = 64;
    let mut value = String::new();
    tdigi_core::regular_file::reader(path)
        .ok()?
        .take(LIMIT as u64)
        .read_to_string(&mut value)
        .ok()?;
    (value.len() < LIMIT && OffsetDateTime::parse(&value, &Rfc3339).is_ok()).then_some(value)
}

fn status(app: &AppHandle) -> Result<Status, &'static str> {
    let has_key = qrz::load_key().map_err(map_error)?.is_some();
    let last_sync = read_last_sync(&cache_path(app)?);
    Ok(Status { has_key, last_sync })
}

fn clear_cache(app: &AppHandle) -> Result<(), &'static str> {
    app.state::<AwardService>()
        .clear_qrz()
        .map_err(|_| CACHE_ERROR)?;
    let _ = app.emit_to("main", "tdigi-awards-changed", ());
    match std::fs::remove_file(cache_path(app)?) {
        Ok(()) => (),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => (),
        Err(_) => return Err(CACHE_ERROR),
    }
    Ok(())
}

pub(crate) fn records_to_qsos(
    records: Vec<qrz::Record>,
    parse: impl FnOnce(&str) -> Result<Vec<tdigi_core::adif::AdifRecord>, &'static str>,
) -> Result<Vec<tdigi_core::awards::Qso>, &'static str> {
    let input: String = records.iter().map(|record| record.adif.as_str()).collect();
    let parsed = parse(&input).map_err(|_| INVALID_RESPONSE)?;
    if parsed.len() != records.len() {
        return Err(INVALID_RESPONSE);
    }
    let mut qsos = Vec::with_capacity(records.len());
    for (record, parsed) in records.into_iter().zip(parsed) {
        if parsed.qrz_log_id != Some(record.logid) {
            return Err(INVALID_RESPONSE);
        }
        let mut qso = parsed.qso;
        qso.confirmed = record.confirmed;
        qsos.push(qso);
    }
    Ok(qsos)
}

impl QrzService {
    fn lock(&self) -> Result<std::sync::MutexGuard<'_, Runtime>, &'static str> {
        self.0.try_lock().map_err(|_| BUSY)
    }

    fn writer(&self, timestamp: &Path) -> Result<QrzWriter<'_>, &'static str> {
        let runtime = self.lock()?;
        let dir = timestamp.parent().ok_or(CACHE_ERROR)?;
        fs::create_dir_all(dir).map_err(|_| CACHE_ERROR)?;
        // The timestamp and awards cache are replaced independently. Keep the
        // whole operation exclusive without blocking ADIF imports during a fetch.
        let file = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(dir.join("qrz.lock"))
            .map_err(|_| CACHE_ERROR)?;
        file.try_lock().map_err(|error| match error {
            fs::TryLockError::WouldBlock => BUSY,
            fs::TryLockError::Error(_) => CACHE_ERROR,
        })?;
        Ok(QrzWriter { runtime, file })
    }

    pub fn status(&self, app: &AppHandle) -> Result<Status, &'static str> {
        let _guard = self.lock()?;
        status(app)
    }

    pub fn save(&self, app: &AppHandle, key: Zeroizing<String>) -> Result<Status, &'static str> {
        qrz::validate_key(&key).map_err(map_error)?;
        let _writer = self.writer(&cache_path(app)?)?;
        let previous = qrz::load_key().map_err(map_error)?;
        if previous.as_deref().map(|value| value.as_str()) != Some(key.as_str()) {
            clear_cache(app)?;
        }
        qrz::save_key(&key).map_err(map_error)?;
        status(app)
    }

    pub fn delete(&self, app: &AppHandle) -> Result<Status, &'static str> {
        let _writer = self.writer(&cache_path(app)?)?;
        qrz::load_key().map_err(map_error)?;
        clear_cache(app)?;
        qrz::delete_key().map_err(map_error)?;
        status(app)
    }

    pub fn sync(&self, app: &AppHandle) -> Result<Status, &'static str> {
        let path = cache_path(app)?;
        let mut writer = self.writer(&path)?;
        let records = writer
            .runtime
            .fetch_current(qrz::load_key, |key| qrz::Client::new()?.fetch(key))?;
        let awards = app.state::<AwardService>();
        {
            let mut data = awards.inner.lock().map_err(|_| CACHE_ERROR)?;
            let qsos = records_to_qsos(records, |adif| {
                tdigi_core::adif::parse_records(adif, &data.countries).map_err(|_| INVALID_RESPONSE)
            })?;
            data.replace_qrz(qsos)
                .map_err(|err| crate::awards::contact_error(err, CACHE_ERROR))?;
        }
        let _ = app.emit_to("main", "tdigi-awards-changed", ());
        let parent = path.parent().ok_or(CACHE_ERROR)?;
        let mut file = tempfile::NamedTempFile::new_in(parent).map_err(|_| CACHE_ERROR)?;
        use std::io::Write;
        let now = OffsetDateTime::now_utc()
            .format(&Rfc3339)
            .map_err(|_| CACHE_ERROR)?;
        file.write_all(now.as_bytes()).map_err(|_| CACHE_ERROR)?;
        file.persist(path).map_err(|_| CACHE_ERROR)?;
        Ok(Status {
            has_key: true,
            last_sync: Some(now),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_change_during_a_fetch_discards_the_old_logbook() {
        use std::cell::Cell;

        for (after, expected) in [
            (Some("initial"), Ok(42)),
            (Some("replacement"), Err(KEY_CHANGED)),
            (None, Err(KEY_CHANGED)),
        ] {
            let current = Cell::new(Some("initial"));
            let result = Runtime::default().fetch_current(
                || Ok(current.get().map(|key| Zeroizing::new(key.to_owned()))),
                |key| {
                    assert_eq!(key, "initial");
                    current.set(after);
                    Ok(vec![qrz::Record {
                        logid: 42,
                        adif: String::new(),
                        confirmed: true,
                    }])
                },
            );
            assert_eq!(result.map(|records| records[0].logid), expected);
        }
    }

    #[test]
    fn another_instance_cannot_clear_the_timestamp_during_sync() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("profile/qrz-last-sync");
        let first = QrzService::default();
        let other = QrzService::default();
        let clear = || {
            let _writer = other.writer(&path)?;
            fs::remove_file(&path).map_err(|_| CACHE_ERROR)
        };
        let sync = first.writer(&path).unwrap();
        fs::write(&path, "2026-12-04T12:00:15Z").unwrap();
        assert_eq!(clear(), Err(BUSY));
        assert_eq!(fs::read_to_string(&path).unwrap(), "2026-12-04T12:00:15Z");
        drop(sync);
        clear().unwrap();
        assert!(!path.exists());
    }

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

    #[test]
    fn last_sync_accepts_only_a_complete_short_timestamp() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("qrz-last-sync");
        assert_eq!(read_last_sync(&path), None);
        assert_eq!(read_last_sync(dir.path()), None);
        for digits in [3, 42, 43, 44] {
            let stamp = format!("2026-12-20T03:40:00.{}Z", "7".repeat(digits));
            std::fs::write(&path, &stamp).unwrap();
            assert_eq!(read_last_sync(&path), (digits <= 42).then_some(stamp));
        }
        for bytes in [
            b"2026-12-20T03:40:00Z\n".as_slice(),
            b"2026-12-20T03",
            b"\xff",
        ] {
            std::fs::write(&path, bytes).unwrap();
            assert_eq!(read_last_sync(&path), None);
        }
    }
}
