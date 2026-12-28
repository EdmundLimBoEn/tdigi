use crate::{awards::AwardService, qrz};
use serde::Serialize;
use std::{
    fs,
    io::Write,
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
    update_cache(
        &app.state::<AwardService>(),
        &cache_path(app)?,
        CacheChange::Clear,
        || {
            let _ = app.emit_to("main", "tdigi-awards-changed", ());
        },
    )
    .map(|_| ())
}

enum CacheChange {
    Clear,
    Sync(Vec<qrz::Record>),
}

fn check_timestamp_path(path: &Path) -> Result<(), &'static str> {
    match std::fs::metadata(path) {
        Ok(meta) if meta.is_file() && !(cfg!(windows) && meta.permissions().readonly()) => Ok(()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        _ => Err(CACHE_ERROR),
    }
}

fn update_cache(
    awards: &AwardService,
    timestamp: &Path,
    change: CacheChange,
    notify: impl FnOnce(),
) -> Result<Option<String>, &'static str> {
    // The destination can change during a fetch. Check before changing the logbook.
    check_timestamp_path(timestamp)?;
    let CacheChange::Sync(records) = change else {
        awards.clear_qrz().map_err(|_| CACHE_ERROR)?;
        let result = match std::fs::remove_file(timestamp) {
            Ok(()) => Ok(()),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(_) => Err(CACHE_ERROR),
        };
        notify();
        return result.map(|_| None);
    };

    let parent = timestamp.parent().ok_or(CACHE_ERROR)?;
    std::fs::create_dir_all(parent).map_err(|_| CACHE_ERROR)?;
    let mut file = tempfile::NamedTempFile::new_in(parent).map_err(|_| CACHE_ERROR)?;
    let now = OffsetDateTime::now_utc()
        .format(&Rfc3339)
        .map_err(|_| CACHE_ERROR)?;
    file.write_all(now.as_bytes()).map_err(|_| CACHE_ERROR)?;
    file.as_file().sync_all().map_err(|_| CACHE_ERROR)?;
    {
        let mut data = awards.inner.lock().map_err(|_| CACHE_ERROR)?;
        let qsos = records_to_qsos(records, |adif| {
            tdigi_core::adif::parse_records(adif, &data.countries).map_err(|_| INVALID_RESPONSE)
        })?;
        check_timestamp_path(timestamp)?;
        data.replace_qrz(qsos)
            .map_err(|err| crate::awards::contact_error(err, CACHE_ERROR))?;
    }
    let result = file
        .persist(timestamp)
        .map(|_| Some(now))
        .map_err(|_| CACHE_ERROR);
    notify();
    result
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
        let Some(mut qso) = parsed.into_contact() else {
            continue;
        };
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
        check_timestamp_path(&path)?;
        let records = writer
            .runtime
            .fetch_current(qrz::load_key, |key| qrz::Client::new()?.fetch(key))?;
        let last_sync = update_cache(
            &app.state::<AwardService>(),
            &path,
            CacheChange::Sync(records),
            || {
                let _ = app.emit_to("main", "tdigi-awards-changed", ());
            },
        )?;
        Ok(Status {
            has_key: true,
            last_sync,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn saved_contacts(dir: &Path) -> (AwardService, PathBuf) {
        let log = dir.join("awards.json");
        let mut store = tdigi_core::awards::AwardStore::default();
        let contact = tdigi_core::awards::Qso {
            call: "W1AW".into(),
            date: "20261209".into(),
            time: "1234".into(),
            band: "20M".into(),
            mode: "FT8".into(),
            dxcc: Some(291),
            confirmed: false,
            state: None,
            cq_zone: None,
            grid: None,
        };
        store.merge([contact.clone()]).unwrap();
        store
            .replace_source_and_save(
                &log,
                "qrz",
                [tdigi_core::awards::Qso {
                    confirmed: true,
                    ..contact
                }],
            )
            .unwrap();
        (AwardService::open(log.clone()), log)
    }

    #[test]
    fn bad_timestamp_path_preserves_contacts_on_clear() {
        preserves_contacts(CacheChange::Clear);
    }

    #[test]
    fn bad_timestamp_path_preserves_contacts_on_sync() {
        preserves_contacts(CacheChange::Sync(Vec::new()));
    }

    fn preserves_contacts(change: CacheChange) {
        let dir = tempfile::tempdir().unwrap();
        let (awards, log) = saved_contacts(dir.path());
        let original = std::fs::read_to_string(&log).unwrap();
        let stamp = dir.path().join("qrz-last-sync");
        std::fs::create_dir(&stamp).unwrap();
        let marker = stamp.join("untouched");
        std::fs::write(&marker, b"saved").unwrap();

        let mut published = false;
        assert_eq!(
            update_cache(&awards, &stamp, change, || published = true),
            Err(CACHE_ERROR)
        );
        assert_eq!(std::fs::read_to_string(&log).unwrap(), original);
        assert_eq!(std::fs::read(&marker).unwrap(), b"saved");
        assert!(!published);
        let store = tdigi_core::awards::AwardStore::load(&log).unwrap();
        assert!(store.status(291, "20m", "FT8").band_mode_confirmed);
    }

    #[test]
    fn timestamp_changes_only_after_a_successful_award_update() {
        use tdigi_core::awards::AwardStore;
        let dir = tempfile::tempdir().unwrap();
        let (awards, log) = saved_contacts(dir.path());
        let stamp = dir.path().join("qrz-last-sync");
        std::fs::write(&stamp, "2026-12-01T00:00:00Z").unwrap();
        let mut published = 0;
        update_cache(&awards, &stamp, CacheChange::Clear, || {
            assert!(!stamp.try_exists().unwrap());
            published += 1;
        })
        .unwrap();
        let manual = AwardStore::load(&log).unwrap();
        let status = manual.status(291, "20m", "FT8");
        assert!(status.band_mode_worked && !status.band_mode_confirmed);
        assert!(!stamp.exists());
        let record = qrz::Record {
            logid: 7,
            adif: "<CALL:4>W1AW<QSO_DATE:8>20261209<TIME_ON:4>1234<BAND:3>20m<MODE:3>FT8<DXCC:3>291<APP_QRZLOG_LOGID:1>7<EOR>".into(),
            confirmed: true,
        };
        let saved = update_cache(&awards, &stamp, CacheChange::Sync(vec![record]), || {
            let value = std::fs::read_to_string(&stamp).unwrap();
            assert!(OffsetDateTime::parse(&value, &Rfc3339).is_ok());
            published += 1;
        })
        .unwrap();
        assert!(
            AwardStore::load(&log)
                .unwrap()
                .status(291, "20m", "FT8")
                .band_mode_confirmed
        );
        let value = std::fs::read_to_string(&stamp).unwrap();
        assert!(OffsetDateTime::parse(&value, &Rfc3339).is_ok());
        assert_eq!(saved.as_deref(), Some(value.as_str()));

        std::fs::remove_file(&log).unwrap();
        std::fs::create_dir(&log).unwrap();
        for change in [CacheChange::Clear, CacheChange::Sync(Vec::new())] {
            assert_eq!(
                update_cache(&awards, &stamp, change, || published += 1),
                Err(CACHE_ERROR)
            );
            assert_eq!(std::fs::read_to_string(&stamp).unwrap(), value);
        }
        assert_eq!(published, 2);
    }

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
