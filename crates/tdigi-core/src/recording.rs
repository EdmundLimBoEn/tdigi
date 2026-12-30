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
    io::{self, Seek, SeekFrom, Write},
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
        recover(root)?;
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
            eprintln!("Recording failed: {e}");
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
    if !root.exists() {
        return Ok(());
    }
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        if !entry.file_type()?.is_dir() {
            continue;
        }
        let dir = entry.path();
        let marker = dir.join(".recording");
        if !marker.symlink_metadata().is_ok_and(|m| m.is_file()) {
            continue;
        }
        let Ok(lock) = File::options().write(true).open(&marker) else {
            continue;
        };
        if lock.try_lock().is_err() {
            continue;
        }
        let path = dir.join("session.json");
        if !path.symlink_metadata().is_ok_and(|m| m.is_file()) {
            continue;
        }
        let Some(mut meta) = fs::read(&path)
            .ok()
            .and_then(|v| serde_json::from_slice::<Value>(&v).ok())
        else {
            continue;
        };
        if meta["application"] != "TDIGI" || meta["start_utc"].is_null() {
            continue;
        }
        for item in fs::read_dir(&dir)? {
            let item = item?;
            let name = item.file_name();
            let name = name.to_string_lossy();
            if item.file_type()?.is_file() && name.starts_with("audio-") && name.ends_with(".wav") {
                wav_header(&mut File::options().write(true).open(item.path())?)?;
            }
        }
        if meta["end_utc"].is_null() {
            meta["end_utc"] = meta["last_flush_utc"].clone();
            meta["interrupted"] = json!(true);
            atomic_json(&path, &meta)?;
        }
        drop(lock);
        fs::remove_file(marker)?;
    }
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
