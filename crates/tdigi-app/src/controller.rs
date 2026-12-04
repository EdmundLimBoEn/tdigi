use crate::{
    discovery,
    picker::{self, Applied, Capabilities, Catalog, Receiver, Requested, Scan, Selection},
};
use serde::Serialize;
use std::{
    collections::{BTreeMap, VecDeque},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};
use tdigi_core::{
    Cancel, Decode, Session, SessionStats,
    session::{CwRecord, ReceiveRecord, SessionEvent, SessionProgress, SliceState, TextRecord},
};
use tdigi_core::{source::SourceInfo, spectrum::BINS};
use time::format_description::well_known::Rfc3339;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Phase {
    Idle,
    Starting,
    Running,
    Stopping,
    Finished,
    Failed,
}
impl Phase {
    pub fn active(self) -> bool {
        matches!(self, Self::Starting | Self::Running | Self::Stopping)
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CommandError {
    pub code: &'static str,
    pub message: String,
    pub field: Option<&'static str>,
}
impl CommandError {
    pub fn stage(&self) -> &'static str {
        match self.code {
            "Config" => "config",
            "Open" => "open",
            "Decoder" => "decode",
            _ => "session",
        }
    }

    pub fn new(code: &'static str, message: impl ToString, field: Option<&'static str>) -> Self {
        Self {
            code,
            message: message.to_string(),
            field,
        }
    }
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Record {
    pub session_id: u64,
    pub sequence: u64,
    pub ordinal: u64,
    slot_utc: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    mark_start_utc: Option<String>,
    slice: String,
    mode: String,
    dial_hz: i64,
    df_hz: u32,
    snr_db: Option<i32>,
    dt_s: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    wpm: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    confidence: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tone_hz: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    segment: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    js8: Option<tdigi_core::js8::Js8Metadata>,
    #[serde(skip_serializing_if = "Option::is_none")]
    fragment_index: Option<u64>,
    message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    low_confidence: Option<bool>,
    off_air: Option<bool>,
    provenance: &'static str,
}
impl Record {
    fn new(session_id: u64, sequence: u64, ordinal: u64, decode: Decode) -> Self {
        Self {
            session_id,
            sequence,
            ordinal,
            slot_utc: decode.slot_utc.format(&Rfc3339).unwrap_or_default(),
            mark_start_utc: None,
            slice: decode.slice,
            mode: decode.mode.to_string(),
            dial_hz: decode.dial_hz,
            df_hz: decode.df_hz,
            snr_db: Some(decode.snr_db),
            dt_s: Some(decode.dt_s),
            wpm: None,
            confidence: None,
            tone_hz: None,
            segment: None,
            fragment_index: None,
            js8: decode.js8,
            message: decode.message,
            low_confidence: Some(decode.low_confidence),
            off_air: decode.off_air,
            provenance: match decode.provenance {
                tdigi_core::decoder::Provenance::Live => "live",
                tdigi_core::decoder::Provenance::Replay => "replay",
            },
        }
    }
    fn new_text(session_id: u64, sequence: u64, ordinal: u64, record: TextRecord) -> Self {
        Self {
            session_id,
            sequence,
            ordinal,
            slot_utc: record.event.utc.format(&Rfc3339).unwrap_or_default(),
            mark_start_utc: None,
            slice: record.slice,
            mode: record.mode.to_string(),
            dial_hz: record.dial_hz,
            df_hz: record.event.audio_hz,
            snr_db: None,
            dt_s: None,
            wpm: None,
            confidence: None,
            tone_hz: None,
            segment: Some(record.segment),
            js8: None,
            fragment_index: Some(record.event.fragment_index),
            message: record.event.text,
            low_confidence: None,
            off_air: None,
            provenance: match record.provenance {
                tdigi_core::decoder::Provenance::Live => "live",
                tdigi_core::decoder::Provenance::Replay => "replay",
            },
        }
    }

    fn new_cw(session_id: u64, sequence: u64, ordinal: u64, record: CwRecord) -> Self {
        Self {
            session_id,
            sequence,
            ordinal,
            slot_utc: record.event.utc.format(&Rfc3339).unwrap_or_default(),
            mark_start_utc: record.event.mark_start_utc.format(&Rfc3339).ok(),
            slice: record.slice,
            mode: "CW".into(),
            dial_hz: record.dial_hz,
            df_hz: record.event.tone_hz.round() as u32,
            snr_db: None,
            dt_s: None,
            wpm: Some(record.event.wpm),
            confidence: Some(record.event.confidence),
            tone_hz: Some(record.event.tone_hz),
            segment: Some(record.segment),
            fragment_index: None,
            js8: None,
            message: record.event.text,
            low_confidence: None,
            off_air: None,
            provenance: match record.provenance {
                tdigi_core::decoder::Provenance::Live => "live",
                tdigi_core::decoder::Provenance::Replay => "replay",
            },
        }
    }
}

#[derive(Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Counters {
    captured_samples: u64,
    dropped_samples: u64,
    overflows: u64,
    unknown_gaps: u64,
    slots_decoded: u64,
    slots_dropped: u64,
    slots_dropped_by_slice: std::collections::BTreeMap<String, u64>,
    slots_failed_by_slice: std::collections::BTreeMap<String, u64>,
    clipped_samples: u64,
    cw_events_dropped: BTreeMap<String, u64>,
    audio_blocks_dropped_by_slice: BTreeMap<String, u64>,
    text_events_dropped: BTreeMap<String, u64>,
    digital_events_dropped: BTreeMap<String, u64>,
}
impl From<SessionStats> for Counters {
    fn from(stats: SessionStats) -> Self {
        Self {
            captured_samples: stats.captured_samples,
            dropped_samples: stats.dropped_samples,
            overflows: stats.overflows,
            unknown_gaps: stats.unknown_gaps,
            slots_decoded: stats.slots_decoded,
            slots_dropped: stats.slots_dropped,
            slots_dropped_by_slice: stats.slots_dropped_by_slice,
            slots_failed_by_slice: stats.slots_failed_by_slice,
            clipped_samples: stats.clipped_samples,
            cw_events_dropped: stats.cw_events_dropped,
            audio_blocks_dropped_by_slice: stats.audio_blocks_dropped_by_slice,
            text_events_dropped: stats.text_events_dropped,
            digital_events_dropped: stats.digital_events_dropped,
        }
    }
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Effective {
    source: &'static str,
    config_path: Option<PathBuf>,
    readback: &'static str,
    timing_source: &'static str,
    gain_db: Option<f64>,
    rate_hz: u32,
    center_hz: i64,
    offset_hz: i64,
    dial_hz: i64,
    decoder_path: PathBuf,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SpectrumFrame {
    pub session_id: u64,
    pub sequence: u64,
    dial_hz: i64,
    epoch: u64,
    center_hz: i64,
    rate_hz: u32,
    bins: Vec<u8>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub session_id: u64,
    pub sequence: u64,
    pub phase: Phase,
    config_revision: u64,
    swl_locked: bool,
    enabled_source_types: &'static [&'static str],
    requested: Option<Requested>,
    session_requested: Option<Requested>,
    session_revision: Option<u64>,
    capabilities: Option<Capabilities>,
    effective: Option<Effective>,
    counters: Option<Counters>,
    decoded_records: u64,
    slice_states: BTreeMap<String, SliceState>,
    spectrum_produced: u64,
    pub spectrum_sequence: u64,
    pub last_error: Option<CommandError>,
}
#[derive(Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    #[serde(flatten)]
    pub status: Status,
    pub records: VecDeque<Arc<Record>>,
    pub spectrum: Option<Arc<SpectrumFrame>>,
    pub spectrum_history: VecDeque<Arc<SpectrumFrame>>,
}

impl std::ops::Deref for Snapshot {
    type Target = Status;
    fn deref(&self) -> &Status {
        &self.status
    }
}
impl std::ops::DerefMut for Snapshot {
    fn deref_mut(&mut self) -> &mut Status {
        &mut self.status
    }
}

impl Snapshot {
    #[cfg(test)]
    fn record_decode(&mut self, decode: Decode) {
        self.record_received(ReceiveRecord::Digital(decode));
    }

    fn record_received(&mut self, record: ReceiveRecord) {
        self.sequence += 1;
        self.decoded_records += 1;
        if self.records.len() == 500 {
            self.records.pop_front();
        }
        let record = match record {
            ReceiveRecord::Digital(decode) => {
                Record::new(self.session_id, self.sequence, self.decoded_records, decode)
            }
            ReceiveRecord::Text(record) => {
                Record::new_text(self.session_id, self.sequence, self.decoded_records, record)
            }
            ReceiveRecord::Cw(record) => {
                Record::new_cw(self.session_id, self.sequence, self.decoded_records, record)
            }
        };
        self.records.push_back(Arc::new(record));
    }
}
impl Default for Status {
    fn default() -> Self {
        Self {
            session_id: 0,
            sequence: 0,
            phase: Phase::Idle,
            config_revision: 0,
            swl_locked: true,
            enabled_source_types: picker::ENABLED,
            requested: None,
            session_requested: None,
            session_revision: None,
            capabilities: None,
            effective: None,
            counters: None,
            decoded_records: 0,
            slice_states: BTreeMap::new(),
            spectrum_produced: 0,
            spectrum_sequence: 0,
            last_error: None,
        }
    }
}

#[derive(Default)]
struct Inner {
    state: Snapshot,
    catalog: Catalog,
    applied: Option<Applied>,
    probe: Option<Cancel>,
    progress: Option<Arc<SessionProgress>>,
    next_progress: Option<Instant>,
    cancel: Option<Cancel>,
    closing: bool,
    pending_replay: Option<PathBuf>,
}

impl Inner {
    fn idle(&self, revision: Option<u64>) -> Result<(), CommandError> {
        if self.closing || self.probe.is_some() || self.state.phase.active() {
            return Err(CommandError::new(
                "Busy",
                "Receiver is active, probing or closing",
                None,
            ));
        }
        if revision.is_some_and(|r| r != self.state.config_revision) {
            return Err(CommandError::new(
                "StaleRevision",
                "Settings changed. Refresh the source selection.",
                Some("expectedRevision"),
            ));
        }
        Ok(())
    }

    fn apply(&mut self, plan: Applied) {
        self.state.requested = Some(plan.requested());
        self.state.capabilities = plan.capabilities.clone();
        self.applied = Some(plan);
        self.state.config_revision += 1;
        self.state.sequence += 1;
    }
}

struct ProbeReservation {
    controller: Controller,
    catalog: Catalog,
    cancel: Cancel,
}
impl Drop for ProbeReservation {
    fn drop(&mut self) {
        self.controller.0.lock().unwrap().probe = None;
    }
}

enum Input {
    Path { path: PathBuf, replay_only: bool },
    Selected(Box<Applied>),
}

#[derive(Clone, Default)]
pub struct Controller(Arc<Mutex<Inner>>);

pub struct Updates {
    pub status: Status,
    pub records: Vec<Arc<Record>>,
    pub spectrum: Option<Arc<SpectrumFrame>>,
    pub spectrum_frames: Vec<Arc<SpectrumFrame>>,
}

fn no_selection() -> CommandError {
    CommandError::new(
        "Config",
        "Choose a receive source in Settings",
        Some("source"),
    )
}

impl Controller {
    pub fn new(pending_replay: Option<PathBuf>) -> Self {
        Self(Arc::new(Mutex::new(Inner {
            pending_replay,
            ..Inner::default()
        })))
    }

    fn refresh_progress(inner: &mut Inner) {
        let now = Instant::now();
        if inner.next_progress.is_none_or(|next| now >= next)
            && let Some(progress) = &inner.progress
        {
            let counters = Counters::from(progress.snapshot());
            if inner.state.counters.as_ref() != Some(&counters) {
                inner.state.counters = Some(counters);
                inner.state.sequence += 1;
            }
            inner.next_progress = Some(now + Duration::from_millis(500));
        }
    }

    pub fn snapshot(&self) -> Snapshot {
        let mut inner = self.0.lock().unwrap();
        Self::refresh_progress(&mut inner);
        inner.state.clone()
    }

    pub fn status(&self) -> Status {
        let mut inner = self.0.lock().unwrap();
        Self::refresh_progress(&mut inner);
        inner.state.status.clone()
    }

    pub fn updates(&self, previous: u64, frame: Option<(u64, u64)>) -> Updates {
        let mut inner = self.0.lock().unwrap();
        Self::refresh_progress(&mut inner);
        let state = &inner.state;
        // Only share references to new records; serialization happens after releasing the capture lock.
        let mut records: Vec<_> = state
            .records
            .iter()
            .rev()
            .take_while(|r| r.sequence > previous)
            .cloned()
            .collect();
        records.reverse();
        let spectrum = state
            .spectrum
            .as_ref()
            .filter(|f| frame != Some((f.session_id, f.sequence)))
            .cloned();
        let spectrum_frames = state
            .spectrum_history
            .iter()
            .filter(|row| {
                frame.is_none_or(|(session, sequence)| {
                    session != row.session_id || sequence < row.sequence
                })
            })
            .cloned()
            .collect();
        Updates {
            status: state.status.clone(),
            records,
            spectrum,
            spectrum_frames,
        }
    }

    pub fn working(&self) -> bool {
        let inner = self.0.lock().unwrap();
        inner.state.phase.active() || inner.probe.is_some()
    }

    fn reserve_probe(&self, revision: Option<u64>) -> Result<ProbeReservation, CommandError> {
        let mut inner = self.0.lock().unwrap();
        inner.idle(revision)?;
        let cancel = Cancel::new();
        inner.probe = Some(cancel.clone());
        Ok(ProbeReservation {
            controller: self.clone(),
            catalog: inner.catalog.clone(),
            cancel,
        })
    }

    pub fn list_sources(&self) -> Result<Scan, CommandError> {
        let mut probe = self.reserve_probe(None)?;
        let scan = probe.catalog.scan(&probe.cancel);
        self.0.lock().unwrap().catalog = std::mem::take(&mut probe.catalog);
        scan
    }

    pub fn select_source(
        &self,
        revision: u64,
        selection: Selection,
    ) -> Result<Status, CommandError> {
        let probe = self.reserve_probe(Some(revision))?;
        let applied = Applied::select(selection, &probe.catalog, &probe.cancel)?;
        let mut inner = self.0.lock().unwrap();
        if inner.closing {
            return Err(CommandError::new("Closing", "Window is closing", None));
        }
        inner.apply(applied);
        Ok(inner.state.status.clone())
    }

    pub fn set_receiver(&self, revision: u64, receiver: Receiver) -> Result<Status, CommandError> {
        let mut inner = self.0.lock().unwrap();
        inner.idle(Some(revision))?;
        let applied = inner
            .applied
            .as_ref()
            .ok_or_else(no_selection)?
            .updated(receiver)?;
        inner.apply(applied);
        Ok(inner.state.status.clone())
    }

    pub fn select_band(&self, revision: u64, meters: u16) -> Result<Status, CommandError> {
        let band = tdigi_core::bands::preset(meters)
            .ok_or_else(|| CommandError::new("Config", "Unknown band preset", Some("band")))?;
        let mut inner = self.0.lock().unwrap();
        inner.idle(Some(revision))?;
        let applied = inner
            .applied
            .as_ref()
            .ok_or_else(no_selection)?
            .updated_band(band)?;
        inner.apply(applied);
        Ok(inner.state.status.clone())
    }

    pub fn take_replay(&self) -> Option<PathBuf> {
        self.0.lock().unwrap().pending_replay.take()
    }

    pub fn start(
        &self,
        config_path: PathBuf,
        fallback: Option<PathBuf>,
        resource: PathBuf,
        replay_only: bool,
    ) -> Result<Status, CommandError> {
        self.begin(Some((config_path, replay_only)), None, fallback, resource)
    }

    pub fn start_selected(
        &self,
        revision: u64,
        fallback: Option<PathBuf>,
        resource: PathBuf,
    ) -> Result<Status, CommandError> {
        self.begin(None, Some(revision), fallback, resource)
    }

    fn begin(
        &self,
        path: Option<(PathBuf, bool)>,
        revision: Option<u64>,
        fallback: Option<PathBuf>,
        resource: PathBuf,
    ) -> Result<Status, CommandError> {
        let (accepted, cancel, input) = {
            let mut inner = self.0.lock().unwrap();
            inner.idle(revision)?;
            let input = match path {
                Some((path, replay_only)) => Input::Path { path, replay_only },
                None => Input::Selected(Box::new(inner.applied.clone().ok_or_else(no_selection)?)),
            };
            let cancel = Cancel::new();
            inner.cancel = Some(cancel.clone());
            let state = &mut inner.state;
            state.session_id += 1;
            state.sequence += 1;
            state.phase = Phase::Starting;
            state.records.clear();
            state.slice_states.clear();
            state.spectrum = None;
            state.spectrum_history.clear();
            state.last_error = None;
            state.counters = None;
            state.decoded_records = 0;
            state.effective = None;
            state.session_requested = match &input {
                Input::Selected(plan) => Some(plan.requested()),
                Input::Path { .. } => None,
            };
            state.session_revision = state
                .session_requested
                .as_ref()
                .map(|_| state.config_revision);
            state.spectrum_sequence = 0;
            state.spectrum_produced = 0;
            (state.status.clone(), cancel, input)
        };
        let generation = accepted.session_id;
        let controller = self.clone();
        // The supervisor publishes the terminal phase only after the session worker has joined.
        thread::spawn(move || {
            let worker_controller = controller.clone();
            let worker = thread::spawn(move || {
                worker_controller.run(generation, input, fallback.as_deref(), &resource, &cancel)
            });
            let result = worker.join().unwrap_or_else(|_| {
                Err(CommandError::new("Worker", "Receive worker panicked", None))
            });
            let mut inner = controller.0.lock().unwrap();
            if inner.state.session_id != generation {
                return;
            }
            if let Some(progress) = inner.progress.take() {
                inner.state.counters = Some(progress.snapshot().into());
            }
            inner.next_progress = None;
            let state = &mut inner.state;
            let stopping = state.phase == Phase::Stopping;
            state.sequence += 1;
            match result {
                Ok(stats) => {
                    state.counters = Some(stats.into());
                    state.phase = if stopping {
                        Phase::Idle
                    } else {
                        Phase::Finished
                    };
                }
                Err(_) if stopping => state.phase = Phase::Idle,
                Err(error) => {
                    state.phase = Phase::Failed;
                    state.last_error = Some(error);
                }
            }
            inner.cancel = None;
        });
        Ok(accepted)
    }

    fn run(
        &self,
        generation: u64,
        input: Input,
        fallback: Option<&Path>,
        resource: &Path,
        cancel: &Cancel,
    ) -> Result<SessionStats, CommandError> {
        let plan = match input {
            Input::Selected(plan) => *plan,
            Input::Path { path, replay_only } => {
                let plan = Applied::from_path(path, replay_only, cancel)?;
                let mut inner = self.0.lock().unwrap();
                if cancel.is_cancelled() || inner.state.session_id != generation {
                    return Ok(SessionStats::default());
                }
                inner.apply(plan.clone());
                inner.state.session_requested = inner.state.requested.clone();
                inner.state.session_revision = Some(inner.state.config_revision);
                plan
            }
        };
        let requested = plan.requested();
        let decoder_path = if plan.config.slices.iter().all(|slice| !slice.mode.is_jt9()) {
            PathBuf::new()
        } else {
            discovery::discover(
                resource,
                std::env::var_os("PATH")
                    .iter()
                    .flat_map(std::env::split_paths),
                fallback,
            )
            .map_err(|e| CommandError::new("Decoder", e, Some("fallback")))?
        };
        if cancel.is_cancelled() {
            return Ok(SessionStats::default());
        }
        let source = plan
            .open(cancel)
            .map_err(|e| CommandError::new("Open", e, None))?;
        let info = source.info();
        let slice = &plan.config.slices[0];
        let effective = Effective {
            source: requested.source,
            config_path: plan.path,
            timing_source: if source.is_live() {
                "hostArrivalUtc"
            } else {
                "fileUtc"
            },
            readback: match requested.source {
                "soapy" => "driver",
                "file" => "fileMetadata",
                _ => "requested",
            },
            gain_db: source.gain_db(),
            rate_hz: info.rate_hz,
            center_hz: info.rf_center_hz,
            offset_hz: slice.offset_hz,
            dial_hz: info
                .rf_center_hz
                .checked_add(slice.offset_hz)
                .ok_or_else(|| {
                    CommandError::new("Open", "Applied dial frequency is out of range", None)
                })?,
            decoder_path,
        };
        if cancel.is_cancelled() {
            return Ok(SessionStats::default());
        }
        let session = Session::new_multi(source, &plan.config.slices, &effective.decoder_path)
            .map_err(|e| CommandError::new("Decoder", e, None))?;
        {
            let mut inner = self.0.lock().unwrap();
            let state = &mut inner.state;
            if state.session_id != generation || state.phase == Phase::Stopping {
                return Ok(SessionStats::default());
            }
            if let Some(plan) = &mut state.session_requested {
                for slice in &mut plan.slices {
                    slice.decoder_available = true;
                }
            }
            state.effective = Some(effective.clone());
            state.phase = Phase::Running;
            state.sequence += 1;
            inner.progress = Some(session.progress());
        }
        let retain_history = requested.source == "file";
        let mut epoch = 0;
        let mut observe = |info: SourceInfo, bins: Option<[u8; BINS]>| {
            let mut inner = self.0.lock().unwrap();
            let state = &mut inner.state;
            if state.session_id != generation || state.phase != Phase::Running {
                return;
            }
            if bins.is_none() {
                epoch += 1;
            }
            state.sequence += 1;
            state.spectrum_sequence += 1;
            state.spectrum_produced += u64::from(bins.is_some());
            let frame = Arc::new(SpectrumFrame {
                session_id: generation,
                sequence: state.spectrum_sequence,
                dial_hz: effective.dial_hz,
                epoch,
                center_hz: info.rf_center_hz,
                rate_hz: info.rate_hz,
                bins: bins.map(Vec::from).unwrap_or_default(),
            });
            state.spectrum = Some(frame.clone());
            // Replay produces FFTs in captured time, not wall time. Keep only
            // bounded contiguous history so the wall-clock IPC gate does not
            // reduce a 15-second recording to a few painted rows.
            if retain_history {
                if frame.bins.is_empty() {
                    state.spectrum_history.clear();
                }
                if state.spectrum_history.len() == 256 {
                    state.spectrum_history.pop_front();
                }
                state.spectrum_history.push_back(frame);
            }
        };
        session
            .run_events(
                cancel,
                |event| {
                    let mut inner = self.0.lock().unwrap();
                    let state = &mut inner.state;
                    if state.session_id != generation {
                        return;
                    }
                    match event {
                        SessionEvent::Decode(record) if state.phase == Phase::Running => {
                            state.record_received(record)
                        }
                        SessionEvent::SliceState(slice) => {
                            state.slice_states.insert(slice.slice.clone(), slice);
                            state.sequence += 1;
                        }
                        SessionEvent::Diagnostic(diagnostic) => eprintln!("warning: {diagnostic}"),
                        _ => {}
                    }
                },
                Some(&mut observe),
            )
            .map_err(|e| {
                CommandError::new(
                    "Session",
                    format!("{}: {e}", effective.decoder_path.display()),
                    None,
                )
            })
    }

    pub fn stop(&self, session_id: u64) -> Status {
        let mut inner = self.0.lock().unwrap();
        if inner.state.session_id == session_id && inner.state.phase.active() {
            if let Some(cancel) = &inner.cancel {
                cancel.cancel();
            }
            if inner.state.phase != Phase::Stopping {
                inner.state.phase = Phase::Stopping;
                inner.state.sequence += 1;
            }
        }
        inner.state.status.clone()
    }

    pub fn close(&self) {
        let mut inner = self.0.lock().unwrap();
        inner.closing = true;
        if let Some(cancel) = &inner.probe {
            cancel.cancel();
        }
        if let Some(cancel) = &inner.cancel {
            cancel.cancel();
        }
        if inner.state.phase.active() && inner.state.phase != Phase::Stopping {
            inner.state.phase = Phase::Stopping;
            inner.state.sequence += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        net::TcpListener,
        time::{Duration, Instant},
    };

    fn wait_until(mut predicate: impl FnMut() -> bool) {
        let end = Instant::now() + Duration::from_secs(10);
        while !predicate() {
            assert!(Instant::now() < end, "controller transition timed out");
            thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn total_decodes_outlive_retained_history() {
        let mut state = Snapshot::default();
        for i in 0..501 {
            state.record_decode(Decode {
                slot_utc: time::OffsetDateTime::UNIX_EPOCH,
                slice: "ft8".into(),
                mode: tdigi_core::decoder::Mode::Ft8,
                dial_hz: 14_074_000,
                df_hz: 1200,
                snr_db: 0,
                dt_s: 0.0,
                message: i.to_string(),
                low_confidence: false,
                off_air: None,
                provenance: tdigi_core::decoder::Provenance::Replay,
                js8: None,
            });
        }
        assert_eq!(state.decoded_records, 501);
        assert_eq!(state.records.len(), 500);
        assert_eq!(state.records.front().unwrap().message, "1");
    }

    #[test]
    fn decode_event_preserves_ft4_mode_and_slice() {
        let mut state = Snapshot::default();
        state.record_decode(Decode {
            slot_utc: time::OffsetDateTime::UNIX_EPOCH,
            slice: "ft4-custom".into(),
            mode: tdigi_core::decoder::Mode::Ft4,
            dial_hz: 14_080_000,
            df_hz: 1200,
            snr_db: 0,
            dt_s: 0.0,
            message: "CQ K1ABC FN42".into(),
            low_confidence: false,
            off_air: None,
            provenance: tdigi_core::decoder::Provenance::Replay,
            js8: None,
        });
        let json = serde_json::to_value(&state.records[0]).unwrap();
        assert_eq!(json["mode"], "FT4");
        assert_eq!(json["slice"], "ft4-custom");
        assert_eq!(json["dialHz"], 14_080_000);
    }

    #[test]
    fn cw_record_exposes_measured_metadata_without_slot_metrics() {
        let mut state = Snapshot::default();
        state.record_received(ReceiveRecord::Cw(CwRecord {
            segment: 0,
            slice: "cw".into(),
            dial_hz: 14_039_300,
            provenance: tdigi_core::decoder::Provenance::Replay,
            event: tdigi_core::cw::CwEvent {
                utc: time::OffsetDateTime::UNIX_EPOCH + time::Duration::milliseconds(200),
                mark_start_utc: time::OffsetDateTime::UNIX_EPOCH,
                tone_hz: 700.25,
                wpm: 20.0,
                confidence: 0.5,
                text: "A".into(),
            },
        }));
        let json = serde_json::to_value(&state.records[0]).unwrap();
        assert_eq!(json["mode"], "CW");
        assert_eq!(json["markStartUtc"], "1970-01-01T00:00:00Z");
        assert_eq!(json["slotUtc"], "1970-01-01T00:00:00.2Z");
        assert_eq!(json["slice"], "cw");
        assert_eq!(json["dialHz"], 14_039_300);
        assert_eq!(json["dfHz"], 700);
        assert_eq!(json["toneHz"], 700.25);
        assert_eq!(json["wpm"], 20.0);
        assert_eq!(json["confidence"], 0.5);
        assert_eq!(json["message"], "A");
        assert!(json["snrDb"].is_null() && json["dtS"].is_null());
        assert!(json.get("lowConfidence").is_none());
    }

    #[test]
    fn publication_shares_only_new_records_and_separates_spectrum() {
        let controller = Controller::default();
        {
            let mut inner = controller.0.lock().unwrap();
            for i in 0..500 {
                inner.state.record_decode(Decode {
                    slot_utc: time::OffsetDateTime::UNIX_EPOCH,
                    slice: "ft8".into(),
                    mode: tdigi_core::decoder::Mode::Ft8,
                    dial_hz: 14_074_000,
                    df_hz: 1200,
                    snr_db: 0,
                    dt_s: 0.0,
                    message: format!("CQ K1ABC FN42 {i}"),
                    low_confidence: false,
                    off_air: None,
                    provenance: tdigi_core::decoder::Provenance::Replay,
                    js8: None,
                });
            }
            inner.state.spectrum_sequence = 1;
            inner.state.spectrum_produced = 1;
            inner.state.spectrum = Some(Arc::new(SpectrumFrame {
                session_id: 0,
                sequence: 1,
                epoch: 0,
                center_hz: 14_050_000,
                rate_hz: 240_000,
                dial_hz: 14_074_000,
                bins: vec![255; BINS],
            }));
        }
        let snapshot = controller.snapshot();
        let full = serde_json::to_vec(&snapshot).unwrap().len();
        let update = controller.updates(499, None);
        assert_eq!(update.records.len(), 1);
        assert!(Arc::ptr_eq(
            &update.records[0],
            snapshot.records.back().unwrap()
        ));
        let status = serde_json::to_value(&update.status).unwrap();
        assert!(status.get("records").is_none() && status.get("spectrum").is_none());
        let status_bytes = serde_json::to_vec(&status).unwrap().len();
        let delta_bytes = serde_json::to_vec(&update.records).unwrap().len();
        let frame_bytes = serde_json::to_vec(&update.spectrum).unwrap().len();
        assert!(full > 100_000 && status_bytes < 1000 && delta_bytes < 1000 && frame_bytes < 9000);
        println!(
            "500 records snapshot: {full} B; status: {status_bytes} B; delta: {delta_bytes} B; frame: {frame_bytes} B"
        );
        let unchanged = controller.updates(500, Some((0, 1)));
        assert!(unchanged.records.is_empty() && unchanged.spectrum.is_none());
        let catchup = controller.updates(490, Some((0, 1)));
        assert_eq!(
            catchup
                .records
                .iter()
                .map(|r| r.sequence)
                .collect::<Vec<_>>(),
            (491..=500).collect::<Vec<_>>()
        );
    }

    #[cfg(unix)]
    #[test]
    fn non_regular_config_does_not_block_close() {
        let temp = tempfile::tempdir().unwrap();
        let fifo = temp.path().join("config.yaml");
        assert!(
            std::process::Command::new("mkfifo")
                .arg(&fifo)
                .status()
                .unwrap()
                .success()
        );
        let controller = Controller::default();
        controller
            .start(fifo.clone(), None, temp.path().into(), true)
            .unwrap();
        wait_until(|| controller.snapshot().phase == Phase::Failed);
        assert!(
            controller
                .snapshot()
                .last_error
                .as_ref()
                .unwrap()
                .message
                .contains("not a regular config file")
        );
        controller
            .start(fifo, None, temp.path().into(), true)
            .unwrap();
        controller.close();
        // The worker may reject the FIFO before close() arrives; close keeps that Failed state.
        wait_until(|| matches!(controller.snapshot().phase, Phase::Idle | Phase::Failed));
        if controller.snapshot().phase == Phase::Failed {
            assert!(
                controller
                    .snapshot()
                    .last_error
                    .as_ref()
                    .unwrap()
                    .message
                    .contains("not a regular config file")
            );
        }
    }

    #[test]
    fn cancel_during_source_setup_and_reject_stale_stop() {
        let temp = tempfile::tempdir().unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let config = temp.path().join("receive.yaml");
        fs::write(
            &config,
            include_str!("../../../examples/m1-rtl-tcp.yaml").replace(
                "127.0.0.1:1234",
                &listener.local_addr().unwrap().to_string(),
            ),
        )
        .unwrap();
        let decoder = temp.path().join(discovery::BASENAME);
        fs::write(&decoder, []).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&decoder, fs::Permissions::from_mode(0o755)).unwrap();
        }

        let controller = Controller::default();
        let accepted = controller
            .start(
                config.clone(),
                Some(decoder.clone()),
                temp.path().into(),
                false,
            )
            .unwrap();
        let mut peer = None;
        wait_until(|| {
            if let Ok((socket, _)) = listener.accept() {
                peer = Some(socket);
            }
            peer.is_some()
        });
        assert_eq!(controller.snapshot().phase, Phase::Starting);
        assert!(
            controller
                .start(config.clone(), None, temp.path().into(), false)
                .is_err()
        );
        assert_eq!(controller.stop(accepted.session_id).phase, Phase::Stopping);
        controller.stop(accepted.session_id);
        wait_until(|| controller.snapshot().phase == Phase::Idle);
        drop(peer);

        let next = controller
            .start(config, Some(decoder), temp.path().into(), false)
            .unwrap();
        assert!(next.session_id > accepted.session_id);
        assert_eq!(controller.stop(accepted.session_id).phase, Phase::Starting);
        controller.close();
        wait_until(|| controller.snapshot().phase == Phase::Idle);
    }
}

#[cfg(test)]
mod picker_tests;
