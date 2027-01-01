//! One recording per application, shared by all active receiver pipelines.
use crate::{
    Decode, Result,
    config::{Config, Slice},
    dx_info,
    dxcc::CountryFile,
    reporter::ParsedMessage,
    session::ReceiveRecord,
    slice::{AUDIO_RATE_HZ, AudioBlock},
    source::{IqBlock, SourceInfo},
};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, btree_map::Entry},
    fs::{self, File},
    io::{self, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::{
        Arc, RwLock,
        atomic::{AtomicU64, Ordering::Relaxed},
        mpsc::{self, RecvTimeoutError, SyncSender},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use time::{OffsetDateTime, format_description::well_known::Rfc3339, macros::format_description};

enum WriteItem {
    Decode(Box<ReceiveRecord>),
    Audio(String, OffsetDateTime, i64, Vec<f32>),
    Iq(String, SourceInfo, Arc<IqBlock>),
}
struct Tap {
    tx: SyncSender<WriteItem>,
    raw: bool,
    dropped: Arc<AtomicU64>,
}
static TAP: RwLock<Option<Tap>> = RwLock::new(None);

fn offer(raw: bool, make: impl FnOnce() -> WriteItem) {
    if let Ok(guard) = TAP.try_read()
        && let Some(tap) = guard.as_ref()
        && (!raw || tap.raw)
        && tap.tx.try_send(make()).is_err()
    {
        tap.dropped.fetch_add(1, Relaxed);
    }
}
pub(crate) fn decode(record: &ReceiveRecord) {
    offer(false, || WriteItem::Decode(Box::new(record.clone())))
}
pub(crate) fn digital(record: &Decode) {
    offer(false, || {
        WriteItem::Decode(Box::new(ReceiveRecord::Digital(record.clone())))
    })
}
fn sample_time(origin: OffsetDateTime, index: u64, rate: u32) -> OffsetDateTime {
    let index = i128::from(index);
    let nanos = index * 1_000_000_000 / i128::from(rate);
    origin.saturating_add(time::Duration::nanoseconds(
        i64::try_from(nanos).unwrap_or(i64::MAX),
    ))
}
pub(crate) fn audio(name: &str, origin: OffsetDateTime, dial: i64, block: &AudioBlock) {
    offer(false, || {
        WriteItem::Audio(
            name.into(),
            sample_time(origin, block.first_index, block.rate_hz),
            dial,
            block.mono.clone(),
        )
    })
}
pub(crate) fn iq(name: &str, info: SourceInfo, block: &Arc<IqBlock>) {
    offer(true, || WriteItem::Iq(name.into(), info, block.clone()))
}

pub fn default_root() -> Result<PathBuf> {
    Ok(dirs::download_dir()
        .or_else(|| dirs::home_dir().map(|p| p.join("Downloads")))
        .ok_or("Cannot locate Downloads")?
        .join("TDIGI Sessions"))
}
fn utc(t: OffsetDateTime) -> Result<String> {
    Ok(t.format(&Rfc3339)?)
}

#[derive(serde::Serialize)]
pub struct Radio {
    pub center_hz: i64,
    pub rate_hz: u32,
    pub gain_db: Option<f64>,
}

pub struct Recording {
    pub directory: PathBuf,
    pub started: Instant,
    dropped: Arc<AtomicU64>,
    worker: Option<JoinHandle<Result<()>>>,
}
impl Recording {
    pub fn start(
        root: &Path,
        config: &Config,
        radio: Option<Radio>,
        grid: String,
        raw: bool,
    ) -> Result<Self> {
        let mut source = serde_json::to_value(&config.source)?;
        let center = radio
            .as_ref()
            .map_or_else(|| config.source.rate_and_center().1, |r| r.center_hz);
        let slice = config.slices.first().ok_or("No active receive plan")?;
        let dial = center
            .checked_add(slice.offset_hz)
            .ok_or("Invalid recording frequency")?;
        source["radio"] = json!(radio);
        source["depth"] = json!(config.depth);
        Self::open(root, dial, source, &config.slices, grid, raw)
    }
    pub fn open(
        root: &Path,
        dial: i64,
        source: Value,
        slices: &[Slice],
        grid: String,
        raw: bool,
    ) -> Result<Self> {
        fs::create_dir_all(root)?;
        if let Err(error) = recover(root) {
            let _ = writeln!(io::stderr().lock(), "Recording recovery failed: {error}");
        }
        let now = OffsetDateTime::now_utc();
        let stamp = now.format(format_description!("[year]-[month]-[day] [hour][minute]"))?;
        let base = format!("{stamp} {dial}Hz");
        let mut n = 1;
        let dir = loop {
            let path = root.join(if n == 1 {
                base.clone()
            } else {
                format!("{base} ({n})")
            });
            match fs::create_dir(&path) {
                Ok(()) => break path,
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => n += 1,
                Err(e) => return Err(e.into()),
            }
        };
        let marker = File::create_new(dir.join(".recording"))?;
        marker.try_lock()?;
        let meta = json!({
            "application":"TDIGI", "start_utc": utc(now)?, "end_utc": null, "source": source,
            "dial_hz": dial, "receive_plan": slices, "version": env!("CARGO_PKG_VERSION"),
            "raw_iq": raw, "dropped_writes": 0, "audio": {}
        });
        let dropped = Arc::new(AtomicU64::new(0));
        let mut files = Files {
            all: File::create_new(dir.join("ALL.TXT"))?,
            csv: File::create_new(dir.join("decodes.csv"))?,
            dir: dir.clone(),
            meta,
            grid,
            wavs: BTreeMap::new(),
            iq: BTreeMap::new(),
            dropped: dropped.clone(),
            countries: None,
        };
        writeln!(
            files.csv,
            "utc,mode,freq_hz,snr_db,dt_s,message,call,grid,entity,distance_km"
        )?;
        files.flush(false)?;
        let (tx, rx) = mpsc::sync_channel(256);
        let mut guard = TAP.write().unwrap();
        if guard.is_some() {
            return Err("Already recording".into());
        }
        let worker = thread::Builder::new()
            .name("session-writer".into())
            .spawn(move || {
                let mut last = Instant::now();
                loop {
                    match rx.recv_timeout(Duration::from_millis(500)) {
                        Ok(item) => files.write(item)?,
                        Err(RecvTimeoutError::Disconnected) => break,
                        Err(RecvTimeoutError::Timeout) => {}
                    }
                    if last.elapsed() >= Duration::from_secs(1) {
                        files.flush(false)?;
                        last = Instant::now();
                    }
                }
                files.flush(true)?;
                drop(marker);
                fs::remove_file(files.dir.join(".recording"))?;
                Ok(())
            })?;
        *guard = Some(Tap {
            tx,
            raw,
            dropped: dropped.clone(),
        });
        Ok(Self {
            directory: dir,
            started: Instant::now(),
            dropped,
            worker: Some(worker),
        })
    }
    pub fn dropped(&self) -> u64 {
        self.dropped.load(Relaxed)
    }
    pub fn failed(&self) -> bool {
        self.worker.as_ref().is_some_and(JoinHandle::is_finished)
    }
    pub fn stop(&mut self) -> Result<()> {
        if let Some(worker) = self.worker.take() {
            TAP.write().unwrap().take();
            worker.join().map_err(|_| "Recording writer panicked")??;
        }
        Ok(())
    }
}
impl Drop for Recording {
    fn drop(&mut self) {
        if let Err(e) = self.stop() {
            let _ = writeln!(io::stderr().lock(), "Recording failed: {e}");
        }
    }
}

fn atomic_json(path: &Path, value: &Value) -> Result<()> {
    let mut tmp = tempfile::NamedTempFile::new_in(path.parent().unwrap())?;
    serde_json::to_writer_pretty(&mut tmp, value)?;
    tmp.as_file().sync_all()?;
    tmp.persist(path)?;
    #[cfg(unix)]
    File::open(path.parent().unwrap())?.sync_all()?;
    Ok(())
}

fn wav_header(file: &mut File) -> Result<()> {
    let len = file.metadata()?.len();
    let bytes = u32::try_from(len.saturating_sub(44))? & !1;
    if len > 44 && !len.is_multiple_of(2) {
        file.set_len(len - 1)?;
    }
    let mut h = [0; 44];
    h[..4].copy_from_slice(b"RIFF");
    h[8..16].copy_from_slice(b"WAVEfmt ");
    h[16..20].copy_from_slice(&16u32.to_le_bytes());
    h[20..22].copy_from_slice(&1u16.to_le_bytes());
    h[22..24].copy_from_slice(&1u16.to_le_bytes());
    h[32..34].copy_from_slice(&2u16.to_le_bytes());
    h[34..36].copy_from_slice(&16u16.to_le_bytes());
    h[36..40].copy_from_slice(b"data");
    h[4..8].copy_from_slice(
        &bytes
            .checked_add(36)
            .ok_or("WAV size limit reached")?
            .to_le_bytes(),
    );
    h[24..28].copy_from_slice(&AUDIO_RATE_HZ.to_le_bytes());
    h[28..32].copy_from_slice(&(2 * AUDIO_RATE_HZ).to_le_bytes());
    h[40..44].copy_from_slice(&bytes.to_le_bytes());
    file.rewind()?;
    file.write_all(&h)?;
    file.seek(SeekFrom::End(0))?;
    file.sync_data()?;
    Ok(())
}

pub fn recover(root: &Path) -> Result<()> {
    let entries = match fs::read_dir(root) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        result => result?,
    };
    let mut failure = None;
    for entry in entries {
        if let Err(error) = recover_session(entry) {
            failure.get_or_insert(error);
        }
    }
    failure.map_or(Ok(()), Err)
}

fn recover_session(entry: io::Result<fs::DirEntry>) -> Result<()> {
    let entry = entry?;
    if !entry.file_type()?.is_dir() {
        return Ok(());
    }
    let dir = entry.path();
    let marker = dir.join(".recording");
    if !marker.symlink_metadata().is_ok_and(|m| m.is_file()) {
        return Ok(());
    }
    let lock = File::options().write(true).open(&marker)?;
    match lock.try_lock() {
        Ok(()) => {}
        Err(fs::TryLockError::WouldBlock) => return Ok(()),
        Err(e) => return Err(e.into()),
    }
    let path = dir.join("session.json");
    if !path.symlink_metadata().is_ok_and(|m| m.is_file()) {
        return Ok(());
    }
    // A recording contains the receive profile plus per-slice file names and timestamps.
    const LIMIT: u64 = 8 * 1024 * 1024;
    let mut bytes = Vec::new();
    crate::regular_file::reader(&path)?
        .take(LIMIT + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > LIMIT {
        return Err("Recording metadata exceeds 8 MiB.".into());
    }
    let mut meta: Value = serde_json::from_slice(&bytes)?;
    if meta["application"] != "TDIGI" {
        return Ok(());
    }
    for key in ["start_utc", "last_flush_utc", "end_utc"] {
        if key == "end_utc" && meta.get(key) == Some(&Value::Null) {
            continue;
        }
        if !meta[key]
            .as_str()
            .is_some_and(|time| OffsetDateTime::parse(time, &Rfc3339).is_ok())
        {
            return Err("Invalid recording timestamp.".into());
        }
    }
    if meta["end_utc"].is_null() {
        // The writer publishes each generated name before appending the first sample.
        // Never rewrite other WAVs that the operator placed in this directory.
        let audio = meta["audio"]
            .as_object()
            .ok_or("Invalid recording audio list.")?;
        let names: std::collections::HashSet<_> =
            audio.values().filter_map(Value::as_str).collect();
        let mut files = Vec::new();
        for index in 1..=audio.len() {
            let name = format!("audio-{index}.wav");
            if !names.contains(name.as_str()) {
                return Err("Invalid recording audio list.".into());
            }
            let file = dir.join(name);
            if !file.symlink_metadata()?.is_file() {
                return Err("Invalid recording audio file.".into());
            }
            files.push(file);
        }
        for file in files {
            wav_header(&mut File::options().write(true).open(file)?)?;
        }
        meta["end_utc"] = meta["last_flush_utc"].clone();
        meta["interrupted"] = json!(true);
        atomic_json(&path, &meta)?;
    }
    drop(lock);
    fs::remove_file(marker)?;
    Ok(())
}

struct Files {
    all: File,
    csv: File,
    dir: PathBuf,
    meta: Value,
    grid: String,
    wavs: BTreeMap<String, File>,
    iq: BTreeMap<String, IqFile>,
    dropped: Arc<AtomicU64>,
    countries: Option<CountryFile>,
}
struct IqFile {
    data: File,
    path: PathBuf,
    meta: Value,
    center: i64,
}
fn pcm(sample: f32) -> [u8; 2] {
    ((sample * 32768.).round() as i16).to_le_bytes()
}
impl Files {
    fn flush(&mut self, done: bool) -> Result<()> {
        self.all.sync_data()?;
        self.csv.sync_data()?;
        for file in self.wavs.values_mut() {
            wav_header(file)?;
        }
        for iq in self.iq.values() {
            iq.data.sync_data()?;
        }
        self.meta["dropped_writes"] = json!(self.dropped.load(Relaxed));
        self.meta["last_flush_utc"] = json!(utc(OffsetDateTime::now_utc())?);
        if done {
            self.meta["end_utc"] = self.meta["last_flush_utc"].clone();
        }
        atomic_json(&self.dir.join("session.json"), &self.meta)
    }
    fn write(&mut self, item: WriteItem) -> Result<()> {
        match item {
            WriteItem::Decode(r) => self.log(&r)?,
            WriteItem::Audio(name, start, dial, samples) => {
                let index = self.wavs.len() + 1;
                let file = match self.wavs.entry(name.clone()) {
                    Entry::Occupied(e) => e.into_mut(),
                    Entry::Vacant(e) => {
                        let path = format!("audio-{index}.wav");
                        let mut file = File::create_new(self.dir.join(&path))?;
                        wav_header(&mut file)?;
                        self.meta["audio"][&name] = json!(path);
                        self.meta["audio_start_utc"][&name] = json!(utc(start)?);
                        self.meta["audio_dial_hz"][&name] = json!(dial);
                        atomic_json(&self.dir.join("session.json"), &self.meta)?;
                        e.insert(file)
                    }
                };
                file.write_all(&samples.into_iter().flat_map(pcm).collect::<Vec<_>>())?;
            }
            WriteItem::Iq(name, info, block) => {
                let index = self.iq.len() + 1;
                let iq = match self.iq.entry(name) {
                    Entry::Occupied(e) => e.into_mut(),
                    Entry::Vacant(e) => {
                        let base = self.dir.join(format!("iq-{index}"));
                        let meta = json!({
                            "global": {
                                "core:datatype":"ci16_le", "core:sample_rate":info.rate_hz,
                                "core:version":"1.0.0", "core:recorder":"TDIGI"
                            },
                            "captures":[], "annotations":[]
                        });
                        e.insert(IqFile {
                            data: File::create_new(base.with_extension("sigmf-data"))?,
                            path: base.with_extension("sigmf-meta"),
                            meta,
                            center: i64::MIN,
                        })
                    }
                };
                if iq.center != info.rf_center_hz {
                    iq.center = info.rf_center_hz;
                    iq.meta["captures"].as_array_mut().unwrap().push(json!({
                        "core:sample_start":iq.data.stream_position()?/4,
                        "core:frequency":iq.center,
                        "core:datetime":utc(sample_time(info.start_utc,block.first_index,info.rate_hz))?
                    }));
                    atomic_json(&iq.path, &iq.meta)?;
                }
                let mut buf = Vec::with_capacity(block.samples.len() * 4);
                for s in &block.samples {
                    buf.extend(pcm(s.re));
                    buf.extend(pcm(s.im));
                }
                iq.data.write_all(&buf)?;
            }
        }
        Ok(())
    }
    fn log(&mut self, r: &ReceiveRecord) -> Result<()> {
        let (time, mode, dial, df, lower, snr, dt, msg) = match r {
            ReceiveRecord::Digital(d) => (
                d.slot_utc,
                d.mode,
                d.dial_hz,
                i64::from(d.df_hz),
                d.lower_sideband,
                Some(d.snr_db),
                Some(d.dt_s),
                d.message.as_str(),
            ),
            ReceiveRecord::Cw(c) => (
                c.event.utc,
                crate::decoder::Mode::Cw,
                c.dial_hz,
                c.event.tone_hz.round() as i64,
                c.lower_sideband,
                None,
                None,
                c.event.text.as_str(),
            ),
            ReceiveRecord::Text(t) => (
                t.event.utc,
                t.mode,
                t.dial_hz,
                i64::from(t.event.audio_hz),
                t.lower_sideband,
                None,
                None,
                t.event.text.as_str(),
            ),
        };
        let parsed = if let ReceiveRecord::Digital(d) = r {
            ParsedMessage::from_decode(d)
        } else {
            None
        };
        let call = parsed.as_ref().map_or("", |p| &p.sender);
        let grid = parsed.as_ref().and_then(|p| p.grid.as_deref());
        let dx = parsed.as_ref().and_then(|_| {
            dx_info::for_call(
                self.countries.get_or_insert_with(CountryFile::bundled),
                call,
                grid,
                &self.grid,
            )
        });
        let stamp = time.format(format_description!(
            "[year repr:last_two][month][day]_[hour][minute][second]"
        ))?;
        let msg = msg.replace('\r', "\\r").replace('\n', "\\n");
        writeln!(
            self.all,
            "{stamp} {:>10.6} Rx {mode:>4} {:>4} {:>5.1} {df:>4} {msg}",
            dial as f64 / 1e6,
            snr.unwrap_or(0),
            dt.unwrap_or(0.)
        )?;
        let freq = if lower {
            dial.checked_sub(df)
        } else {
            dial.checked_add(df)
        };
        let quote = |s: &str| format!("\"{}\"", s.replace('"', "\"\""));
        writeln!(
            self.csv,
            "{},{mode},{},{},{},{},{},{},{},{}",
            utc(time)?,
            freq.map(|v| v.to_string()).unwrap_or_default(),
            snr.map(|v| v.to_string()).unwrap_or_default(),
            dt.map(|v| v.to_string()).unwrap_or_default(),
            quote(&msg),
            call,
            grid.unwrap_or_default(),
            quote(dx.as_ref().map_or("", |d| &d.entity)),
            dx.and_then(|d| d.distance_km)
                .map(|v| v.to_string())
                .unwrap_or_default()
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn interrupted(root: &Path, name: &str) -> PathBuf {
        let dir = root.join(name);
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join(".recording"), []).unwrap();
        fs::write(
            dir.join("session.json"),
            json!({
                "application": "TDIGI", "start_utc": "2026-12-01T01:00:00Z",
                "last_flush_utc": "2026-12-01T01:00:30Z", "end_utc": null,
                "audio": {"ft8": "audio-1.wav"}
            })
            .to_string(),
        )
        .unwrap();
        dir
    }

    #[test]
    fn recovery_preserves_files_when_timestamps_are_corrupt() {
        let root = tempfile::tempdir().unwrap();
        let dir = interrupted(root.path(), "interrupted");
        let path = dir.join("session.json");
        let original: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        let track = dir.join("audio-1.wav");
        fs::write(&track, b"unfinished").unwrap();
        for (key, bad) in [
            ("start_utc", json!(false)),
            ("last_flush_utc", Value::Null),
            ("last_flush_utc", json!("invalid")),
            ("end_utc", json!({})),
        ] {
            let mut meta = original.clone();
            meta[key] = bad;
            fs::write(&path, meta.to_string()).unwrap();
            assert!(recover(root.path()).is_err());
            assert!(dir.join(".recording").exists());
            assert_eq!(fs::read(&track).unwrap(), b"unfinished");
            assert_eq!(fs::read_to_string(&path).unwrap(), meta.to_string());
        }
    }

    #[test]
    fn recovery_repairs_only_unfinished_session_tracks_and_retries_failures() {
        let root = tempfile::tempdir().unwrap();
        let broken = interrupted(root.path(), "missing-track");
        let valid = interrupted(root.path(), "interrupted");
        let copy = valid.join("audio-backup.wav");
        fs::write(&copy, b"operator copy").unwrap();
        let mut pcm = vec![0; 44];
        pcm.extend([1, 0, 2, 0, 3]);
        let track = valid.join("audio-1.wav");
        fs::write(&track, &pcm).unwrap();
        assert!(recover(root.path()).is_err());
        assert!(broken.join(".recording").exists());
        assert!(!valid.join(".recording").exists());
        assert_eq!(fs::read(&copy).unwrap(), b"operator copy");
        let mut wav = hound::WavReader::open(&track).unwrap();
        assert_eq!(
            wav.samples::<i16>()
                .collect::<hound::Result<Vec<_>>>()
                .unwrap(),
            [1, 2]
        );
        drop(wav);
        let meta: Value =
            serde_json::from_slice(&fs::read(valid.join("session.json")).unwrap()).unwrap();
        assert_eq!(meta["end_utc"], "2026-12-01T01:00:30Z");
        assert_eq!(meta["interrupted"], true);

        // A crash between publishing end_utc and removing the marker needs no repair.
        fs::write(valid.join(".recording"), []).unwrap();
        fs::write(&track, b"already finalized").unwrap();
        fs::write(broken.join("audio-1.wav"), pcm).unwrap();
        recover(root.path()).unwrap();
        assert_eq!(fs::read(&track).unwrap(), b"already finalized");
        assert!(!broken.join(".recording").exists());
        assert!(!valid.join(".recording").exists());
    }
}
