use crate::{
    discovery,
    picker::{Applied, Capabilities, Catalog, Receiver, Requested, Scan, Selection},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, VecDeque},
    path::{Path, PathBuf},
    sync::{Arc, Condvar, Mutex, OnceLock},
    thread,
    time::{Duration, Instant},
};
#[cfg(test)]
use tdigi_core::spectrum::BINS;
use tdigi_core::{
    Cancel, Decode, Session, SessionStats,
    dxcc::CountryFile,
    session::{
        CentreRetune, CwRecord, Monitor, MonitorControl, ReceiveRecord, RfContext, SessionEvent,
        SessionProgress, SliceState, TextRecord, VfoState,
    },
};
use tdigi_core::{
    listen::VfoPlan,
    radio::CentreProvenance,
    reporter::{ParsedMessage, Receiver as ReportReceiver, Reporter, ReporterStatus},
    settings::{DurabilityUncertain, ReceivePlan, Settings, SettingsFile, WorkingFrequency},
    source::{
        SourceInfo,
        multi_kiwi::{ConnectionPhase, KiwiSliceStatus},
    },
    spectrum::{ScopeView, SpectrumMapping},
};
use time::format_description::well_known::Rfc3339;

mod warnings;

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
    #[serde(skip_serializing_if = "Option::is_none")]
    rf_context: Option<RfContext>,
    slot_utc: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    mark_start_utc: Option<String>,
    slice: String,
    mode: String,
    dial_hz: i64,
    df_hz: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    band: Option<&'static str>,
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
    parsed_message: Option<ParsedMessage>,
    #[serde(skip_serializing_if = "Option::is_none")]
    dx_info: Option<tdigi_core::dx_info::DxInfo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    low_confidence: Option<bool>,
    off_air: Option<bool>,
    provenance: &'static str,
}
impl Record {
    fn new(
        session_id: u64,
        sequence: u64,
        ordinal: u64,
        decode: Decode,
        parsed_message: Option<ParsedMessage>,
    ) -> Self {
        let df_hz = decode.rf_offset_hz();
        Self {
            session_id,
            sequence,
            ordinal,
            rf_context: None,
            slot_utc: decode.slot_utc.format(&Rfc3339).unwrap_or_default(),
            mark_start_utc: None,
            df_hz,
            slice: decode.slice,
            mode: decode.mode.to_string(),
            dial_hz: decode.dial_hz,
            band: decode
                .dial_hz
                .checked_add(df_hz)
                .and_then(|hz| u64::try_from(hz).ok())
                .and_then(tdigi_core::adif::band_from_hz),
            snr_db: Some(decode.snr_db),
            dt_s: Some(decode.dt_s),
            wpm: None,
            confidence: None,
            tone_hz: None,
            parsed_message,
            dx_info: None,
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
            rf_context: None,
            slot_utc: record.event.utc.format(&Rfc3339).unwrap_or_default(),
            mark_start_utc: None,
            slice: record.slice,
            mode: record.mode.to_string(),
            dial_hz: record.dial_hz,
            df_hz: i64::from(record.event.audio_hz) * if record.lower_sideband { -1 } else { 1 },
            band: None,
            snr_db: None,
            dt_s: None,
            wpm: None,
            confidence: None,
            tone_hz: None,
            segment: Some(record.segment),
            js8: None,
            fragment_index: Some(record.event.fragment_index),
            message: record.event.text,
            parsed_message: None,
            dx_info: None,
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
            rf_context: None,
            slot_utc: record.event.utc.format(&Rfc3339).unwrap_or_default(),
            mark_start_utc: record.event.mark_start_utc.format(&Rfc3339).ok(),
            slice: record.slice,
            mode: "CW".into(),
            dial_hz: record.dial_hz,
            df_hz: record.event.tone_hz.round() as i64 * if record.lower_sideband { -1 } else { 1 },
            band: None,
            snr_db: None,
            dt_s: None,
            wpm: Some(record.event.wpm),
            confidence: Some(record.event.confidence),
            tone_hz: Some(if record.lower_sideband {
                -record.event.tone_hz
            } else {
                record.event.tone_hz
            }),
            parsed_message: None,
            dx_info: None,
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

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListenRequest {
    receiver_id: String,
    session_id: u64,
    vfo_id: String,
    base_vfo_revision: u64,
    rf_epoch: u64,
    base_view_revision: Option<u64>,
    request_id: u64,
    enabled: bool,
    plan: VfoPlan,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Effective {
    source: &'static str,
    config_path: Option<PathBuf>,
    readback: &'static str,
    tci_transmit: bool,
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
    produced: u64,
    dial_hz: i64,
    epoch: u64,
    center_hz: i64,
    rate_hz: u32,
    bins: Vec<u8>,
    receiver_id: String,
    view_revision: u64,
    first_bin_hz: f64,
    bin_hz: f64,
    view_low_hz: f64,
    view_high_hz: f64,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub session_id: u64,
    pub sequence: u64,
    pub phase: Phase,
    config_revision: u64,
    plan_revision: u64,
    retuning: bool,
    decoding_paused: bool,
    swl_locked: bool,
    enabled_source_types: Vec<&'static str>,
    requested: Option<Requested>,
    session_requested: Option<Requested>,
    session_revision: Option<u64>,
    capabilities: Option<Capabilities>,
    effective: Option<Effective>,
    counters: Option<Counters>,
    decoded_records: u64,
    slice_states: BTreeMap<String, SliceState>,
    kiwi_slices: BTreeMap<usize, KiwiSliceStatus>,
    kiwi_spectra: BTreeMap<usize, Vec<u8>>,
    spectrum_produced: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    listen: Option<VfoState>,
    #[serde(skip_serializing_if = "Option::is_none")]
    listen_request_id: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    scope_view: Option<ScopeView>,
    pub spectrum_sequence: u64,
    pub last_error: Option<CommandError>,
}

impl Status {
    fn begin_multi_kiwi(
        &mut self,
        requested: Requested,
        config_path: Option<PathBuf>,
        decoder_path: PathBuf,
    ) {
        self.effective = Some(Effective {
            source: "webSdr",
            config_path,
            timing_source: "hostArrivalUtc",
            tci_transmit: false,
            readback: "requested",
            gain_db: None,
            rate_hz: requested.rate_hz,
            center_hz: requested.center_hz,
            offset_hz: requested.offset_hz,
            dial_hz: requested.dial_hz,
            decoder_path,
        });
        self.session_requested = Some(requested);
        self.listen = None;
        self.phase = Phase::Running;
        self.sequence += 1;
    }

    fn update_kiwi_slice(&mut self, mut status: KiwiSliceStatus) {
        use ConnectionPhase::{Connected, Connecting, Reconnecting};

        let (Some(plan), Some(effective)) = (&mut self.session_requested, &mut self.effective)
        else {
            return;
        };
        if plan.source != "webSdr" || effective.source != "webSdr" {
            return;
        }
        let connected = status.phase == Connected;
        if let Some(previous) = self.kiwi_slices.get(&status.id) {
            if status.receiver != previous.receiver || status.attempt < previous.attempt {
                return;
            }
            if status.attempt == previous.attempt
                && matches!(status.phase, Connecting | Reconnecting | Connected)
                && !matches!(previous.phase, Connecting | Reconnecting)
            {
                return;
            }
        }
        let prefix = format!("kiwi{}-", status.id + 1);
        if connected && !status.negotiated_slices.is_empty() {
            plan.replace_kiwi_slices(&prefix, status.center_hz, &status.negotiated_slices);
            status.negotiated_slices.clear();
        }
        // A failed open can already carry a new rate. Only the connected
        // primary receiver determines the live tuning readout.
        if status.id == 0 && connected {
            plan.rate_hz = status.rate_hz;
            plan.center_hz = status.center_hz;
            plan.offset_hz = plan.slices[0].offset_hz;
            plan.dial_hz = plan.slices[0].dial_hz;
            effective.rate_hz = plan.rate_hz;
            effective.center_hz = plan.center_hz;
            effective.offset_hz = plan.offset_hz;
            effective.dial_hz = plan.dial_hz;
        }
        for slice in &mut plan.slices {
            if slice.name.starts_with(&prefix) {
                slice.decoder_available = connected;
            }
        }
        if !connected {
            self.kiwi_spectra.remove(&status.id);
        }
        self.kiwi_slices.insert(status.id, status);
        self.sequence += 1;
    }
}

#[derive(Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    #[serde(flatten)]
    pub status: Status,
    #[serde(skip)]
    countries: Option<Arc<CountryFile>>,
    pub records: VecDeque<Arc<Record>>,
    pub spectrum: Option<Arc<SpectrumFrame>>,
    pub spectrum_history: VecDeque<Arc<SpectrumFrame>>,
    #[serde(skip)]
    audio_epoch: Option<u64>,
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
    fn track_audio_epoch(&mut self, vfo: &VfoState) {
        if vfo.session_id == self.session_id && vfo.receiver_id == "default" {
            self.audio_epoch = self.audio_epoch.max(Some(vfo.rf_epoch));
        }
    }

    #[cfg(test)]
    fn record_decode(&mut self, decode: Decode) {
        self.record_received(ReceiveRecord::Digital(decode));
    }

    #[cfg(test)]
    fn record_received(&mut self, record: ReceiveRecord) {
        let parsed = match &record {
            ReceiveRecord::Digital(decode) => ParsedMessage::from_decode(decode),
            _ => None,
        };
        self.record_received_at(record, None, parsed, "");
    }

    fn record_received_at(
        &mut self,
        record: ReceiveRecord,
        context: Option<RfContext>,
        parsed: Option<ParsedMessage>,
        own_grid: &str,
    ) {
        self.sequence += 1;
        self.decoded_records += 1;
        if self.records.len() == 500 {
            self.records.pop_front();
        }
        let mut record = match record {
            ReceiveRecord::Digital(decode) => Record::new(
                self.session_id,
                self.sequence,
                self.decoded_records,
                decode,
                parsed,
            ),
            ReceiveRecord::Text(record) => {
                Record::new_text(self.session_id, self.sequence, self.decoded_records, record)
            }
            ReceiveRecord::Cw(record) => {
                Record::new_cw(self.session_id, self.sequence, self.decoded_records, record)
            }
        };
        record.rf_context = context;
        if let Some(parsed) = &record.parsed_message {
            let countries = self
                .countries
                .get_or_insert_with(|| Arc::new(CountryFile::bundled()));
            record.dx_info = tdigi_core::dx_info::for_call(
                countries,
                &parsed.sender,
                parsed.grid.as_deref(),
                own_grid,
            );
        }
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
            plan_revision: 0,
            retuning: false,
            decoding_paused: false,
            swl_locked: true,
            enabled_source_types: tdigi_core::radio::registry::enabled_source_types(),
            requested: None,
            session_requested: None,
            session_revision: None,
            capabilities: None,
            effective: None,
            counters: None,
            decoded_records: 0,
            slice_states: BTreeMap::new(),
            kiwi_slices: BTreeMap::new(),
            kiwi_spectra: BTreeMap::new(),
            spectrum_produced: 0,
            listen: None,
            listen_request_id: None,
            scope_view: None,
            spectrum_sequence: 0,
            last_error: None,
        }
    }
}

fn decoder_for_slices(
    source: &tdigi_core::config::Source,
    slices: &[tdigi_core::config::Slice],
    resource: &Path,
    fallback: Option<&Path>,
    cancel: &Cancel,
) -> Result<PathBuf, CommandError> {
    if slices.iter().all(|slice| !slice.mode.is_jt9()) {
        // An expanded Kiwi passband can add FT8 or FT4. Find a candidate
        // without launching a probe or blocking JS8-only reception on jt9.
        if matches!(source, tdigi_core::config::Source::WebSdr { .. })
            && slices.iter().any(|slice| slice.mode.js8_speed().is_some())
        {
            let bundled = resource.join("decoders/ws").join(discovery::BASENAME);
            return Ok([bundled.as_path(), Path::new(discovery::BASENAME)]
                .into_iter()
                .chain(fallback.filter(|path| path.is_absolute()))
                .find_map(|path| tdigi_core::decoder::resolve_executable(path).ok())
                .unwrap_or_default());
        }
        return Ok(PathBuf::new());
    }
    discover_jt9(resource, fallback, cancel)
        .map_err(|e| CommandError::new("Decoder", e, Some("fallback")))
}

fn discover_jt9(
    resource: &Path,
    fallback: Option<&Path>,
    cancel: &Cancel,
) -> tdigi_core::Result<PathBuf> {
    discovery::discover(
        resource,
        std::env::var_os("PATH")
            .iter()
            .flat_map(std::env::split_paths),
        fallback,
        cancel,
    )
}

#[derive(Default)]
struct Inner {
    cluster: crate::spots::Feed,
    callsigns: tdigi_core::callsigns::Callsigns,
    state: Snapshot,
    catalog: Catalog,
    applied: Option<Applied>,
    probe: Option<Cancel>,
    progress: Option<Arc<SessionProgress>>,
    monitor: Option<MonitorControl>,
    radio_scope: Option<tdigi_core::radio::ic7760::scope::ScopeDisplay>,
    next_progress: Option<Instant>,
    cancel: Option<Cancel>,
    tci: Option<tdigi_core::radio::tci::Settings>,
    primary_capture: tdigi_core::session::CaptureWatch,
    ptt_provider: Option<Arc<dyn tdigi_core::radio::interfaces::PttProvider>>,
    closing: bool,
    null_audio: bool,
    settings_smoke: bool,

    pending_replay: Option<PathBuf>,
    settings_path: Option<PathBuf>,
    settings: Settings,
    settings_file: Option<SettingsFile>,
    settings_error: Option<String>,
    reporter: Reporter,
    reporter_revocation: u64,
    wsjtx: crate::wsjtx_udp::Broadcaster,
    writing_settings: bool,
    startup_done: bool,
    pending_band: Option<(Applied, Settings, Arc<OnceLock<PathBuf>>)>,
    failed_retune: bool,
    decoder_resource: PathBuf,
    decoder_fallback: Option<PathBuf>,
    verify_replay: bool,
}

impl Inner {
    fn monitor_control(&self, command: &'static str) -> Result<MonitorControl, CommandError> {
        self.monitor.clone().ok_or_else(|| {
            CommandError::new(command, "IQ controls unavailable. Tune on the radio.", None)
        })
    }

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

    fn save_settings(
        &mut self,
        mut candidate: Settings,
    ) -> Result<Option<CommandError>, CommandError> {
        if let Some(error) = &self.settings_error {
            return Err(CommandError::new("Config", error, None));
        }
        candidate.normalize_validate().map_err(settings_error)?;
        let result = self
            .settings_file
            .as_mut()
            .map_or(Ok(()), |file| file.save(candidate.clone()));
        let warning = match result {
            Ok(()) => None,
            Err(error) if error.is::<DurabilityUncertain>() => Some(settings_error(error)),
            Err(error) => return Err(settings_error(error)),
        };
        self.settings = candidate;
        self.failed_retune = false;
        self.configure_reporter()?;
        Ok(warning)
    }

    fn retain_failed_retune(&mut self) {
        if let Some((plan, candidate, _)) = self.pending_band.take() {
            self.settings = candidate;
            self.failed_retune = true;
            self.apply(plan);
        }
    }

    fn revoke_reporting(&mut self) -> Result<(), CommandError> {
        self.reporter.configure(None).map_err(settings_error)?;
        self.reporter_revocation = self.reporter_revocation.wrapping_add(1);
        self.settings.reporting.psk_reporter.revoke();
        self.state.config_revision += 1;
        self.state.sequence += 1;
        if let Some((_, candidate, _)) = &mut self.pending_band {
            candidate.reporting.psk_reporter.revoke();
        }
        Ok(())
    }

    fn configure_reporter(&mut self) -> Result<(), CommandError> {
        let config = if self.closing {
            None
        } else {
            crate::wsjtx_udp::Config::from_settings(&self.settings)
        };
        let enabling = config.is_some() && !self.wsjtx.status().enabled;
        self.wsjtx.configure(config);
        if enabling
            && self.state.phase == Phase::Running
            && let Some(session) = &self.state.session_requested
        {
            // While off, the worker can miss both Begin and the initial slice events.
            // Restore current state in session order before a decode can claim an ID.
            self.wsjtx.begin_session(session.source != "file");
            for requested in &session.slices {
                if let Some(slice) = self.state.slice_states.get(&requested.name)
                    && slice.session_id == self.state.session_id
                {
                    self.wsjtx
                        .on_event(&SessionEvent::SliceState(slice.clone()));
                }
            }
        }
        let station = &self.settings.station;
        self.cluster
            .configure(if !self.closing && self.settings.cluster.enabled {
                self.settings.cluster.login(&station.call).ok()
            } else {
                None
            });
        self.callsigns.set_station(&station.call);
        let consent = &self.settings.reporting.psk_reporter;
        let enabled = !self.closing && consent.eligible(station);
        self.reporter
            .configure(enabled.then(|| ReportReceiver {
                call: station.call.clone(),
                grid: station.grid.clone(),
                antenna: station.antenna.clone(),
            }))
            .map_err(settings_error)
    }

    fn save_apply(&mut self, plan: Applied, candidate: Settings) -> Result<(), CommandError> {
        let warning = self.save_settings(candidate)?;
        self.apply(plan);
        if let Some(warning) = warning {
            self.state.last_error = Some(warning.clone());
            return Err(warning);
        }
        Ok(())
    }
    fn apply(&mut self, plan: Applied) {
        use tdigi_core::config::Source::WebSdr;

        if self.state.phase == Phase::Failed
            && self.state.session_id == 0
            && let Some(error) = &self.state.last_error
            && error.field == Some("call")
        {
            self.state.phase = Phase::Idle;
            self.state.last_error = None;
        }
        let plan_key = |plan: &Applied| {
            serde_json::json!([
                plan.config.source,
                plan.config.slices,
                plan.config.depth,
                plan.decoder_fallback
            ])
        };
        if self.applied.as_ref().is_none_or(|old| {
            let password_changed = matches!(
                (&old.config.source, &plan.config.source),
                (WebSdr { password: old, .. }, WebSdr { password: new, .. }) if old != new
            );
            password_changed || plan_key(old) != plan_key(&plan)
        }) {
            self.state.plan_revision += 1;
        }
        self.state.requested = Some(plan.requested());
        self.state.capabilities = plan.capabilities.clone();
        self.applied = Some(plan);
        self.state.config_revision += 1;
        self.state.sequence += 1;
    }
}

pub struct ProbeReservation {
    controller: Controller,
    catalog: Catalog,
    js8_visible: bool,
    cancel: Cancel,
}

impl ProbeReservation {
    pub fn select(self, selection: Selection) -> Result<Status, CommandError> {
        let applied = Applied::select(selection, &self.catalog, self.js8_visible, &self.cancel)?;
        let mut inner = self.controller.0.lock().unwrap();
        if inner.closing {
            return Err(CommandError::new("Closing", "Window is closing", None));
        }
        let (applied, candidate) = select_runtime(&inner.settings, applied)?;
        inner.save_apply(applied, candidate)?;
        Ok(inner.state.status.clone())
    }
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
pub struct Controller(
    Arc<Mutex<Inner>>,
    Arc<Condvar>,
    Arc<Mutex<Option<tdigi_core::recording::Recording>>>,
);

pub struct Updates {
    pub status: Status,
    pub records: Vec<Arc<Record>>,
    pub spectrum: Option<Arc<SpectrumFrame>>,
    pub spectrum_frames: Vec<Arc<SpectrumFrame>>,
}

fn save_preferences(
    file: &mut SettingsFile,
    mut candidate: Settings,
    failed_retune: bool,
) -> tdigi_core::Result<()> {
    // A failed band stays editable for retry. Preference changes keep the saved receiver.
    if failed_retune {
        candidate.source = file.settings.source.clone();
        candidate.receive_plan = file.settings.receive_plan.clone();
    }
    file.save(candidate)
}

fn no_selection() -> CommandError {
    CommandError::new(
        "Config",
        "Choose a receive source in Settings",
        Some("source"),
    )
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsView {
    revision: u64,
    settings: Settings,
    #[cfg(feature = "soapy")]
    soapy_model: Option<tdigi_core::source::soapy::ReceiverModel>,
    working_frequencies: Vec<WorkingFrequency>,
    default_working_frequencies: Vec<WorkingFrequency>,
    clock_sync: &'static str,
    clock_observed_utc: String,
    audio_devices: Vec<AudioDevice>,
    reporter: ReporterStatus,
    wsjtx: crate::wsjtx_udp::WsjtxStatus,
    error: Option<String>,
}

#[derive(Serialize)]
struct AudioDevice {
    id: String,
    label: String,
}

#[cfg(any(feature = "audio-output", test))]
struct PlaybackScan {
    deadline: Instant,
    devices: Mutex<Option<Vec<(String, String)>>>,
    ready: Condvar,
}

#[cfg(any(feature = "audio-output", test))]
impl PlaybackScan {
    // Startup and the settings drawer may refresh together. Share their
    // device list and deadline, even if a native call outlives both views.
    fn request(
        slot: &'static Mutex<Option<Arc<Self>>>,
        timeout: Duration,
        enumerate: impl FnOnce() -> Vec<(String, String)> + std::panic::UnwindSafe + Send + 'static,
    ) -> Option<Arc<Self>> {
        let mut active = slot.lock().unwrap();
        if let Some(scan) = active.as_ref() {
            return Some(Arc::clone(scan));
        }
        let scan = Arc::new(Self {
            deadline: Instant::now() + timeout,
            devices: Mutex::new(None),
            ready: Condvar::new(),
        });
        thread::Builder::new()
            .name("playback-outputs".into())
            .spawn(move || {
                let devices = std::panic::catch_unwind(enumerate).unwrap_or_default();
                let scan = slot.lock().unwrap().take().unwrap();
                if Instant::now() < scan.deadline {
                    *scan.devices.lock().unwrap() = Some(devices);
                    scan.ready.notify_all();
                }
            })
            .ok()?;
        *active = Some(Arc::clone(&scan));
        Some(scan)
    }

    fn devices(self: Arc<Self>) -> Vec<(String, String)> {
        let devices = self.devices.lock().unwrap();
        let remaining = self.deadline.saturating_duration_since(Instant::now());
        let (devices, _) = self
            .ready
            .wait_timeout_while(devices, remaining, |d| d.is_none())
            .unwrap();
        devices.clone().unwrap_or_default()
    }
}

fn settings_error(error: impl ToString) -> CommandError {
    let message = error.to_string();
    let field = if message.starts_with("WSJT-X UDP") {
        "wsjtx_udp"
    } else if message.to_lowercase().contains("grid") || message.to_lowercase().contains("locator")
    {
        "grid"
    } else if message.to_lowercase().contains("call") {
        "call"
    } else if message.to_lowercase().contains("frequency")
        || message.to_lowercase().contains("dial")
    {
        "working_frequencies"
    } else {
        "settings"
    };
    CommandError::new("Config", message, Some(field))
}

fn selected_band(settings: &Settings, dial: i64) -> Option<u16> {
    tdigi_core::bands::PRESETS
        .iter()
        .find(|band| {
            settings
                .effective_rows(settings.station.iaru_region, band.meters)
                .iter()
                .any(|row| row.dial_hz == dial)
                || Settings::default()
                    .effective_rows(settings.station.iaru_region, band.meters)
                    .iter()
                    .any(|row| row.dial_hz == dial)
        })
        .map(|band| band.meters)
}

fn select_runtime(settings: &Settings, plan: Applied) -> Result<(Applied, Settings), CommandError> {
    if let Some(mut candidate) = plan.imported_settings.clone() {
        candidate.decode.fallback_path = settings.decode.fallback_path.clone();
        return Ok((plan.with_settings(&candidate)?, candidate));
    }
    let mut candidate = settings.clone();
    if tdigi_core::radio::registry::usb_audio::native_model(&plan.config.source)
        == Some(tdigi_core::radio::native::Model::XieguG90)
    {
        candidate.transmit.enabled = false;
        candidate.transmit.ptt = None;
    }
    candidate.imported_config = None;
    let dial = plan.requested().dial_hz;
    if plan.config.source.is_live()
        && !matches!(&plan.config.source, tdigi_core::config::Source::Driver { driver, .. } if matches!(driver.as_str(), "usbAudio" | "smartsdr" | "tci" | "ic7760-iq"))
        && let Some(meters) = selected_band(&candidate, dial)
    {
        candidate
            .set_band(plan.config.source.clone(), meters)
            .map_err(settings_error)?;
    } else {
        let depth = candidate.decode.depth;
        candidate.replace_runtime(plan.config.clone());
        candidate.decode.depth = depth;
    }
    Ok((plan.with_settings(&candidate)?, candidate))
}

fn clock_sync() -> &'static str {
    #[cfg(target_os = "linux")]
    {
        // busctl's own timeout bounds the D-Bus transaction; no timing
        // inference is made from received messages.
        let result = std::process::Command::new("busctl")
            .args([
                "--timeout=2s",
                "get-property",
                "org.freedesktop.timedate1",
                "/org/freedesktop/timedate1",
                "org.freedesktop.timedate1",
                "NTPSynchronized",
            ])
            .output();
        if let Ok(result) = result
            && result.status.success()
        {
            match String::from_utf8_lossy(&result.stdout).trim() {
                "b true" => return "synchronized",
                "b false" => return "unsynchronized",
                _ => {}
            }
        }
    }
    "unavailable"
}

#[cfg(feature = "audio-output")]
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct TransmitTarget {
    pub mode: tdigi_core::decoder::Mode,
    pub dial_hz: u64,
    pub config_revision: u64,
    pub session_id: u64,
    pub rf_epoch: u64,
}

#[cfg(feature = "audio-output")]
pub struct TransmitContext {
    pub settings: Settings,
    pub target: TransmitTarget,
    pub tci: Option<tdigi_core::radio::tci::Settings>,
    pub provider: Option<Arc<dyn tdigi_core::radio::interfaces::PttProvider>>,
    pub receiver_cancel: Cancel,
    pub encoder: PathBuf,
}

impl Controller {
    #[cfg(feature = "audio-output")]
    pub fn transmit_context(
        &self,
        revision: u64,
        session_id: u64,
        mode: tdigi_core::decoder::Mode,
    ) -> Result<TransmitContext, CommandError> {
        use tdigi_core::{
            session::SlicePhase, source::multi_kiwi::ConnectionPhase, transmit::text,
        };

        let inner = self.0.lock().unwrap();
        let state = &inner.state;
        let unavailable = || CommandError::new("Transmit", text::RECEIVER_UNAVAILABLE, None);
        if inner.closing
            || inner.radio_scope.is_some()
            || state.config_revision != revision
            || state.session_id != session_id
            || state.phase != Phase::Running
            || state.retuning
            || state.decoding_paused
            || state.session_revision != Some(state.plan_revision)
            || inner.writing_settings
            || inner.probe.is_some()
        {
            return Err(unavailable());
        }
        let cancel = inner
            .cancel
            .as_ref()
            .filter(|cancel| !cancel.is_cancelled())
            .and_then(|_| inner.primary_capture.current())
            .ok_or_else(unavailable)?;
        let effective = state.effective.as_ref().ok_or_else(unavailable)?;
        if effective.source == "ic7760-iq" {
            return Err(unavailable());
        }
        let request = state.session_requested.as_ref().ok_or_else(unavailable)?;
        let dial = effective.dial_hz;
        use tdigi_core::settings::TransmitPtt;
        let matched = match (effective.readback, &inner.settings.transmit.ptt) {
            ("ic705", Some(TransmitPtt::Ic705))
            | ("xiegu-g90", Some(TransmitPtt::XieguG90 { .. })) => true,
            ("nativeCat" | "ic705" | "xiegu-g90", _)
            | (_, Some(TransmitPtt::XieguG90 { .. } | TransmitPtt::Ic705)) => false,
            _ => true,
        };
        if !matched {
            return Err(CommandError::new(
                "Transmit",
                tdigi_core::transmit::text::PTT_UNAVAILABLE,
                None,
            ));
        }
        if effective.source == "openhpsdr"
            && (!matches!(
                inner.settings.transmit.ptt,
                Some(tdigi_core::settings::TransmitPtt::Openhpsdr)
            ) || effective.center_hz != dial
                || !inner.state.session_requested.as_ref().is_some_and(|r| {
                    r.slices.iter().any(|s| {
                        s.mode == mode.to_string() && s.offset_hz == 0 && s.decoder_available
                    })
                }))
        {
            return Err(CommandError::new(
                "Transmit",
                tdigi_core::transmit::text::PTT_UNAVAILABLE,
                None,
            ));
        }
        let primary = request.slices.first().ok_or_else(unavailable)?;
        if !request.live
            || request.source != effective.source
            || request.dial_hz != dial
            || primary.dial_hz != dial
            || !primary.decoder_available
        {
            return Err(unavailable());
        }
        if !mode.is_jt9() && !crate::transmit_session::supports_digital(mode, &inner.settings) {
            return Err(CommandError::new("Transmit", text::UNSUPPORTED_MODE, None));
        }
        // Multi-Kiwi flattens several independent receivers into one slice list.
        // Only the primary socket and its current connection can authorize TX.
        let (receiver, rf_epoch) = if state.kiwi_slices.is_empty() {
            let epoch = match &state.listen {
                Some(vfo) if vfo.receiver_id == "default" && vfo.session_id == session_id => {
                    vfo.rf_epoch
                }
                None => state.audio_epoch.ok_or_else(unavailable)?,
                _ => return Err(unavailable()),
            };
            ("default", epoch)
        } else {
            let primary = state
                .kiwi_slices
                .get(&0)
                .filter(|primary| {
                    request.source == "webSdr"
                        && primary.phase == ConnectionPhase::Connected
                        && primary.center_hz == effective.center_hz
                })
                .ok_or_else(unavailable)?;
            ("kiwi1", primary.attempt)
        };
        let mode_name = mode.to_string();
        if !request.slices.iter().any(|slice| {
            slice.decoder_available
                && slice.dial_hz == dial
                && slice.mode == mode_name
                && (receiver == "default" || slice.name.starts_with("kiwi1-"))
                && state.slice_states.get(&slice.name).is_some_and(|capture| {
                    capture.phase == SlicePhase::Capturing
                        && capture.receiver_id == receiver
                        && capture.session_id == session_id
                        && capture.rf_epoch == rf_epoch
                        && capture.dial_hz == dial
                        && capture.mode == mode
                })
        }) {
            return Err(unavailable());
        }
        if matches!(effective.source, "ic7760" | "usbAudio" | "usbIq")
            && effective.center_hz != dial
        {
            return Err(CommandError::new("Transmit", text::BAND_UNAVAILABLE, None));
        }
        if !tdigi_core::settings::transmit_band_allowed(
            inner.settings.station.iaru_region,
            dial,
            inner.settings.transmit.offset_hz,
        ) {
            return Err(CommandError::new("Transmit", text::BAND_UNAVAILABLE, None));
        }
        Ok(TransmitContext {
            settings: inner.settings.clone(),
            target: TransmitTarget {
                mode,
                dial_hz: dial as u64,
                config_revision: revision,
                session_id,
                rf_epoch,
            },
            tci: inner.tci,
            provider: inner.ptt_provider.clone(),
            receiver_cancel: cancel,
            encoder: effective.decoder_path.clone(),
        })
    }

    pub fn tci_cat(
        &self,
        session_id: u64,
        frequency: Option<u64>,
        modulation: Option<String>,
    ) -> Result<(u64, String), CommandError> {
        use tdigi_core::radio::{interfaces::RigControl, tci::Client};
        let unavailable = || {
            CommandError::new(
                "TCI",
                tdigi_core::transmit::text::RECEIVER_UNAVAILABLE,
                None,
            )
        };
        let (settings, cancel) = {
            let inner = self.0.lock().unwrap();
            if inner.closing
                || inner.state.phase != Phase::Running
                || inner.state.session_id != session_id
            {
                return Err(unavailable());
            }
            (
                inner.tci.ok_or_else(unavailable)?,
                inner.cancel.clone().ok_or_else(unavailable)?,
            )
        };
        let error = |e: tdigi_core::Error| CommandError::new("TCI", e, None);
        let mut cat = Client::connect(settings, &cancel).map_err(error)?;
        if frequency.is_some() || modulation.is_some() {
            if cat.state().map_err(error)?.ptt != Some(false) || cancel.is_cancelled() {
                return Err(unavailable());
            }
            if let Some(hz) = frequency {
                cat.set_frequency(hz).map_err(error)?;
            }
            if let Some(mode) = modulation {
                if cancel.is_cancelled() {
                    return Err(unavailable());
                }
                cat.set_mode(&mode).map_err(error)?;
            }
        }
        let state = cat.state().map_err(error)?;
        Ok((state.frequency_hz, state.mode))
    }

    pub fn new(pending_replay: Option<PathBuf>) -> Self {
        Self(
            Arc::new(Mutex::new(Inner {
                pending_replay,
                ..Inner::default()
            })),
            Arc::default(),
            Arc::default(),
        )
    }

    pub fn recording(
        &self,
        enabled: Option<bool>,
        raw: bool,
    ) -> tdigi_core::Result<Option<(u64, u64)>> {
        use tdigi_core::recording::{Recording, default_root};
        let mut active = self.2.lock().unwrap();
        if (enabled == Some(false) || active.as_ref().is_some_and(Recording::failed))
            && let Some(mut session) = active.take()
        {
            session.stop()?;
        }
        if enabled == Some(true) && active.is_none() {
            let (config, radio, grid) = {
                let inner = self.0.lock().unwrap();
                if inner.state.phase != Phase::Running {
                    return Err("Start receive before recording".into());
                }
                let config = inner
                    .applied
                    .as_ref()
                    .ok_or("No active receive plan")?
                    .config
                    .clone();
                if raw && config.source.requires_zero_offset() {
                    return Err("Raw IQ is unavailable for audio input".into());
                }
                let radio =
                    inner
                        .state
                        .effective
                        .as_ref()
                        .map(|active| tdigi_core::recording::Radio {
                            center_hz: active.center_hz,
                            rate_hz: active.rate_hz,
                            gain_db: active.gain_db,
                        });
                (config, radio, inner.settings.station.grid.clone())
            };
            *active = Some(Recording::start(
                &default_root()?,
                &config,
                radio,
                grid,
                raw,
            )?);
        }
        Ok(active
            .as_ref()
            .map(|r| (r.started.elapsed().as_secs(), r.dropped())))
    }

    pub fn with_replay_verification(self, enabled: bool) -> Self {
        self.0.lock().unwrap().verify_replay = enabled;
        self
    }

    pub fn with_null_audio(self, enabled: bool) -> Self {
        self.0.lock().unwrap().null_audio = enabled;
        self
    }

    pub fn with_settings_smoke(self, enabled: bool) -> Self {
        self.0.lock().unwrap().settings_smoke = enabled;
        self
    }

    pub fn with_offline_reporter(self, offline: bool) -> Self {
        if offline {
            self.0.lock().unwrap().reporter = Reporter::offline();
        }
        self
    }

    pub fn set_countries(&self, countries: Arc<CountryFile>) {
        self.0.lock().unwrap().state.countries = Some(countries);
    }

    pub fn set_loopback_reporter(&self, endpoint: std::net::SocketAddr) -> tdigi_core::Result<()> {
        self.0.lock().unwrap().reporter = Reporter::loopback(endpoint)?;
        Ok(())
    }

    pub fn spots(&self) -> (Arc<Mutex<crate::spots::State>>, String, u64) {
        let inner = self.0.lock().unwrap();
        (
            inner.cluster.state.clone(),
            inner.settings.station.grid.clone(),
            inner.state.config_revision,
        )
    }

    #[cfg(feature = "audio-output")]
    pub(crate) fn observed_js8_slot(
        &self,
        target: TransmitTarget,
        request: &tdigi_core::transmit::digital::Request,
    ) -> Option<String> {
        let partner = crate::digital::js8_partner(request)?;
        let (speed, _) = target.mode.js8_speed()?;
        let inner = self.0.lock().unwrap();
        inner.state.records.iter().rev().find_map(|record| {
            let meta = record.js8.as_ref()?;
            let frame = meta.frames.last()?;
            let rf = record.rf_context.as_ref()?;
            (record.session_id == target.session_id
                && rf.session_id == target.session_id
                && rf.rf_epoch == target.rf_epoch
                && rf.receiver_id == "default"
                && record.provenance == "live"
                && record.off_air != Some(true)
                && record.dial_hz == request.dial_hz
                && record.low_confidence == Some(false)
                && meta.complete
                && meta
                    .sender
                    .as_ref()
                    .is_some_and(|s| s.eq_ignore_ascii_case(partner))
                && frame.speed == speed
                && !frame.low_confidence)
                .then(|| frame.slot_utc.clone())
        })
    }

    pub fn digital_settings(&self, revision: u64) -> Result<Settings, &'static str> {
        let inner = self.0.lock().unwrap();
        if inner.closing || inner.writing_settings || inner.state.config_revision != revision {
            return Err(tdigi_core::transmit::text::STOPPED);
        }
        Ok(inner.settings.clone())
    }

    pub fn settings_view(&self) -> SettingsView {
        #[cfg(feature = "audio-output")]
        let outputs = || {
            static SLOT: Mutex<Option<Arc<PlaybackScan>>> = Mutex::new(None);
            PlaybackScan::request(&SLOT, Duration::from_secs(1), crate::audio::output_devices)
                .map(PlaybackScan::devices)
                .unwrap_or_default()
        };
        #[cfg(not(feature = "audio-output"))]
        let outputs = Vec::new;
        self.settings_view_with(outputs, clock_sync)
    }

    fn settings_view_with(
        &self,
        outputs: impl FnOnce() -> Vec<(String, String)>,
        clock_sync: impl FnOnce() -> &'static str,
    ) -> SettingsView {
        let test_devices = self.0.lock().unwrap().settings_smoke;
        let mut audio_devices = vec![AudioDevice {
            id: "default".into(),
            label: "Default".into(),
        }];
        if test_devices {
            audio_devices.extend([
                AudioDevice {
                    id: "smoke-null".into(),
                    label: "Test null output".into(),
                },
                AudioDevice {
                    id: "smoke-disconnected".into(),
                    label: "Test disconnected output".into(),
                },
            ]);
        } else {
            audio_devices.extend(
                outputs()
                    .into_iter()
                    .map(|(id, label)| AudioDevice { id, label }),
            );
        }
        let clock_sync = if test_devices {
            "unavailable"
        } else {
            clock_sync()
        };
        let inner = self.0.lock().unwrap();
        let all_rows = |settings: &Settings| {
            (1..=3)
                .flat_map(|region| {
                    tdigi_core::bands::PRESETS
                        .iter()
                        .flat_map(move |band| settings.effective_rows(region, band.meters))
                })
                .collect()
        };
        SettingsView {
            revision: inner.state.config_revision,
            settings: inner.settings.clone(),
            #[cfg(feature = "soapy")]
            soapy_model: inner.applied.as_ref().and_then(Applied::soapy_model),
            working_frequencies: all_rows(&inner.settings),
            default_working_frequencies: all_rows(&Settings::default()),
            clock_sync,
            clock_observed_utc: time::OffsetDateTime::now_utc()
                .format(&Rfc3339)
                .expect("UTC timestamp"),
            audio_devices,
            reporter: inner.reporter.status(),
            wsjtx: inner.wsjtx.status(),
            error: inner.settings_error.clone(),
        }
    }

    pub fn callsigns(&self) -> tdigi_core::callsigns::Callsigns {
        self.0.lock().unwrap().callsigns.clone()
    }

    pub fn qrz_enabled(&self) -> bool {
        let inner = self.0.lock().unwrap();
        !inner.closing && inner.settings.reporting.qrz_upload
    }

    /// Announce a logged contact to WSJT-X UDP listeners (types 5 and 12).
    /// Blank My Call / My Grid are filled from Station Details.
    pub fn log_qso(
        &self,
        mut qso: tdigi_core::wsjt_udp::logged::LoggedQso,
        manual: bool,
    ) -> Result<(), CommandError> {
        let inner = self.0.lock().unwrap();
        if qso.my_call.trim().is_empty() {
            qso.my_call = inner.settings.station.call.clone();
        }
        if qso.my_grid.trim().is_empty() {
            qso.my_grid = inner.settings.station.grid.clone();
        }
        qso.dx_call = qso.dx_call.trim().to_ascii_uppercase();
        qso.validate()
            .map_err(|e| CommandError::new("Config", e, Some("qso")))?;
        inner.callsigns.remember(&qso.dx_call);
        inner.callsigns.remember(&qso.my_call);
        let upload = manual || inner.settings.reporting.qrz_upload;
        let announce = if inner.settings.reporting.wsjtx_udp.enabled || !upload {
            inner
                .wsjtx
                .log_qso(qso.clone())
                .map_err(|e| CommandError::new("Config", e, Some("wsjtx_udp")))
        } else {
            Ok(())
        };
        drop(inner);
        if upload {
            tdigi_core::qrz::Outbox::log(&qso, manual)
                .map_err(|e| CommandError::new("Config", e, Some("qrz")))?;
        }
        announce
    }

    pub fn revoke_reporting(&self) -> Result<(), CommandError> {
        let mut inner = self.0.lock().unwrap();
        inner.revoke_reporting()?;
        // Close the gate first, but do not acknowledge durable revocation
        // until Apply has returned the file to us.
        // Let the paused Apply test observe the closed gate under this mutex.
        #[cfg(test)]
        self.1.notify_all();
        while inner.writing_settings {
            inner = self.1.wait(inner).unwrap();
        }
        if inner.settings.reporting.psk_reporter.enabled {
            inner.revoke_reporting()?;
        }
        let candidate = inner.settings.clone();
        let failed_retune = inner.failed_retune;
        if let Some(file) = &mut inner.settings_file {
            save_preferences(file, candidate, failed_retune).map_err(settings_error)?;
        } else if inner.settings_path.is_some() {
            return Err(settings_error(
                inner
                    .settings_error
                    .as_deref()
                    .unwrap_or("No settings file to reload"),
            ));
        }
        Ok(())
    }

    pub fn reload_settings(&self) -> Result<(), CommandError> {
        let probe = self.reserve_probe(None)?;
        let (path, previous) = {
            let inner = self.0.lock().unwrap();
            let path = inner
                .settings_path
                .clone()
                .ok_or_else(|| settings_error("No settings file to reload"))?;
            (
                path,
                inner
                    .settings_file
                    .as_ref()
                    .and_then(SettingsFile::desktop_document),
            )
        };
        let mut file = SettingsFile::load_desktop(&path, previous).map_err(settings_error)?;
        let applied = if file.settings.source.is_some() {
            Some(Applied::from_settings(&file.settings, &probe.cancel)?)
        } else {
            None
        };
        let mut inner = self.0.lock().unwrap();
        if inner.closing {
            return Err(settings_error("Window is closing"));
        }
        let mut candidate = file.settings.clone();
        // Reloading another writer must not grant consent on this instance.
        if candidate.reporting.psk_reporter.enabled
            && !inner
                .settings
                .reporting
                .psk_reporter
                .eligible(&candidate.station)
        {
            candidate.reporting.psk_reporter.revoke();
            file.save(candidate.clone()).map_err(settings_error)?;
        }
        inner.settings_file = Some(file);
        inner.settings_error = None;
        inner.settings = candidate;
        inner.failed_retune = false;
        inner.configure_reporter()?;
        if let Some(plan) = applied {
            inner.apply(plan);
        } else {
            if inner.applied.take().is_some() {
                inner.state.plan_revision += 1;
            }
            inner.state.requested = None;
            inner.state.capabilities = None;
            inner.state.config_revision += 1;
            inner.state.sequence += 1;
        }
        Ok(())
    }

    pub fn apply_settings(&self, revision: u64, candidate: Settings) -> Result<(), CommandError> {
        self.apply_settings_with(revision, candidate, || {})
    }

    fn apply_settings_with(
        &self,
        revision: u64,
        mut candidate: Settings,
        before_write: impl FnOnce(),
    ) -> Result<(), CommandError> {
        let mut inner = self.0.lock().unwrap();
        // Revocation invalidates earlier drafts even if this Apply later fails.
        // Check this draft against the revision it saw before revocation.
        let stale = revision != inner.state.config_revision;
        let revoking = !candidate.reporting.psk_reporter.enabled
            && (inner.settings.reporting.psk_reporter.enabled || inner.probe.is_some());
        if revoking {
            inner.revoke_reporting()?;
        }
        if stale || inner.closing || inner.probe.is_some() || inner.state.retuning {
            if revoking {
                return Err(settings_error(
                    "PSK Reporter disabled locally; settings not saved because the profile changed or is busy",
                ));
            }
            return Err(CommandError::new(
                "StaleRevision",
                "Settings changed. Refresh the source selection.",
                Some("expectedRevision"),
            ));
        }
        // The drawer can change preferences but cannot substitute an
        // unprobed source or alter the explicitly imported plan.
        let previous = &inner.settings;
        if candidate.station.call.trim().to_ascii_uppercase() != previous.station.call
            || !candidate
                .station
                .grid
                .eq_ignore_ascii_case(&previous.station.grid)
        {
            candidate.reporting.psk_reporter.enabled = false;
        }
        if !candidate.reporting.psk_reporter.enabled {
            candidate.reporting.psk_reporter.revoke();
        } else {
            candidate.reporting.psk_reporter.confirmed_call =
                candidate.station.call.trim().to_ascii_uppercase();
            candidate.reporting.psk_reporter.confirmed_grid = candidate.station.grid.clone();
        }
        candidate.source = inner.settings.source.clone();
        candidate.receive_plan = inner.settings.receive_plan.clone();
        candidate.imported_config = inner.settings.imported_config.clone();
        candidate.decode.fallback_path = inner.settings.decode.fallback_path.clone();
        candidate.normalize_validate().map_err(settings_error)?;
        if candidate.station.call != inner.settings.station.call
            && !candidate.station.call.is_empty()
            && !tdigi_core::reporter::valid_call(&candidate.station.call)
        {
            return Err(settings_error("My Call: invalid amateur callsign"));
        }
        let previous = serde_json::to_value(&inner.settings).expect("serializable settings");
        let next = serde_json::to_value(&candidate).expect("serializable settings");
        let requires_idle = ["working_frequencies", "audio"]
            .iter()
            .any(|key| previous[key] != next[key])
            || inner.settings.decode.depth != candidate.decode.depth
            || inner.settings.decode.fallback_path != candidate.decode.fallback_path
            || inner.settings.decode.hidden_modes != candidate.decode.hidden_modes
            || previous["station"]["iaru_region"] != next["station"]["iaru_region"];
        if requires_idle {
            inner.idle(None)?;
        }
        let applied = match (&inner.applied, &candidate.source) {
            (Some(plan), _) => Some(plan.with_settings(&candidate)?),
            // An invalid saved My Call can leave startup without a plan to update.
            (None, Some(tdigi_core::config::Source::WebSdr { .. })) => {
                Some(Applied::from_settings(&candidate, &Cancel::new())?)
            }
            (None, _) => None,
        };
        if let Some(error) = &inner.settings_error {
            return Err(settings_error(error));
        }
        // Reserve the configuration revision, then let the event consumer run
        // while the filesystem performs durable replacement.
        inner.probe = Some(Cancel::new());
        let revocation = inner.reporter_revocation;
        let failed_retune = inner.failed_retune;
        inner.writing_settings = true;
        let mut file = inner.settings_file.take();
        drop(inner);
        before_write();
        let mut save = |settings: &Settings| {
            file.as_mut().map_or(Ok(()), |file| {
                save_preferences(file, settings.clone(), failed_retune)
            })
        };
        let mut result = save(&candidate);
        let committed = result.is_ok()
            || result
                .as_ref()
                .is_err_and(|error| error.is::<DurabilityUncertain>());
        let mut inner = self.0.lock().unwrap();
        if committed && revocation != inner.reporter_revocation {
            // A revoke arriving during the write wins over that write.
            candidate.reporting.psk_reporter.revoke();
            result = save(&candidate);
        }
        if !committed
            && revocation != inner.reporter_revocation
            && let Err(error) = save(&inner.settings)
        {
            inner.state.last_error = Some(settings_error(format!(
                "PSK Reporter disabled locally; settings not saved: {error}"
            )));
        }
        inner.probe = None;
        inner.settings_file = file;
        inner.writing_settings = false;
        self.1.notify_all();
        if committed {
            inner.settings = candidate;
            let reporter_result = inner.configure_reporter();
            if let Some(plan) = applied {
                inner.apply(plan);
            } else {
                inner.state.config_revision += 1;
                inner.state.sequence += 1;
            }
            reporter_result?;
        }
        result.map_err(settings_error)
    }

    pub fn tune_radio_scope(
        &self,
        session_id: u64,
        view_revision: u64,
        hz: u64,
    ) -> Result<Status, CommandError> {
        let inner = self.0.lock().unwrap();
        let state = &inner.state;
        let Some(display) = inner.radio_scope.as_ref().filter(|_| {
            !inner.closing
                && state.phase == Phase::Running
                && session_id == state.session_id
                && state
                    .spectrum
                    .as_ref()
                    .is_some_and(|frame| frame.view_revision == view_revision)
        }) else {
            return Err(CommandError::new("Scope", "Radio scope unavailable.", None));
        };
        display
            .request_tune(view_revision, hz)
            .map_err(|e| CommandError::new("Scope", e, None))?;
        Ok(state.status.clone())
    }

    fn refresh_progress(inner: &mut Inner) {
        let state = &mut inner.state;
        if state.phase == Phase::Running
            && let Some(display) = &inner.radio_scope
            && let Some(dial_hz) = state.effective.as_ref().map(|e| e.dial_hz)
            && let Some((view_revision, row)) = display.take_row(dial_hz as u64)
        {
            let span = row.high_hz - row.low_hz;
            state.spectrum_sequence += 1;
            state.spectrum_produced += 1;
            state.spectrum = Some(Arc::new(SpectrumFrame {
                session_id: state.session_id,
                sequence: state.spectrum_sequence,
                produced: state.spectrum_produced,
                dial_hz,
                epoch: state.audio_epoch.unwrap_or_default(),
                center_hz: row.low_hz + span / 2,
                rate_hz: span as u32,
                receiver_id: "default".into(),
                view_revision,
                first_bin_hz: row.low_hz as f64,
                bin_hz: span as f64 / (row.amplitudes.len() - 1) as f64,
                view_low_hz: row.low_hz as f64,
                view_high_hz: row.high_hz as f64,
                bins: row.amplitudes,
            }));
        }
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

    #[cfg(any(test, feature = "audio-output"))]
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
            js8_visible: inner
                .settings
                .decode
                .visible(tdigi_core::decoder::Mode::Js8),
            cancel,
        })
    }

    pub fn list_sources(&self) -> Result<Scan, CommandError> {
        let mut probe = self.reserve_probe(None)?;
        let scan = probe.catalog.scan(&probe.cancel);
        self.0.lock().unwrap().catalog = std::mem::take(&mut probe.catalog);
        scan
    }

    #[cfg(test)]
    pub fn select_source(
        &self,
        revision: u64,
        selection: Selection,
    ) -> Result<Status, CommandError> {
        self.reserve_selection(revision)?.select(selection)
    }

    pub fn reserve_selection(&self, revision: u64) -> Result<ProbeReservation, CommandError> {
        self.reserve_probe(Some(revision))
    }

    #[cfg(test)]
    pub fn set_receiver(&self, revision: u64, receiver: Receiver) -> Result<Status, CommandError> {
        let fallback = self
            .0
            .lock()
            .unwrap()
            .applied
            .as_ref()
            .and_then(|plan| plan.decoder_fallback.clone());
        self.set_receiver_with_fallback(revision, receiver, fallback)
    }

    pub fn set_receiver_with_fallback(
        &self,
        revision: u64,
        receiver: Receiver,
        fallback: Option<PathBuf>,
    ) -> Result<Status, CommandError> {
        let mut inner = self.0.lock().unwrap();
        inner.idle(Some(revision))?;
        let old = inner.applied.as_ref().ok_or_else(no_selection)?;
        let mut candidate = inner.settings.clone();
        let dial = receiver
            .center_hz
            .checked_add(receiver.offset_hz)
            .ok_or_else(|| settings_error("Invalid dial frequency"))?;
        let band = if old.config.source.is_live()
            && matches!(candidate.receive_plan, Some(ReceivePlan::Band { .. }))
        {
            selected_band(&candidate, dial)
        } else {
            None
        };
        candidate.decode.fallback_path = fallback;
        let applied = if matches!(candidate.receive_plan, Some(ReceivePlan::Kiwi { .. })) {
            if receiver.center_hz != old.requested().center_hz
                || receiver.offset_hz != old.requested().offset_hz
                || receiver.rate_hz != old.requested().rate_hz
            {
                return Err(settings_error(
                    "Use a band or mode button to tune this receiver.",
                ));
            }
            old.with_settings(&candidate)?
        } else if let Some(meters) = band {
            let source = old.source_at(
                receiver.rate_hz,
                receiver.center_hz,
                receiver.offset_hz,
                receiver.gain,
            )?;
            candidate.set_band(source, meters).map_err(settings_error)?;
            let plan = old.with_settings(&candidate)?;
            if plan.requested().dial_hz != dial {
                return Err(settings_error(
                    "Requested dial is not the primary frequency of this band plan",
                ));
            }
            plan
        } else if let Some(ReceivePlan::Explicit { slices }) = &mut candidate.receive_plan {
            // The picker edits the first visible slice, which may follow hidden entries.
            let primary = slices
                .iter_mut()
                .find(|slice| candidate.decode.visible(slice.mode))
                .ok_or_else(|| settings_error("expected a receive slice"))?;
            primary.offset_hz = receiver.offset_hz;
            // The runtime source also omits secondary receivers whose slices are hidden.
            let mut editable = old.clone();
            editable.config.source = candidate.source.take().ok_or_else(no_selection)?;
            candidate.source = Some(editable.updated(receiver)?.config.source);
            old.with_settings(&candidate)?
        } else {
            let adjusted = old.updated(receiver)?;
            candidate.replace_runtime(adjusted.config.clone());
            adjusted.with_settings(&candidate)?
        };
        inner.save_apply(applied, candidate)?;
        Ok(inner.state.status.clone())
    }

    #[cfg(test)]
    pub fn select_band(&self, revision: u64, meters: u16) -> Result<Status, CommandError> {
        self.select_band_mode(revision, meters, None)
    }

    pub fn select_band_mode(
        &self,
        revision: u64,
        meters: u16,
        focus: Option<tdigi_core::decoder::Mode>,
    ) -> Result<Status, CommandError> {
        let band = tdigi_core::bands::preset(meters)
            .ok_or_else(|| CommandError::new("Config", "Unknown band preset", Some("band")))?;
        let mut inner = self.0.lock().unwrap();
        if inner.state.phase == Phase::Running
            && let (Some(monitor), Some(cancel)) = (&inner.monitor, &inner.cancel)
            && !cancel.is_cancelled()
            && inner
                .state
                .listen
                .as_ref()
                .is_some_and(|vfo| vfo.tuning_capability != "fixed")
        {
            if inner.closing
                || inner.probe.is_some()
                || inner.state.retuning
                || revision != inner.state.config_revision
            {
                return Err(CommandError::new(
                    "Busy",
                    "Receiver is active, probing or closing",
                    None,
                ));
            }
            let effective = inner.state.effective.as_ref().ok_or_else(no_selection)?;
            let (applied, candidate) =
                Self::band_candidate(&inner, band, effective.rate_hz, focus)?;
            let requested = applied.requested();
            if effective.center_hz == requested.center_hz
                && inner
                    .applied
                    .as_ref()
                    .unwrap()
                    .config
                    .slices
                    .iter()
                    .map(|s| (&s.name, s.mode, s.offset_hz))
                    .eq(applied
                        .config
                        .slices
                        .iter()
                        .map(|s| (&s.name, s.mode, s.offset_hz)))
            {
                return Ok(inner.state.status.clone());
            }
            let request = CentreRetune {
                center_hz: requested.center_hz,
                slices: applied.config.slices.clone(),
            };
            let needs_jt9 = request.slices.iter().any(|slice| slice.mode.is_jt9());
            // Capture must prepare the executable outside the controller and TX locks.
            // Publish the chosen path only when the receiver confirms the retune.
            let decoder = if needs_jt9 && effective.decoder_path.as_os_str().is_empty() {
                let resource = inner.decoder_resource.clone();
                let fallback = inner.decoder_fallback.clone();
                let pending = Arc::new(OnceLock::new());
                let resolved = Arc::clone(&pending);
                monitor.retune_band_with_discovery(request, move |cancel| {
                    let path = discover_jt9(&resource, fallback.as_deref(), cancel)?;
                    if cancel.is_cancelled() {
                        return Err(tdigi_core::Cancelled.into());
                    }
                    Ok(resolved.get_or_init(|| path).clone())
                });
                pending
            } else {
                let path = if needs_jt9 {
                    effective.decoder_path.clone()
                } else {
                    PathBuf::new()
                };
                monitor.retune_band_with_decoder(request, Some(path.clone()));
                Arc::new(OnceLock::from(path))
            };
            inner.pending_band = Some((applied, candidate, decoder));
            inner.state.last_error = None;
            inner.state.retuning = true;
            inner.state.sequence += 1;
            return Ok(inner.state.status.clone());
        }
        inner.idle(Some(revision))?;
        let rate = inner
            .applied
            .as_ref()
            .ok_or_else(no_selection)?
            .idle_band_rate();
        let (applied, candidate) = Self::band_candidate(&inner, band, rate, focus)?;
        inner.save_apply(applied, candidate)?;
        Ok(inner.state.status.clone())
    }

    fn band_candidate(
        inner: &Inner,
        band: tdigi_core::bands::BandPreset,
        rate: u32,
        focus: Option<tdigi_core::decoder::Mode>,
    ) -> Result<(Applied, Settings), CommandError> {
        use tdigi_core::config::Source::WebSdr;

        let old = inner.applied.as_ref().ok_or_else(no_selection)?;
        if !old.config.source.is_live() {
            return Err(settings_error("Band presets require a live source"));
        }
        let mut candidate = inner.settings.clone();
        let mut source = old.source_at(rate, band.center_hz, 0, None)?;
        // The active receiver omits hidden slices. Retune the saved receiver
        // list so a mode can be shown again on the new band.
        if let (
            WebSdr { extra_slices, .. },
            Some(WebSdr {
                extra_slices: saved,
                ..
            }),
        ) = (&mut source, candidate.source.take())
        {
            *extra_slices = saved;
        }
        candidate
            .set_band_mode(source, band.meters, focus)
            .map_err(settings_error)?;
        let applied = old.with_settings(&candidate)?;
        Ok((applied, candidate))
    }

    pub fn configure_startup(&self, settings_path: PathBuf) {
        let mut inner = self.0.lock().unwrap();
        inner.callsigns = tdigi_core::callsigns::Callsigns::open();
        match SettingsFile::load_desktop(&settings_path, None) {
            Ok(file) => {
                inner.settings = file.settings.clone();
                inner.failed_retune = false;
                inner.settings_file = Some(file);
                if let Err(e) = inner.configure_reporter() {
                    inner.settings_error = Some(e.message);
                }
            }
            Err(e) => inner.settings_error = Some(e.to_string()),
        }
        inner.settings_path = Some(settings_path);
    }

    pub fn auto_start(&self, resource: PathBuf) -> Result<Status, CommandError> {
        self.auto_start_with(resource, Applied::auto_detect)
    }

    fn auto_start_with(
        &self,
        resource: PathBuf,
        detect: impl FnOnce(&Cancel) -> Result<Option<Applied>, CommandError>,
    ) -> Result<Status, CommandError> {
        let settings = {
            let mut inner = self.0.lock().unwrap();
            if inner.startup_done || inner.settings_path.is_none() {
                return Ok(inner.state.status.clone());
            }
            inner.startup_done = true;
            if let Some(error) = inner.settings_error.clone() {
                inner.state.phase = Phase::Failed;
                inner.state.last_error = Some(settings_error(error));
                inner.state.sequence += 1;
                return Ok(inner.state.status.clone());
            }
            inner.settings.clone()
        };
        let probe = self.reserve_probe(None)?;
        let detect_source = settings.source.is_none();
        let result = if detect_source {
            detect(&probe.cancel)
        } else {
            Applied::from_settings(&settings, &probe.cancel).map(Some)
        };
        let revision = {
            let mut inner = self.0.lock().unwrap();
            if inner.closing {
                return Ok(inner.state.status.clone());
            }
            match result.and_then(|plan| {
                if let Some(plan) = plan {
                    if detect_source {
                        let (plan, candidate) = select_runtime(&inner.settings, plan)?;
                        inner.save_apply(plan, candidate)?;
                    } else {
                        inner.apply(plan);
                    }
                    Ok(true)
                } else {
                    Ok(false)
                }
            }) {
                Ok(true) => inner.state.config_revision,
                Ok(false) => return Ok(inner.state.status.clone()),
                Err(error) => {
                    inner.state.phase = Phase::Failed;
                    inner.state.last_error = Some(error);
                    inner.state.sequence += 1;
                    return Ok(inner.state.status.clone());
                }
            }
        };
        drop(probe);
        self.start_selected(revision, None, resource)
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
            inner.tci = None;
            inner.ptt_provider = None;
            inner.reporter.clear_session();
            inner.wsjtx.end_session();
            inner.state.listen_request_id = None;
            let state = &mut inner.state;
            state.session_id += 1;
            state.sequence += 1;
            state.phase = Phase::Starting;
            state.retuning = false;
            state.decoding_paused = false;
            state.records.clear();
            state.slice_states.clear();
            state.kiwi_slices.clear();
            state.kiwi_spectra.clear();
            state.spectrum = None;
            state.listen = None;
            state.audio_epoch = None;
            state.scope_view = None;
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
                .map(|_| state.plan_revision);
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
            let mut active = controller.2.lock().unwrap();
            let recording_error = active.take().and_then(|mut session| session.stop().err());
            let mut inner = controller.0.lock().unwrap();
            if inner.state.session_id != generation {
                return;
            }
            if let Some(progress) = inner.progress.take() {
                inner.state.counters = Some(progress.snapshot().into());
            }
            inner.next_progress = None;
            let stopping = inner.state.phase == Phase::Stopping;
            if result.is_err() && !stopping {
                inner.retain_failed_retune();
            }
            let state = &mut inner.state;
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
                    state.effective = None;
                    if let Some(plan) = &mut state.session_requested {
                        for slice in &mut plan.slices {
                            slice.decoder_available = false;
                        }
                    }
                    state.last_error = Some(error);
                }
            }
            if let Some(error) = recording_error {
                inner.state.last_error = Some(CommandError::new("Recording", error, None));
            }
            for status in inner.state.kiwi_slices.values_mut() {
                status.phase = ConnectionPhase::Stopped;
                status.retry_in_ms = None;
            }
            inner.reporter.clear_session();
            inner.wsjtx.end_session();
            inner.monitor = None;
            inner.radio_scope = None;
            let finished = inner.state.phase == Phase::Finished;
            if let Some(listen) = &mut inner.state.listen {
                listen.enabled = false;
                if !finished || listen.phase != "audioUnavailable" {
                    listen.phase = "disabled";
                }
            }
            if let Some(cancel) = inner.cancel.take() {
                cancel.cancel();
            }
            inner.tci = None;
            inner.ptt_provider = None;
            inner.pending_band = None;
            inner.state.retuning = false;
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
        let mut plan = match input {
            Input::Selected(plan) => *plan,
            Input::Path { path, replay_only } => {
                let plan = Applied::from_path(path, replay_only, cancel)?;
                let mut inner = self.0.lock().unwrap();
                if cancel.is_cancelled() || inner.state.session_id != generation {
                    return Ok(SessionStats::default());
                }
                let (plan, candidate) = select_runtime(&inner.settings, plan)?;
                inner.settings = candidate;
                inner.failed_retune = false;
                inner.configure_reporter()?;
                inner.apply(plan.clone());
                inner.state.session_requested = inner.state.requested.clone();
                inner.state.session_revision = Some(inner.state.plan_revision);
                plan
            }
        };
        if matches!(&plan.config.source, tdigi_core::config::Source::WebSdr { extra_slices, .. } if !extra_slices.is_empty())
        {
            return self.run_multi_kiwi(generation, plan, fallback, resource, cancel);
        }
        let fallback = fallback.or(plan.decoder_fallback.as_deref());
        let decoder_path = decoder_for_slices(
            &plan.config.source,
            &plan.config.slices,
            resource,
            fallback,
            cancel,
        )?;
        if cancel.is_cancelled() {
            return Ok(SessionStats::default());
        }
        let mut source = plan
            .open(cancel)
            .map_err(|e| CommandError::new("Open", e, None))?;
        if !plan
            .config
            .apply_kiwi_rate(&mut *source, &decoder_path, cancel)
            .map_err(|e| CommandError::new("Open", e, None))?
            && let tdigi_core::config::Source::WebSdr { rate, .. } = &mut plan.config.source
        {
            *rate = source.info().rate_hz;
        }
        let native_model =
            tdigi_core::radio::registry::usb_audio::native_model(&plan.config.source);
        let tci = tdigi_core::radio::tci::Settings::from_source(&plan.config.source).ok();
        let live = source.is_live();
        let radio_scope = source.radio_scope();
        let ptt_provider = source.ptt_provider();
        let mut requested = plan.requested();
        let info = source.info();
        if source.tracks_dial() {
            requested.follow_dial(info.rf_center_hz);
        }
        let slice = &plan.config.slices[0];
        let effective = Effective {
            source: requested.source,
            config_path: plan.path,
            timing_source: if live { "hostArrivalUtc" } else { "fileUtc" },
            tci_transmit: tci.is_some() && {
                let inner = self.0.lock().unwrap();
                inner.settings.transmit.enabled
                    && inner.settings.transmit.ptt == Some(tdigi_core::settings::TransmitPtt::Tci)
            },
            readback: match requested.source {
                _ if radio_scope.is_some() => "ic7760Scope",
                _ if native_model == Some(tdigi_core::radio::native::Model::Ic705) => "ic705",
                _ if native_model == Some(tdigi_core::radio::native::Model::XieguG90) => {
                    "xiegu-g90"
                }
                _ if native_model.is_some() => "nativeCat",
                _ if tci.is_some() => "tci",
                _ if source.tracks_dial() => {
                    tdigi_core::radio::registry::usb_audio::cat_name(&plan.config.source)
                        .unwrap_or("driver")
                }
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
        let (null_audio, verify_replay, test_devices) = {
            let inner = self.0.lock().unwrap();
            (inner.null_audio, inner.verify_replay, inner.settings_smoke)
        };
        let audio_controller = self.clone();
        let has_spectrum = source.has_spectrum();
        let vfo = VfoState::initial(&*source, generation, effective.dial_hz);
        let view = ScopeView::full(info.rf_center_hz, info.rate_hz);
        let control = MonitorControl::default();
        let session = Session::new_multi_cancellable(
            source,
            &plan.config.slices,
            &effective.decoder_path,
            plan.config.depth,
            cancel,
        )
        .map_err(|e| CommandError::new("Decoder", e, None))?
        .with_callsigns(self.callsigns());
        {
            let mut inner = self.0.lock().unwrap();
            let state = &mut inner.state;
            if state.session_id != generation || state.phase == Phase::Stopping {
                return Ok(SessionStats::default());
            }
            state.session_requested = Some(requested.clone());
            if let Some(plan) = &mut state.session_requested {
                for slice in &mut plan.slices {
                    slice.decoder_available = true;
                }
            }
            state.effective = Some(effective.clone());
            // Audio-only receivers have RF epochs but no Listen or spectrum controls.
            if !has_spectrum {
                state.track_audio_epoch(&vfo);
            }
            state.listen = has_spectrum.then(|| vfo.clone());
            state.scope_view = has_spectrum.then_some(view);
            state.phase = Phase::Running;
            state.sequence += 1;
            inner.reporter.set_session_live(requested.source != "file");
            inner.wsjtx.begin_session(live);
            inner.progress = Some(session.progress());
            inner.primary_capture = session.capture_watch();
            inner.monitor = has_spectrum.then(|| control.clone());
            inner.tci = tci;
            inner.radio_scope = radio_scope;
            inner.ptt_provider = ptt_provider;
            inner.decoder_resource = resource.to_owned();
            inner.decoder_fallback = fallback.map(Path::to_owned);
        }
        let retain_history = requested.source == "file";
        let observe = |info: SourceInfo,
                       epoch: u64,
                       view: ScopeView,
                       mapping: SpectrumMapping,
                       bins: Vec<u8>| {
            let mut inner = self.0.lock().unwrap();
            let state = &mut inner.state;
            if state.session_id != generation
                || state.phase != Phase::Running
                || state.listen.as_ref().is_some_and(|v| v.rf_epoch > epoch)
                || state.scope_view.is_some_and(|v| v.revision > view.revision)
            {
                return;
            }
            state.scope_view = Some(view);
            state.spectrum_sequence += 1;
            state.spectrum_produced += u64::from(!bins.is_empty());
            let frame = Arc::new(SpectrumFrame {
                session_id: generation,
                sequence: state.spectrum_sequence,
                produced: state.spectrum_produced,
                dial_hz: state.effective.as_ref().unwrap().dial_hz,
                epoch,
                center_hz: info.rf_center_hz,
                rate_hz: info.rate_hz,
                bins,
                receiver_id: "default".into(),
                view_revision: view.revision,
                first_bin_hz: mapping.first_bin_hz,
                bin_hz: mapping.bin_hz,
                view_low_hz: mapping.view_low_hz,
                view_high_hz: mapping.view_high_hz,
            });
            state.spectrum = Some(frame.clone());
            // Replay produces FFTs in captured time, not wall time. Keep only
            // bounded contiguous history so the wall-clock IPC gate does not
            // reduce a 15-second recording to a few painted rows.
            if retain_history {
                if state.spectrum_history.back().is_some_and(|old| {
                    old.epoch != frame.epoch || old.view_revision != frame.view_revision
                }) {
                    state.spectrum_history.clear();
                }
                if state.spectrum_history.len() == 256 {
                    state.spectrum_history.pop_front();
                }
                state.spectrum_history.push_back(frame);
            }
        };
        let mut listen_losses = warnings::ListenLosses::default();
        session
            .run_monitored(
                cancel,
                |event| {
                    let mut inner = self.0.lock().unwrap();
                    if inner.state.session_id != generation {
                        return;
                    }
                    let parsed = match &event {
                        SessionEvent::Decode(ReceiveRecord::Digital(decode))
                        | SessionEvent::DecodeInEpoch {
                            record: ReceiveRecord::Digital(decode),
                            ..
                        } => ParsedMessage::from_decode(decode),
                        _ => None,
                    };
                    if inner.state.phase == Phase::Running {
                        inner.reporter.on_event_parsed(&event, parsed.as_ref());
                        inner.wsjtx.on_event(&event);
                    }
                    if let SessionEvent::BandRetuned(outcome) = &event {
                        if inner.state.phase != Phase::Running {
                            return;
                        }
                        if inner.state.effective.as_ref().is_some_and(|e| {
                            matches!(
                                e.readback,
                                "rigctld"
                                    | "flrig"
                                    | "tci"
                                    | "nativeCat"
                                    | "ic705"
                                    | "xiegu-g90"
                                    | "ic7760Scope"
                            )
                        }) {
                            let state = &mut inner.state;
                            let center = outcome.info.rf_center_hz;
                            if let Some(plan) = &mut state.session_requested {
                                plan.follow_dial(center);
                            }
                            if let Some(active) = &mut state.effective {
                                active.center_hz = center;
                                active.dial_hz = center + active.offset_hz;
                            }
                            state.slice_states.clear();
                            state.spectrum = None;
                            state.spectrum_history.clear();
                            state.sequence += 1;
                            return;
                        }
                        let Some((plan, candidate, decoder)) = inner.pending_band.take() else {
                            return;
                        };
                        // Apply actual hardware state even if writing remembered settings fails.
                        let save_error = match inner.save_settings(candidate.clone()) {
                            Ok(warning) => warning,
                            Err(error) => Some(error),
                        };
                        inner.settings = candidate;
                        inner.failed_retune = false;
                        inner.apply(plan);
                        let state = &mut inner.state;
                        state.session_requested = state.requested.clone();
                        state.session_revision = Some(state.plan_revision);
                        let offset = state.session_requested.as_ref().unwrap().offset_hz;
                        let paused = outcome.provenance != CentreProvenance::Verified;
                        state.decoding_paused = paused;
                        for slice in &mut state.session_requested.as_mut().unwrap().slices {
                            slice.decoder_available = !paused;
                        }
                        let active = state.effective.as_mut().unwrap();
                        active.decoder_path = decoder
                            .get()
                            .expect("decoder prepared before tuning")
                            .clone();
                        active.center_hz = outcome.info.rf_center_hz;
                        active.offset_hz = offset;
                        active.dial_hz = active.center_hz + offset;
                        if paused {
                            active.readback = "requested";
                        } else if active.source == "soapy" {
                            active.readback = "driver";
                        }
                        state.retuning = false;
                        state.slice_states.clear();
                        state.spectrum = None;
                        state.spectrum_history.clear();
                        if let Some(error) = save_error {
                            state.last_error = Some(error);
                        }
                        state.sequence += 1;
                        return;
                    }
                    if let SessionEvent::BandRetuneRejected(error) = &event {
                        if inner.state.phase != Phase::Running {
                            return;
                        }
                        inner.pending_band = None;
                        inner.state.retuning = false;
                        inner.state.last_error =
                            Some(CommandError::new("Config", error, Some("band")));
                        inner.state.sequence += 1;
                        return;
                    }
                    let own_grid = inner.settings.station.grid.clone();
                    let state = &mut inner.state;
                    match event {
                        SessionEvent::Decode(record) if state.phase == Phase::Running => {
                            state.record_received_at(record, None, parsed, &own_grid)
                        }
                        SessionEvent::DecodeInEpoch { context, record }
                            if state.phase == Phase::Running =>
                        {
                            state.record_received_at(record, Some(context), parsed, &own_grid);
                        }
                        SessionEvent::SliceState(slice) => {
                            state.slice_states.insert(slice.slice.clone(), slice);
                            state.sequence += 1;
                        }
                        SessionEvent::VfoState(vfo)
                            if !has_spectrum && state.phase == Phase::Running =>
                        {
                            state.track_audio_epoch(&vfo);
                        }
                        SessionEvent::VfoState(vfo)
                            if state.phase == Phase::Running
                                && state.listen.as_ref().is_some_and(|old| {
                                    (vfo.revision, vfo.rf_epoch) >= (old.revision, old.rf_epoch)
                                }) =>
                        {
                            if vfo.phase != "settling" {
                                state.decoding_paused =
                                    vfo.requested_center_hz.is_some() && !vfo.centre_verified;
                            }
                            if state
                                .listen
                                .as_ref()
                                .is_some_and(|old| old.rf_epoch != vfo.rf_epoch)
                            {
                                state.spectrum = None;
                                state.spectrum_history.clear();
                            }
                            if let Some(effective) = &mut state.effective {
                                effective.center_hz = vfo.center_hz;
                                effective.offset_hz = effective.dial_hz - vfo.center_hz;
                                if vfo.requested_center_hz.is_some() && !vfo.centre_verified {
                                    effective.readback = "requested";
                                } else if vfo.centre_verified && effective.source == "soapy" {
                                    effective.readback = "driver";
                                }
                            }
                            if state
                                .scope_view
                                .is_none_or(|view| view.revision <= vfo.scope_view.revision)
                            {
                                state.scope_view = Some(vfo.scope_view);
                            }
                            listen_losses.observe(&vfo);
                            state.listen = Some(vfo);
                            state.sequence += 1;
                        }
                        SessionEvent::Diagnostic(diagnostic) => {
                            drop(inner);
                            warnings::submit(diagnostic);
                        }
                        _ => {}
                    }
                },
                Monitor {
                    control,
                    state: vfo,
                    view,
                    sink: Box::new(move || {
                        let output = audio_controller
                            .0
                            .lock()
                            .unwrap()
                            .settings
                            .audio
                            .listen_output
                            .clone();
                        if test_devices && output == "smoke-disconnected" {
                            return Err("Audio output unavailable".into());
                        }
                        if null_audio || test_devices {
                            return Ok(Box::new(tdigi_core::listen::NullSink::new(48_000)));
                        }
                        #[cfg(feature = "audio-output")]
                        {
                            Ok(Box::new(crate::audio::CpalSink::open(
                                requested.source != "file",
                                output,
                            )?))
                        }
                        #[cfg(not(feature = "audio-output"))]
                        {
                            Err("Audio output unavailable in this build".into())
                        }
                    }),
                    offline_drain: verify_replay && requested.source == "file",
                    observer: Box::new(observe),
                },
            )
            .map_err(|e| {
                CommandError::new(
                    "Session",
                    format!("{}: {e}", effective.decoder_path.display()),
                    None,
                )
            })
    }

    fn run_multi_kiwi(
        &self,
        generation: u64,
        mut plan: Applied,
        fallback: Option<&Path>,
        resource: &Path,
        cancel: &Cancel,
    ) -> Result<SessionStats, CommandError> {
        use tdigi_core::source::multi_kiwi::{MultiKiwiEvent, MultiKiwiSource};
        plan.config.source = plan.connection_source();
        let source = MultiKiwiSource::from_runtime(&plan.config)
            .map_err(settings_error)?
            .with_callsigns(self.callsigns());
        let slices: Vec<_> = source
            .plans()
            .iter()
            .flat_map(|plan| plan.slices.clone())
            .collect();
        let decoder = decoder_for_slices(
            &plan.config.source,
            &slices,
            resource,
            fallback.or(plan.decoder_fallback.as_deref()),
            cancel,
        )?;
        let requested = plan.requested();
        {
            let mut inner = self.0.lock().unwrap();
            if cancel.is_cancelled() || inner.state.session_id != generation {
                return Ok(SessionStats::default());
            }
            inner
                .state
                .begin_multi_kiwi(requested, plan.path, decoder.clone());
            inner.primary_capture = source.primary_capture();
            inner.reporter.set_session_live(true);
            inner.wsjtx.begin_session(true);
        }
        let depth = plan.config.depth;
        source
            .run_with_attempt(cancel, generation, &decoder, depth, |attempt, event| {
                let mut inner = self.0.lock().unwrap();
                if inner.state.session_id != generation || inner.state.phase != Phase::Running {
                    return;
                }
                match event {
                    MultiKiwiEvent::Status(status) => inner.state.update_kiwi_slice(status),
                    MultiKiwiEvent::ReceiverEnded { id } => {
                        let receiver = format!("kiwi{}", id + 1);
                        inner
                            .state
                            .slice_states
                            .retain(|_, state| state.receiver_id != receiver);
                        inner.wsjtx.end_receiver(id);
                        inner.state.sequence += 1;
                    }
                    MultiKiwiEvent::Session(event) => {
                        let event = *event;
                        let parsed = match &event {
                            SessionEvent::DecodeInEpoch {
                                record: ReceiveRecord::Digital(decode),
                                ..
                            } => ParsedMessage::from_decode(decode),
                            _ => None,
                        };
                        inner.reporter.on_event_parsed(&event, parsed.as_ref());
                        inner.wsjtx.on_event(&event);
                        let own_grid = inner.settings.station.grid.clone();
                        match event {
                            SessionEvent::DecodeInEpoch { context, record } => inner
                                .state
                                .record_received_at(record, Some(context), parsed, &own_grid),
                            SessionEvent::SliceState(mut slice) => {
                                // The feed matches connection attempts. The reporter above needs the capture epoch.
                                slice.rf_epoch = attempt;
                                inner.state.slice_states.insert(slice.slice.clone(), slice);
                                inner.state.sequence += 1;
                            }
                            SessionEvent::Diagnostic(diagnostic) => {
                                drop(inner);
                                warnings::submit(diagnostic);
                            }
                            _ => {}
                        }
                    }
                    MultiKiwiEvent::Spectrum { id, bins, .. } => {
                        inner.state.kiwi_spectra.insert(id, bins.to_vec());
                        inner.state.sequence += 1;
                    }
                }
            })
            .map_err(|error| CommandError::new("Session", error, None))
    }

    pub fn set_listen(&self, request: ListenRequest) -> Result<Status, CommandError> {
        let ListenRequest {
            receiver_id,
            session_id,
            vfo_id,
            base_vfo_revision: revision,
            rf_epoch,
            base_view_revision,
            request_id,
            enabled,
            plan,
        } = request;
        let mut inner = self.0.lock().unwrap();
        if receiver_id != "default"
            || vfo_id != "listen"
            || inner.state.phase != Phase::Running
            || inner.state.retuning
            || inner.state.session_id != session_id
        {
            return Err(CommandError::new(
                "StaleSession",
                "Receive session changed",
                None,
            ));
        }
        let control = inner.monitor_control("Listen")?;
        if inner.state.listen_request_id == Some(request_id) {
            return Ok(inner.state.status.clone());
        }
        if inner
            .state
            .listen_request_id
            .is_some_and(|last| last > request_id)
            || inner
                .state
                .listen
                .as_ref()
                .is_none_or(|state| state.rf_epoch != rf_epoch)
            || base_view_revision.is_some_and(|revision| {
                inner
                    .state
                    .scope_view
                    .is_none_or(|view| view.revision != revision)
            })
        {
            return Err(CommandError::new(
                "StaleRevision",
                "Scope viewport changed",
                None,
            ));
        }
        let state = inner.state.listen.as_mut().unwrap();
        if revision != state.revision {
            return Err(CommandError::new(
                "StaleRevision",
                "Listening plan changed",
                None,
            ));
        }
        plan.validate(state.rate_hz)
            .map_err(|e| CommandError::new("Listen", e, None))?;
        if state.tuning_capability == "fixed" && !plan.fits(state.center_hz, state.rate_hz) {
            return Err(CommandError::new(
                "Listen",
                "Fixed source: frequency outside usable RF span",
                None,
            ));
        }
        state.revision += 1;
        state.enabled = enabled;
        state.plan = plan;
        state.phase = if enabled { "tuning" } else { "disabled" };
        state.error = None;
        control.listen_at(state.revision, enabled, plan, rf_epoch, base_view_revision);
        inner.state.listen_request_id = Some(request_id);
        inner.state.sequence += 1;
        Ok(inner.state.status.clone())
    }

    pub fn set_scope_view(
        &self,
        receiver_id: &str,
        session_id: u64,
        revision: u64,
        rf_epoch: u64,
        center_hz: f64,
        span_hz: f64,
    ) -> Result<Status, CommandError> {
        let mut inner = self.0.lock().unwrap();
        if receiver_id != "default"
            || inner.state.phase != Phase::Running
            || inner.state.retuning
            || inner.state.session_id != session_id
        {
            return Err(CommandError::new(
                "StaleSession",
                "Receive session changed",
                None,
            ));
        }
        let control = inner.monitor_control("Scope")?;
        if !center_hz.is_finite() || !span_hz.is_finite() || span_hz <= 0.0 {
            return Err(CommandError::new("Scope", "Invalid scope viewport", None));
        }
        let state = &mut inner.state;
        let vfo = state.listen.as_ref().unwrap();
        if vfo.rf_epoch != rf_epoch || state.scope_view.unwrap().revision != revision {
            return Err(CommandError::new(
                "StaleRevision",
                "Scope viewport changed",
                None,
            ));
        }
        let view = ScopeView {
            center_hz,
            span_hz,
            revision: revision + 1,
        }
        .clamped(vfo.center_hz, vfo.rate_hz);
        state.scope_view = Some(view);
        state.sequence += 1;
        control.view_at(view, rf_epoch);
        Ok(state.status.clone())
    }

    pub fn stop(&self, session_id: u64) -> Status {
        let mut inner = self.0.lock().unwrap();
        if inner.state.session_id == session_id && inner.state.phase.active() {
            if let Some(cancel) = &inner.cancel {
                cancel.cancel();
            }
            if inner.state.phase != Phase::Stopping {
                inner.reporter.clear_session();
                inner.state.phase = Phase::Stopping;
                inner.state.sequence += 1;
            }
        }
        inner.state.status.clone()
    }

    pub fn close(&self) {
        let mut inner = self.0.lock().unwrap();
        inner.closing = true;
        inner.cluster.configure(None);
        let _ = inner.reporter.configure(None);
        inner.wsjtx.configure(None);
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
    use tdigi_core::listen::ListenMode;

    fn fixed_listener(center_hz: i64, dial_hz: i64) -> Controller {
        use tdigi_core::source::{IqBlock, IqSource};
        struct Fixed(i64);
        impl IqSource for Fixed {
            fn info(&self) -> SourceInfo {
                SourceInfo {
                    rf_center_hz: self.0,
                    rate_hz: 240_000,
                    start_utc: time::OffsetDateTime::UNIX_EPOCH,
                }
            }
            fn read_block(&mut self, _: &Cancel) -> tdigi_core::Result<Option<IqBlock>> {
                Ok(None)
            }
        }
        let controller = Controller::default();
        {
            let mut inner = controller.0.lock().unwrap();
            inner.state.phase = Phase::Running;
            inner.state.session_id = 7;
            inner.state.listen = Some(VfoState::initial(&Fixed(center_hz), 7, dial_hz));
            inner.state.scope_view = Some(ScopeView::full(center_hz, 240_000));
            inner.monitor = Some(MonitorControl::default());
        }
        controller
    }

    #[test]
    fn receiver_without_spectrum_rejects_listen_and_scope_commands() {
        let controller = Controller::default();
        {
            let mut inner = controller.0.lock().unwrap();
            inner.state.phase = Phase::Running;
            inner.state.session_id = 7;
        }
        let before = controller.status();
        let request = ListenRequest {
            receiver_id: "default".into(),
            vfo_id: "listen".into(),
            session_id: 7,
            base_vfo_revision: 0,
            rf_epoch: 0,
            base_view_revision: Some(0),
            request_id: 1,
            enabled: true,
            plan: VfoPlan::new(14_074_000, ListenMode::Usb),
        };
        assert!(
            controller
                .set_listen(request)
                .is_err_and(|e| e.code == "Listen")
        );
        assert!(
            controller
                .set_scope_view("default", 7, 0, 0, 14_074_000.0, 6_000.0)
                .is_err_and(|e| e.code == "Scope")
        );
        let after = controller.status();
        assert!(after.listen_request_id.is_none());
        assert!(after.listen.is_none() && after.scope_view.is_none());
        assert_eq!(after.sequence, before.sequence);
    }

    #[test]
    fn listener_rejects_nonpositive_rf_before_acknowledgement() {
        let request = |dial_hz| ListenRequest {
            receiver_id: "default".into(),
            vfo_id: "listen".into(),
            session_id: 7,
            base_vfo_revision: 0,
            rf_epoch: 0,
            base_view_revision: Some(0),
            request_id: 1,
            enabled: true,
            plan: VfoPlan::new(dial_hz, ListenMode::Lsb),
        };
        for capability in ["fixed", "verified", "requestedOnly"] {
            let controller = fixed_listener(50_000, 50_000);
            {
                let mut inner = controller.0.lock().unwrap();
                inner.state.listen.as_mut().unwrap().tuning_capability = capability;
            }
            let before = controller.status();
            for dial in [2_000, 2_800] {
                assert!(
                    controller
                        .set_listen(request(dial))
                        .is_err_and(|e| e.code == "Listen")
                );
                let after = controller.status();
                assert_eq!(after.listen_request_id, None);
                assert_eq!(after.sequence, before.sequence);
                assert_eq!(after.listen, before.listen);
            }
            let accepted = controller.set_listen(request(2_801)).unwrap();
            assert_eq!(accepted.listen_request_id, Some(1));
            assert_eq!(accepted.listen.unwrap().revision, 1);
        }
    }

    #[test]
    fn listener_rejects_stale_views_and_fixed_off_edge_requests() {
        let controller = fixed_listener(14_050_000, 14_074_000);
        let request = |request_id, revision, rf_epoch, base_view_revision, dial_hz| ListenRequest {
            receiver_id: "default".into(),
            vfo_id: "listen".into(),
            session_id: 7,
            base_vfo_revision: revision,
            rf_epoch,
            base_view_revision,
            request_id,
            enabled: true,
            plan: VfoPlan::new(dial_hz, ListenMode::Usb),
        };
        assert!(
            controller
                .set_listen(request(1, 0, 0, Some(0), 14_300_000))
                .is_err()
        );
        assert!(
            controller
                .set_listen(request(1, 0, 1, Some(0), 14_074_000))
                .is_err()
        );
        assert!(
            controller
                .set_listen(request(1, 0, 0, Some(1), 14_074_000))
                .is_err()
        );
        let accepted = controller
            .set_listen(request(1, 0, 0, Some(0), 14_074_500))
            .unwrap();
        assert_eq!(accepted.listen.as_ref().unwrap().revision, 1);
        let repeat = controller
            .set_listen(request(1, 0, 0, Some(0), 14_074_500))
            .unwrap();
        assert_eq!(repeat.sequence, accepted.sequence);
        assert!(
            controller
                .set_listen(request(2, 0, 0, Some(0), 14_074_000))
                .is_err()
        );
        let view = controller
            .set_scope_view("default", 7, 0, 0, 14_060_000.0, 30_000.0)
            .unwrap();
        assert_eq!(view.scope_view.unwrap().revision, 1);
        assert!(
            controller
                .set_listen(request(2, 1, 0, Some(0), 14_074_000))
                .is_err()
        );
        assert!(
            controller
                .set_listen(request(2, 1, 0, Some(1), 14_074_000))
                .is_ok()
        );
        assert_eq!(controller.status().listen_request_id, Some(2));
    }

    use super::*;
    use crate::awards::AwardService;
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
    fn overlapping_playback_requests_share_one_current_list() {
        use std::sync::mpsc;
        static SLOT: Mutex<Option<Arc<PlaybackScan>>> = Mutex::new(None);
        let watchdog = Duration::from_secs(10);
        let (release, resume) = mpsc::channel();
        let first = PlaybackScan::request(&SLOT, watchdog, move || {
            resume.recv_timeout(watchdog).unwrap();
            vec![("usb".into(), "Speaker".into())]
        })
        .unwrap();
        let next = PlaybackScan::request(&SLOT, watchdog, || {
            vec![("other".into(), "Unrelated".into())]
        })
        .unwrap();
        release.send(()).unwrap();
        for scan in [first, next] {
            assert_eq!(scan.devices(), [("usb".into(), "Speaker".into())]);
        }
    }

    #[test]
    fn stalled_playback_scan_preserves_selection_and_recovers() {
        use std::sync::mpsc;
        static SLOT: Mutex<Option<Arc<PlaybackScan>>> = Mutex::new(None);
        const WATCHDOG: Duration = Duration::from_secs(10);
        let controller = Controller::default();
        controller.0.lock().unwrap().settings.audio.listen_output = "usb".into();
        let clock = || {
            assert!(controller.0.try_lock().is_ok());
            "unavailable"
        };
        let (started, entered) = mpsc::channel();
        let (release, resume) = mpsc::channel();
        let stalled = controller.settings_view_with(
            || {
                assert!(controller.0.try_lock().is_ok());
                PlaybackScan::request(&SLOT, Duration::from_millis(10), move || {
                    started.send(()).unwrap();
                    resume.recv_timeout(WATCHDOG).unwrap();
                    vec![("late".into(), "Old output".into())]
                })
                .unwrap()
                .devices()
            },
            clock,
        );
        entered.recv_timeout(WATCHDOG).unwrap();
        let retry = || {
            controller.settings_view_with(
                || {
                    PlaybackScan::request(&SLOT, WATCHDOG, || {
                        vec![("usb".into(), "Speaker".into())]
                    })
                    .unwrap()
                    .devices()
                },
                clock,
            )
        };
        for view in [stalled, retry(), retry()] {
            assert_eq!(view.settings.audio.listen_output, "usb");
            assert_eq!(view.audio_devices.len(), 1);
            assert_eq!(view.audio_devices[0].id, "default");
        }
        release.send(()).unwrap();
        wait_until(|| SLOT.lock().unwrap().is_none());
        let view = retry();
        assert_eq!(view.settings.audio.listen_output, "usb");
        assert_eq!(view.audio_devices.len(), 2);
        assert_eq!(view.audio_devices[1].id, "usb");
        assert_eq!(view.audio_devices[1].label, "Speaker");
    }

    #[test]
    fn total_decodes_outlive_retained_history() {
        let mut state = Snapshot::default();
        for i in 0..501 {
            state.record_decode(Decode {
                lower_sideband: false,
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
    fn free_text_cannot_assign_a_js8_sender_or_grid() {
        let mut state = Snapshot::default();
        let mut record = tdigi_core::decoder::parse_jt9(
            "000000 -12 -0.2 1200 ~  CQ K1ABC FN42\n<DecodeFinished> 0 1 0",
            time::OffsetDateTime::UNIX_EPOCH,
            "test",
            14_074_000,
        )
        .unwrap()
        .remove(0);
        state.record_decode(record.clone());
        let ft8 = serde_json::to_value(&state.records[0]).unwrap();
        assert_eq!(ft8["parsedMessage"]["sender"], "K1ABC");
        assert_eq!(ft8["parsedMessage"]["grid"], "FN42");
        assert_eq!(ft8["dxInfo"]["approximate"], false);

        record.mode = tdigi_core::decoder::Mode::Js8;
        state.record_decode(record);
        let js8 = serde_json::to_value(&state.records[1]).unwrap();
        assert_eq!(js8["message"], "CQ K1ABC FN42");
        assert!(js8["parsedMessage"].is_null());
        assert!(js8["dxInfo"].is_null());
    }

    #[test]
    fn award_band_uses_the_received_frequency_including_df() {
        let mut state = Snapshot::default();
        for (dial_hz, lower_sideband, band) in [
            (53_999_000, false, Some("6m")),
            (53_999_001, false, Some("5m")),
            (54_001_000, true, Some("6m")),
            (222_099_000, false, Some("1.25m")),
            (432_173_000, false, Some("70cm")),
            (24_099_999_000, false, Some("1.25cm")),
            (122_499_999_000, false, Some("2.5mm")),
            (450_000_000, false, None),
            (i64::MAX, false, None),
        ] {
            state.record_decode(Decode {
                slot_utc: time::OffsetDateTime::UNIX_EPOCH,
                slice: "custom".into(),
                mode: tdigi_core::decoder::Mode::Ft8,
                dial_hz,
                lower_sideband,
                df_hz: 1000,
                snr_db: -10,
                dt_s: 0.1,
                message: "CQ JA1ABC PM95".into(),
                low_confidence: false,
                off_air: None,
                provenance: tdigi_core::decoder::Provenance::Replay,
                js8: None,
            });
            let json = serde_json::to_value(state.records.back().unwrap()).unwrap();
            assert_eq!(json["band"].as_str(), band, "{dial_hz}");
        }
    }

    #[test]
    fn decode_event_preserves_ft4_mode_and_slice() {
        let mut state = Snapshot::default();
        state.record_decode(Decode {
            lower_sideband: false,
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

    fn save_country_files(
        awards: &AwardService,
        controller: &Controller,
        dat: String,
        csv: String,
    ) -> Result<(), &'static str> {
        tauri::async_runtime::block_on(awards.import_countries(controller.clone(), dat, csv))
    }

    fn open_awards(dir: &Path) -> (Controller, AwardService) {
        let controller = Controller::default().with_offline_reporter(true);
        let awards = AwardService::open_for_controller(dir.join("awards.json"), &controller);
        (controller, awards)
    }

    fn country_files(prefix: &str) -> (String, String) {
        use std::fmt::Write;

        let mut dat = format!("Test Reef: 14: 27: EU: 51.5: 1: 0: {prefix}:\n {prefix},=W1AW;\n");
        let mut csv = format!("{prefix},Test Reef,500\n");
        for n in 1..300 {
            writeln!(dat, "Entity {n}: 14: 27: EU: 0: 0: 0: X{n}:\n X{n};").unwrap();
            writeln!(csv, "X{n},Entity {n},{n}").unwrap();
        }
        (dat, csv)
    }

    fn receive_w1aw(controller: &Controller) -> tdigi_core::dx_info::DxInfo {
        let decode = tdigi_core::decoder::parse_jt9(
            "000000 -12 -0.2 1200 ~  CQ W1AW\n<DecodeFinished> 0 1 0",
            time::OffsetDateTime::UNIX_EPOCH,
            "ft8",
            14_074_000,
        )
        .unwrap()
        .remove(0);
        let parsed = tdigi_core::reporter::parse_message(&decode.message);
        let mut inner = controller.0.lock().unwrap();
        inner
            .state
            .record_received_at(ReceiveRecord::Digital(decode), None, parsed, "FN31");
        inner.state.records.back().unwrap().dx_info.clone().unwrap()
    }

    #[test]
    fn country_import_changes_only_future_decodes() {
        let dir = tempfile::tempdir().unwrap();
        let (controller, awards) = open_awards(dir.path());
        let before = receive_w1aw(&controller);
        assert_eq!(before.prefix, "K");
        let old_row = controller.snapshot().records[0].clone();

        let (dat, csv) = country_files("ZX");
        save_country_files(&awards, &controller, dat, csv).unwrap();
        let after = receive_w1aw(&controller);
        assert_eq!(after.prefix, "ZX");
        assert_eq!(after.entity, "Test Reef");
        assert!(after.approximate);
        assert_eq!(after.bearing_deg, Some(52));
        assert_eq!(after.distance_km, Some(5393));
        let snapshot = controller.snapshot();
        assert!(Arc::ptr_eq(&snapshot.records[0], &old_row));
        assert_eq!(snapshot.records[0].dx_info.as_ref(), Some(&before));
        assert!(Arc::ptr_eq(
            snapshot.countries.as_ref().unwrap(),
            &awards.inner.lock().unwrap().countries
        ));
    }

    #[test]
    fn country_import_failures_preserve_previous_data() {
        let dir = tempfile::tempdir().unwrap();
        let (controller, awards) = open_awards(dir.path());
        let (dat, csv) = country_files("ZX");
        save_country_files(&awards, &controller, dat, csv).unwrap();
        let (dat, csv) = country_files("ZY");
        assert!(save_country_files(&awards, &controller, dat.clone(), String::new()).is_err());
        assert_eq!(receive_w1aw(&controller).prefix, "ZX");

        let path = dir.path().join("cty.json");
        fs::rename(&path, dir.path().join("previous.json")).unwrap();
        fs::create_dir(&path).unwrap();
        assert!(save_country_files(&awards, &controller, dat, csv).is_err());
        assert_eq!(receive_w1aw(&controller).prefix, "ZX");
        let data = awards.inner.lock().unwrap();
        assert_eq!(data.countries.lookup("W1AW").unwrap().prefix, "ZX");
    }

    #[test]
    fn country_reload_rejects_a_parseable_but_incomplete_pair() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cty.json");
        let saved = serde_json::json!({
            "dat": "Test Reef: 14: 27: EU: 51.5: 1: 0: ZX:\n ZX,=W1AW;\n",
            "csv": "ZX,Test Reef,500\n"
        })
        .to_string();
        fs::write(&path, &saved).unwrap();
        let (controller, awards) = open_awards(dir.path());
        assert_eq!(receive_w1aw(&controller).prefix, "K");
        let data = awards.inner.lock().unwrap();
        assert_eq!(data.countries.lookup("W1AW").unwrap().prefix, "K");
        assert_eq!(fs::read_to_string(&path).unwrap(), saved);
    }

    #[test]
    fn country_reload_uses_saved_data_or_falls_back_when_invalid() {
        let dir = tempfile::tempdir().unwrap();
        let (controller, awards) = open_awards(dir.path());
        let (dat, csv) = country_files("ZX");
        save_country_files(&awards, &controller, dat, csv).unwrap();

        let (restarted, _) = open_awards(dir.path());
        assert_eq!(receive_w1aw(&restarted).prefix, "ZX");
        fs::write(dir.path().join("cty.json"), r#"{"dat":"bad","csv":"bad"}"#).unwrap();
        let (fallback, _) = open_awards(dir.path());
        assert_eq!(receive_w1aw(&fallback).prefix, "K");
        assert_eq!(receive_w1aw(&restarted).prefix, "ZX");
    }

    #[cfg(feature = "audio-output")]
    fn during_capture(controller: &Controller, check: impl FnOnce() + Send) {
        use tdigi_core::{decoder::Mode, radio::loopback::LoopbackRadio};

        let source = LoopbackRadio::new(
            SourceInfo {
                rate_hz: 12_000,
                rf_center_hz: 14_074_000,
                start_utc: time::OffsetDateTime::UNIX_EPOCH,
            },
            vec![Default::default(); BINS],
        )
        .unwrap();
        let session = Session::new(
            Box::new(source),
            "ft8".into(),
            0,
            &std::env::current_exe().unwrap(),
        )
        .unwrap();
        let (cancel, id) = {
            let mut inner = controller.0.lock().unwrap();
            inner.primary_capture = session.capture_watch();
            (inner.cancel.clone().unwrap(), inner.state.session_id)
        };
        // Slice status can outlive the samples that authorized it.
        assert!(controller.transmit_context(7, id, Mode::Ft8).is_err());
        let mut check = Some(check);
        session
            .run_events(
                &cancel,
                |_| {},
                Some(&mut |_, _| {
                    check.take().unwrap()();
                }),
            )
            .unwrap();
        assert!(check.is_none());
        assert!(controller.transmit_context(7, id, Mode::Ft8).is_err());
    }

    #[cfg(feature = "audio-output")]
    fn transmit_receiver(source: &'static str) -> Controller {
        let controller = fixed_listener(14_074_000, 14_074_000);
        let rate_hz = if source == "rtlTcp" { 240_000 } else { 12_000 };
        {
            let mut inner = controller.0.lock().unwrap();
            inner.cancel = Some(Cancel::new());
            inner.settings.station.call = "K0EDL".into();
            inner.settings.transmit.enabled = true;
            inner.settings.transmit.output_device = "simulated".into();
            inner.settings.transmit.ptt = Some(tdigi_core::settings::TransmitPtt::Rigctld {
                address: "127.0.0.1:4532".into(),
            });
            inner.state.listen.as_mut().unwrap().session_id = 41;
            inner.state.phase = Phase::Running;
            inner.state.session_id = 41;
            inner.state.config_revision = 7;
            inner.state.slice_states.insert(
                "ft8".into(),
                SliceState {
                    slice: "ft8".into(),
                    mode: tdigi_core::decoder::Mode::Ft8,
                    phase: tdigi_core::session::SlicePhase::Capturing,
                    receiver_id: "default".into(),
                    session_id: 41,
                    rf_epoch: 0,
                    dial_hz: 14_074_000,
                    offset_hz: Some(0),
                },
            );
            inner.state.plan_revision = 2;
            inner.state.session_revision = Some(2);
            inner.state.session_requested = Some(Requested {
                source,
                live: source != "file",
                direct_sampling: false,
                zero_offset_only: true,
                label: "test".into(),
                rate_hz,
                center_hz: 14_074_000,
                offset_hz: 0,
                dial_hz: 14_074_000,
                gain: None,
                slices: vec![crate::picker::RequestedSlice {
                    name: "ft8".into(),
                    mode: "FT8".into(),
                    offset_hz: 0,
                    dial_hz: 14_074_000,
                    decoder: "jt9".into(),
                    decoder_available: true,
                    inactive_reason: None,
                    profile: None,
                }],
                planned_slices: Vec::new(),
                station_call: None,
                decoder_fallback: None,
            });
            inner.state.effective = Some(Effective {
                source,
                config_path: None,
                tci_transmit: false,
                readback: "driver",
                timing_source: "hostArrivalUtc",
                gain_db: None,
                rate_hz,
                center_hz: 14_074_000,
                offset_hz: 0,
                dial_hz: 14_074_000,
                decoder_path: PathBuf::new(),
            });
        }
        controller
    }

    #[cfg(feature = "audio-output")]
    fn arm_transmit(
        session: &crate::transmit_session::TxSession,
        context: &TransmitContext,
    ) -> u64 {
        session.set_hotkey_ready(true);
        let (_guard, epoch) = session
            .request_guard(&session.status().request_epoch)
            .unwrap();
        session.arm(context, true, epoch).unwrap();
        session.status().request_epoch.parse().unwrap()
    }

    #[cfg(feature = "audio-output")]
    #[test]
    fn radio_scope_blocks_even_a_previously_enabled_transmitter() {
        use tdigi_core::decoder::Mode;
        let controller = transmit_receiver("ic7760");
        during_capture(&controller, || {
            assert!(controller.transmit_context(7, 41, Mode::Ft8).is_ok());
            controller.0.lock().unwrap().radio_scope = Some(Default::default());
            assert!(controller.transmit_context(7, 41, Mode::Ft8).is_err());
            assert!(controller.tune_radio_scope(40, 1, 14_090_000).is_err());
        });
    }

    #[cfg(feature = "audio-output")]
    #[test]
    fn transmit_context_requires_current_live_receiver_and_mode() {
        use crate::transmit_session::TxSession;
        use tdigi_core::decoder::Mode;
        assert!(
            Controller::default()
                .transmit_context(0, 0, Mode::Ft8)
                .is_err()
        );
        let controller = transmit_receiver("ic7760");
        let session = TxSession::default();
        let mut previous: Option<Cancel> = None;
        for id in [41, 42] {
            {
                let mut inner = controller.0.lock().unwrap();
                inner.cancel = Some(Cancel::new());
                inner.state.phase = Phase::Running;
                inner.state.session_id = id;
                inner.state.slice_states.get_mut("ft8").unwrap().session_id = id;
            }
            during_capture(&controller, || {
                if id == 42 {
                    // Restarting the same receiver need not change the configuration revision.
                    assert!(controller.transmit_context(7, id, Mode::Ft8).is_err());
                    controller
                        .0
                        .lock()
                        .unwrap()
                        .state
                        .listen
                        .as_mut()
                        .unwrap()
                        .session_id = id;
                }
                assert!(controller.transmit_context(6, id, Mode::Ft8).is_err());
                assert!(controller.transmit_context(7, id, Mode::Ft4).is_err());
                assert!(controller.transmit_context(7, id - 1, Mode::Ft8).is_err());
                assert!(
                    controller.transmit_context(7, id, Mode::Cw).is_err_and(
                        |error| error.message == tdigi_core::transmit::text::UNSUPPORTED_MODE
                    )
                );
                if let Some(old) = &previous {
                    assert!(old.is_cancelled());
                }
                let context = controller.transmit_context(7, id, Mode::Ft8).unwrap();
                assert!(!context.receiver_cancel.is_cancelled());
                arm_transmit(&session, &context);
                assert!(session.status().armed);
                if id == 41 {
                    controller.stop(id);
                    assert!(context.receiver_cancel.is_cancelled());
                }
                previous = Some(context.receiver_cancel);
            });
            assert_eq!(
                controller
                    .0
                    .lock()
                    .unwrap()
                    .cancel
                    .as_ref()
                    .unwrap()
                    .is_cancelled(),
                id == 41
            );
            assert!(previous.as_ref().unwrap().is_cancelled());
            assert!(!session.status().armed);
        }
    }

    #[cfg(feature = "audio-output")]
    #[test]
    fn transmit_context_waits_for_the_first_audio_block() {
        use tdigi_core::decoder::Mode;

        let controller = transmit_receiver("ic7760");
        during_capture(&controller, || {
            let mut capture = controller
                .0
                .lock()
                .unwrap()
                .state
                .slice_states
                .remove("ft8")
                .unwrap();
            assert!(controller.transmit_context(7, 41, Mode::Ft8).is_err());
            for (session_id, rf_epoch, accepted) in [(40, 0, false), (41, 1, false), (41, 0, true)]
            {
                capture.session_id = session_id;
                capture.rf_epoch = rf_epoch;
                controller
                    .0
                    .lock()
                    .unwrap()
                    .state
                    .slice_states
                    .insert(capture.slice.clone(), capture.clone());
                assert_eq!(
                    controller.transmit_context(7, 41, Mode::Ft8).is_ok(),
                    accepted
                );
            }
        });
    }

    #[cfg(feature = "audio-output")]
    #[test]
    fn transmit_context_tracks_an_audio_receiver_without_a_spectrum() {
        use tdigi_core::decoder::Mode;
        let controller = transmit_receiver("ic7760");
        during_capture(&controller, || {
            let mut vfo = {
                let mut inner = controller.0.lock().unwrap();
                let vfo = inner.state.listen.take().unwrap();
                inner.state.scope_view = None;
                inner.monitor = None;
                inner.state.track_audio_epoch(&vfo);
                vfo
            };
            let context = controller.transmit_context(7, 41, Mode::Ft8).unwrap();
            assert_eq!(context.target.rf_epoch, 0);
            let session = crate::transmit_session::TxSession::default();
            let epoch = arm_transmit(&session, &context);
            vfo.rf_epoch = 1;
            controller.0.lock().unwrap().state.track_audio_epoch(&vfo);
            assert!(controller.transmit_context(7, 41, Mode::Ft8).is_err());
            {
                let mut inner = controller.0.lock().unwrap();
                inner.state.slice_states.get_mut("ft8").unwrap().rf_epoch = 1;
                vfo.rf_epoch = 0;
                inner.state.track_audio_epoch(&vfo);
                vfo.rf_epoch = 2;
                vfo.session_id = 40;
                inner.state.track_audio_epoch(&vfo);
            }
            let changed = controller.transmit_context(7, 41, Mode::Ft8).unwrap();
            assert_eq!(changed.target.rf_epoch, 1);
            let error = session
                .queue(Ok(changed), "CQ K0EDL OJ11", epoch)
                .unwrap_err();
            assert_eq!(error.to_string(), tdigi_core::transmit::text::ARM_REQUIRED);
            let status = controller.status();
            assert!(status.listen.is_none() && status.scope_view.is_none());
        });
    }

    #[cfg(feature = "audio-output")]
    #[test]
    fn transmit_context_rejects_replay_and_inactive_capture() {
        use tdigi_core::{decoder::Mode, session::SlicePhase};
        let replay = transmit_receiver("file");
        during_capture(&replay, || {
            assert!(replay.transmit_context(7, 41, Mode::Ft8).is_err());
        });
        let controller = transmit_receiver("rtlTcp");
        during_capture(&controller, || {
            for phase in [
                SlicePhase::Capturing,
                SlicePhase::Gap,
                SlicePhase::CentreUnverified,
                SlicePhase::OutsideUsableSpan,
                SlicePhase::CaptureEnded,
            ] {
                controller
                    .0
                    .lock()
                    .unwrap()
                    .state
                    .slice_states
                    .get_mut("ft8")
                    .unwrap()
                    .phase = phase;
                assert_eq!(
                    controller.transmit_context(7, 41, Mode::Ft8).is_ok(),
                    phase == SlicePhase::Capturing
                );
            }
        });
    }

    #[cfg(feature = "audio-output")]
    #[test]
    fn transmit_context_requires_the_requested_mode_on_the_primary_dial() {
        use crate::transmit_session::TxSession;
        use tdigi_core::{decoder::Mode, transmit::text};
        let controller = transmit_receiver("rtlTcp");
        during_capture(&controller, || {
            {
                let mut inner = controller.0.lock().unwrap();
                let plan = inner.state.session_requested.as_mut().unwrap();
                let mut ft4 = plan.slices[0].clone();
                ft4.name = "ft4".into();
                ft4.mode = "FT4".into();
                ft4.offset_hz = 6_000;
                ft4.dial_hz += ft4.offset_hz;
                plan.slices.push(ft4);
                let mut other = inner.state.slice_states["ft8"].clone();
                other.mode = Mode::Ft4;
                other.slice = "ft4".into();
                other.dial_hz = 14_080_000;
                other.offset_hz = Some(6_000);
                inner.state.slice_states.insert("ft4".into(), other);
            }
            assert!(controller.transmit_context(7, 41, Mode::Ft4).is_err());
            assert!(controller.transmit_context(7, 41, Mode::Ft8).is_ok());
            {
                let mut inner = controller.0.lock().unwrap();
                let plan = inner.state.session_requested.as_mut().unwrap();
                plan.slices[1].dial_hz = plan.dial_hz;
                plan.slices[1].offset_hz = 0;
            }
            assert!(controller.transmit_context(7, 41, Mode::Ft4).is_err());
            {
                let mut inner = controller.0.lock().unwrap();
                let capture = inner.state.slice_states.get_mut("ft4").unwrap();
                capture.dial_hz = 14_074_000;
                capture.offset_hz = Some(0);
            }
            let approved = controller.transmit_context(7, 41, Mode::Ft4).unwrap();
            assert_eq!(approved.target.dial_hz, 14_074_000);
            assert_eq!(approved.target.mode, Mode::Ft4);
            let session = TxSession::default();
            let epoch = arm_transmit(&session, &approved);
            let other = controller.transmit_context(7, 41, Mode::Ft8).unwrap();
            let error = session
                .queue(Ok(other), "CQ K0EDL OJ11", epoch)
                .unwrap_err();
            assert_eq!(error.to_string(), text::ARM_REQUIRED);
            assert!(!session.status().armed);
            assert!(!session.status().active);
            {
                let mut inner = controller.0.lock().unwrap();
                inner.state.effective.as_mut().unwrap().dial_hz += 1;
            }
            assert!(controller.transmit_context(7, 41, Mode::Ft4).is_err());
        });
        for source in ["ic7760", "usbAudio", "usbIq"] {
            let receiver = transmit_receiver(source);
            during_capture(&receiver, || {
                receiver
                    .0
                    .lock()
                    .unwrap()
                    .state
                    .effective
                    .as_mut()
                    .unwrap()
                    .center_hz += 1;
                assert_eq!(
                    receiver
                        .transmit_context(7, 41, Mode::Ft8)
                        .err()
                        .unwrap()
                        .message,
                    text::BAND_UNAVAILABLE
                );
            });
        }
    }

    #[cfg(feature = "audio-output")]
    #[test]
    fn transmit_context_follows_the_tracked_dial_and_invalidates_arm_on_a_sideband_change() {
        use crate::transmit_session::TxSession;
        use tdigi_core::{decoder::Mode, transmit::text};

        for source in ["usbAudio", "usbIq"] {
            let controller = transmit_receiver(source);
            during_capture(&controller, || {
                let dial = 7_074_000;
                {
                    let mut inner = controller.0.lock().unwrap();
                    inner
                        .state
                        .session_requested
                        .as_mut()
                        .unwrap()
                        .follow_dial(dial);
                    let active = inner.state.effective.as_mut().unwrap();
                    active.readback = "rigctld";
                    active.center_hz = dial;
                    active.dial_hz = dial;
                    let vfo = inner.state.listen.as_mut().unwrap();
                    vfo.center_hz = dial;
                    vfo.plan.dial_hz = dial;
                    vfo.rf_epoch = 1;
                    let capture = inner.state.slice_states.get_mut("ft8").unwrap();
                    capture.dial_hz = dial;
                    capture.rf_epoch = 1;
                }
                let context = controller.transmit_context(7, 41, Mode::Ft8).unwrap();
                assert_eq!(context.target.dial_hz, dial as u64);
                let session = TxSession::default();
                let epoch = arm_transmit(&session, &context);
                {
                    let mut inner = controller.0.lock().unwrap();
                    let vfo = inner.state.listen.as_mut().unwrap();
                    vfo.plan.mode = ListenMode::Lsb;
                    vfo.rf_epoch += 1;
                }
                assert!(controller.transmit_context(7, 41, Mode::Ft8).is_err());
                controller
                    .0
                    .lock()
                    .unwrap()
                    .state
                    .slice_states
                    .get_mut("ft8")
                    .unwrap()
                    .rf_epoch = 2;
                let changed = controller.transmit_context(7, 41, Mode::Ft8).unwrap();
                let error = session
                    .queue(Ok(changed), "CQ K0EDL OJ11", epoch)
                    .unwrap_err();
                assert_eq!(error.to_string(), text::ARM_REQUIRED);
                assert!(!session.status().armed);
                assert!(!session.status().active);
            });
        }
    }

    #[cfg(feature = "audio-output")]
    #[test]
    fn transmit_context_rejects_secondary_kiwi_and_consumes_arm_on_primary_loss() {
        use crate::transmit_session::TxSession;
        use tdigi_core::{
            decoder::Mode,
            source::multi_kiwi::{ConnectionPhase, KiwiSliceStatus},
            transmit::text,
        };
        let controller = transmit_receiver("webSdr");
        during_capture(&controller, || {
            {
                let mut inner = controller.0.lock().unwrap();
                let plan = inner.state.session_requested.as_mut().unwrap();
                plan.slices[0].name = "kiwi1-ft8".into();
                let mut secondary = plan.slices[0].clone();
                secondary.name = "kiwi2-ft4".into();
                secondary.mode = "FT4".into();
                plan.slices.push(secondary);
                inner.state.listen = None;
                let base = inner.state.slice_states.remove("ft8").unwrap();
                for id in [0, 1] {
                    let capture = SliceState {
                        receiver_id: format!("kiwi{}", id + 1),
                        slice: if id == 0 {
                            "kiwi1-ft8".into()
                        } else {
                            "kiwi2-ft4".into()
                        },
                        mode: if id == 0 { Mode::Ft8 } else { Mode::Ft4 },
                        rf_epoch: 1,
                        ..base.clone()
                    };
                    inner
                        .state
                        .slice_states
                        .insert(capture.slice.clone(), capture);
                    inner.state.kiwi_slices.insert(
                        id,
                        KiwiSliceStatus {
                            id,
                            receiver: format!("kiwi{}", id + 1),
                            center_hz: 14_074_000,
                            rate_hz: 12_000,
                            phase: ConnectionPhase::Connected,
                            attempt: 1,
                            retry_in_ms: None,
                            error: None,
                            negotiated_slices: Vec::new(),
                        },
                    );
                }
            }
            assert!(controller.transmit_context(7, 41, Mode::Ft4).is_err());
            let session = TxSession::default();
            let approved = controller.transmit_context(7, 41, Mode::Ft8).unwrap();
            let epoch = arm_transmit(&session, &approved);
            {
                let mut inner = controller.0.lock().unwrap();
                inner.state.kiwi_slices.get_mut(&0).unwrap().attempt += 1;
            }
            assert!(controller.transmit_context(7, 41, Mode::Ft8).is_err());
            controller
                .0
                .lock()
                .unwrap()
                .state
                .slice_states
                .get_mut("kiwi1-ft8")
                .unwrap()
                .rf_epoch = 2;
            let reconnected = controller.transmit_context(7, 41, Mode::Ft8).unwrap();
            let stale = session.queue(Ok(reconnected), "CQ K0EDL OJ11", epoch);
            assert_eq!(stale.unwrap_err().to_string(), text::ARM_REQUIRED);
            assert!(!session.status().armed);
            let current = controller.transmit_context(7, 41, Mode::Ft8).unwrap();
            let epoch = arm_transmit(&session, &current);
            {
                let mut inner = controller.0.lock().unwrap();
                let plan = inner.state.session_requested.as_mut().unwrap();
                plan.slices[0].decoder_available = false;
                plan.slices[1].mode = "FT8".into();
                inner.state.slice_states.get_mut("kiwi2-ft4").unwrap().mode = Mode::Ft8;
                inner.state.kiwi_slices.get_mut(&0).unwrap().phase = ConnectionPhase::Dropped;
            }
            let send = controller
                .transmit_context(7, 41, Mode::Ft8)
                .map_err(|e| e.message.into());
            let error = session.queue(send, "CQ K0EDL OJ11", epoch).unwrap_err();
            assert_eq!(error.to_string(), text::RECEIVER_UNAVAILABLE);
            assert!(!session.status().armed);
            assert!(!session.status().active);
        });
    }

    #[test]
    fn cw_record_exposes_measured_metadata_without_slot_metrics() {
        let mut state = Snapshot::default();
        state.record_received(ReceiveRecord::Cw(CwRecord {
            lower_sideband: false,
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
                    lower_sideband: false,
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
                produced: 1,
                epoch: 0,
                center_hz: 14_050_000,
                rate_hz: 240_000,
                dial_hz: 14_074_000,
                bins: vec![255; BINS],
                receiver_id: "default".into(),
                view_revision: 0,
                first_bin_hz: 13_930_000.0,
                bin_hz: 240_000.0 / BINS as f64,
                view_low_hz: 13_930_000.0,
                view_high_hz: 14_170_000.0,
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
        let frame = serde_json::to_value(&update.spectrum).unwrap();
        assert_eq!(frame["produced"], status["spectrumProduced"]);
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

    #[test]
    fn replay_import_keeps_local_decoder_and_disables_reporting() {
        use std::net::UdpSocket;
        use tdigi_core::wsjt_udp::encode::{CLOSE, HEARTBEAT};

        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let profile = dir.join("config.yaml");
        let replay = dir.join("replay.yaml");
        let fallback = dir.join("local-jt9");
        let local = UdpSocket::bind("127.0.0.1:0").unwrap();
        let imported = UdpSocket::bind("127.0.0.1:0").unwrap();
        local
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        imported.set_nonblocking(true).unwrap();
        let receive_kind = || {
            let mut packet = [0; 2048];
            let (len, _) = local.recv_from(&mut packet).unwrap();
            u32::from_be_bytes(packet[..len][8..12].try_into().unwrap())
        };

        let save = |path: &Path, mut settings: Settings, decoder: PathBuf, target: &UdpSocket| {
            settings.decode.fallback_path = Some(decoder);
            settings.station.grid = "FN42".into();
            let consent = &mut settings.reporting.psk_reporter;
            consent.enabled = true;
            consent.confirmed_call = settings.station.call.clone();
            consent.confirmed_grid = settings.station.grid.clone();
            let target = target.local_addr().unwrap();
            settings.reporting.wsjtx_udp.enabled = true;
            settings.reporting.wsjtx_udp.host = target.ip().to_string();
            settings.reporting.wsjtx_udp.port = target.port();
            SettingsFile::load(path).unwrap().save(settings).unwrap();
        };
        let mut owned = Settings::default();
        owned.station.call = "N1DQ".into();
        save(&profile, owned, fallback.clone(), &local);
        let original = fs::read(&profile).unwrap();
        let recording = Settings::parse(
            &include_str!("../../../examples/m1-file.yaml")
                .replace("../demo-iq/sample.cf32", "sample.cf32"),
        )
        .unwrap();
        save(&replay, recording, dir.join("imported-jt9"), &imported);
        fs::write(dir.join("sample.cf32"), vec![0u8; 2048 * 8]).unwrap();
        discovery::tests::create(&dir.join("decoders/ws").join(discovery::BASENAME));

        let controller = Controller::default()
            .with_settings_smoke(true)
            .with_offline_reporter(true);
        controller.configure_startup(profile.clone());
        assert!(controller.settings_view().reporter.enabled);
        assert_eq!(receive_kind(), HEARTBEAT);
        controller
            .start(replay.clone(), None, dir.into(), true)
            .unwrap();
        wait_until(|| !controller.status().phase.active());
        let state = controller.status();
        assert_eq!(state.phase, Phase::Finished, "{:?}", state.last_error);
        assert!(state.slice_states.contains_key("ft8"));
        let view = controller.settings_view();
        assert_eq!(view.settings.imported_config, Some(replay));
        assert!(!view.settings.reporting.psk_reporter.enabled);
        assert!(!view.settings.reporting.wsjtx_udp.enabled);
        assert!(!view.reporter.enabled);
        assert!(!view.wsjtx.enabled, "{:?}", view.wsjtx);
        assert!(view.wsjtx.target.is_none());
        assert_eq!(view.settings.decode.fallback_path.as_ref(), Some(&fallback));
        assert_eq!(
            state.session_requested.unwrap().decoder_fallback,
            Some(fallback)
        );
        assert_eq!(fs::read(profile).unwrap(), original);

        wait_until(|| {
            let kind = receive_kind();
            assert!(matches!(kind, HEARTBEAT | CLOSE));
            kind == CLOSE
        });
        assert_eq!(
            imported.recv_from(&mut [0; 2048]).unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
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

    #[cfg(unix)]
    #[test]
    fn stop_interrupts_jt9_discovery_for_replay_and_multi_kiwi() {
        let kiwi = r#"swl: true
source:
  type: web_sdr
  url: "ws://127.0.0.1:1"
  rate: 12000
  freq_hz: 14050000
  opted_in: true
  extra_slices:
    - url: "ws://127.0.0.2:1"
      center_hz: 14074000
      slices: [{name: ft8, mode: FT8, offset_hz: 0, decoder: jt9}]
slices: [{name: cw, mode: CW, offset_hz: 0, decoder: cw}]"#;
        for input in [include_str!("../../../examples/m1-file.yaml"), kiwi] {
            let temp = tempfile::tempdir().unwrap();
            let config = temp.path().join("receive.yaml");
            fs::write(&config, input).unwrap();
            let ready = discovery::tests::stalled_probe(temp.path());
            let controller = Controller::default().with_offline_reporter(true);
            let accepted = controller
                .start(config, None, temp.path().into(), false)
                .unwrap();
            wait_until(|| ready.is_file() || controller.status().phase != Phase::Starting);
            let state = controller.status();
            let start = Instant::now();
            let stopping = controller.stop(accepted.session_id);
            assert_eq!(state.phase, Phase::Starting, "{:?}", state.last_error);
            assert_eq!(stopping.phase, Phase::Stopping);
            wait_until(|| !controller.status().phase.active());
            let state = controller.status();
            assert_eq!(state.phase, Phase::Idle);
            assert!(state.last_error.is_none() && state.effective.is_none());
            assert!(start.elapsed() < Duration::from_secs(1));
        }
    }

    #[test]
    fn stop_ends_reporter_eligibility_before_worker_exit() {
        use tdigi_core::{decoder::Mode, session::SlicePhase};

        let controller = Controller::default()
            .with_settings_smoke(true)
            .with_offline_reporter(true);
        let mut settings = controller.settings_view().settings;
        settings.station.call = "N1DQ".into();
        settings.station.grid = "FN42".into();
        controller.apply_settings(0, settings).unwrap();
        let mut settings = controller.settings_view().settings;
        settings.reporting.psk_reporter.enabled = true;
        controller.apply_settings(1, settings).unwrap();

        // Hold the session in Stopping without racing the supervisor's cleanup.
        let cancel = Cancel::new();
        let reporter = {
            let mut inner = controller.0.lock().unwrap();
            inner.cancel = Some(cancel.clone());
            inner.state.session_id = 7;
            inner.state.phase = Phase::Running;
            inner.reporter.clone()
        };
        let slice = SessionEvent::SliceState(SliceState {
            receiver_id: "default".into(),
            session_id: 7,
            rf_epoch: 0,
            slice: "ft8".into(),
            mode: Mode::Ft8,
            phase: SlicePhase::Capturing,
            dial_hz: 14_074_000,
            offset_hz: Some(24_000),
        });
        reporter.set_session_live(true);
        reporter.on_event(&slice);
        let before = controller.settings_view();
        assert!(before.reporter.eligible);

        assert_eq!(controller.stop(6).phase, Phase::Running);
        assert!(!cancel.is_cancelled());
        assert!(controller.settings_view().reporter.eligible);

        let stopped = controller.stop(7);
        assert_eq!(stopped.phase, Phase::Stopping);
        assert!(cancel.is_cancelled());
        let after = controller.settings_view();
        assert!(!after.reporter.eligible);
        assert!(after.reporter.enabled);
        assert_eq!(
            after.settings.reporting.psk_reporter,
            before.settings.reporting.psk_reporter
        );

        reporter.on_event(&slice);
        assert!(!reporter.status().eligible);
        assert_eq!(controller.stop(7).sequence, stopped.sequence);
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
        discovery::tests::create(&decoder);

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

#[cfg(all(test, feature = "audio-output"))]
mod digital_tests {
    use super::*;
    use tdigi_core::{
        decoder::{Mode, Provenance},
        js8::Js8Backend,
        slot::Slot,
        transmit::digital::{Profile, Request},
    };

    #[test]
    #[ignore = "requires JS8Call 2.2 receive and encode adapters"]
    fn directed_js8_matches_a_decoded_sender_in_the_current_capture() {
        let mut settings = Settings::default();
        settings.station.call = "K1ABC".into();
        let target = TransmitTarget {
            mode: Mode::Js8Turbo,
            session_id: 42,
            config_revision: 7,
            rf_epoch: 3,
            dial_hz: 14_078_000,
        };
        let mut request = Request {
            profile: Profile::Js8Turbo,
            message: "K2ABC ACK".into(),
            dial_hz: target.dial_hz as i64,
            max_seconds: 45,
            reply_to_utc: None,
        };
        let cancel = Cancel::new();
        let incoming = request.generate(&settings, &cancel).unwrap();
        let mut pcm = vec![0; 1200];
        pcm.extend(
            incoming
                .first_frame()
                .iter()
                .map(|x| (x * 32767.).round() as i16),
        );
        pcm.resize(target.mode.frames_per_slot(), 0);
        let utc = time::macros::datetime!(2026-12-04 12:00:06 UTC);
        let mut backend = Js8Backend::new(target.mode, "js8".into(), request.dial_hz).unwrap();
        let mut decode = backend
            .decode_slot(
                Slot {
                    utc,
                    pcm,
                    clipped: 0,
                },
                &cancel,
            )
            .unwrap()
            .decodes
            .remove(0);
        let controller = Controller::default();
        let record = |decode| {
            let mut inner = controller.0.lock().unwrap();
            inner.state.session_id = target.session_id;
            inner.state.record_received_at(
                ReceiveRecord::Digital(decode),
                Some(RfContext {
                    receiver_id: "default".into(),
                    session_id: target.session_id,
                    rf_epoch: target.rf_epoch,
                    slice_id: "js8".into(),
                }),
                None,
                "",
            );
        };
        request.message = "K1ABC MSG HELLO".into();
        record(decode.clone());
        assert_eq!(controller.observed_js8_slot(target, &request), None);
        decode.provenance = Provenance::Live;
        record(decode);
        assert_eq!(
            controller.observed_js8_slot(target, &request).as_deref(),
            Some("2026-12-04T12:00:06Z")
        );
        for changed in [
            TransmitTarget {
                mode: Mode::Js8Fast,
                ..target
            },
            TransmitTarget {
                rf_epoch: 4,
                ..target
            },
            TransmitTarget {
                session_id: 43,
                ..target
            },
        ] {
            assert_eq!(controller.observed_js8_slot(changed, &request), None);
        }
        request.dial_hz += 1;
        assert_eq!(controller.observed_js8_slot(target, &request), None);
        request.dial_hz -= 1;
        request.message = "K3ABC ACK".into();
        assert_eq!(controller.observed_js8_slot(target, &request), None);
    }
}
