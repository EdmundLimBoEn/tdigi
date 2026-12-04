use crate::discovery;
use serde::Serialize;
use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    thread,
};
use tdigi_core::{
    Cancel, Decode, Session, SessionStats,
    config::{Source, load_config, open_source, validate},
};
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
    slot_utc: String,
    slice: String,
    mode: String,
    dial_hz: i64,
    df_hz: u32,
    snr_db: i32,
    dt_s: f64,
    message: String,
    low_confidence: bool,
    off_air: Option<bool>,
    provenance: &'static str,
}
impl Record {
    fn new(session_id: u64, sequence: u64, decode: Decode) -> Self {
        Self {
            session_id,
            sequence,
            slot_utc: decode.slot_utc.format(&Rfc3339).unwrap_or_default(),
            slice: decode.slice,
            mode: decode.mode.to_string(),
            dial_hz: decode.dial_hz,
            df_hz: decode.df_hz,
            snr_db: decode.snr_db,
            dt_s: decode.dt_s,
            message: decode.message,
            low_confidence: decode.low_confidence,
            off_air: decode.off_air,
            provenance: match decode.provenance {
                tdigi_core::decoder::Provenance::Live => "live",
                tdigi_core::decoder::Provenance::Replay => "replay",
            },
        }
    }
}

#[derive(Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Counters {
    slots_decoded: u64,
    slots_dropped: u64,
    clipped_samples: u64,
}
impl From<SessionStats> for Counters {
    fn from(stats: SessionStats) -> Self {
        Self {
            slots_decoded: stats.slots_decoded,
            slots_dropped: stats.slots_dropped,
            clipped_samples: stats.clipped_samples,
        }
    }
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Effective {
    source: &'static str,
    config_path: PathBuf,
    rate_hz: u32,
    center_hz: i64,
    offset_hz: i64,
    dial_hz: i64,
    decoder_path: PathBuf,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub session_id: u64,
    pub sequence: u64,
    pub phase: Phase,
    config_revision: u64,
    swl_locked: bool,
    enabled_source_types: [&'static str; 2],
    effective: Option<Effective>,
    counters: Option<Counters>,
    decoded_records: u64,
    pub records: VecDeque<Record>,
    pub last_error: Option<CommandError>,
}
impl Snapshot {
    fn record_decode(&mut self, decode: Decode) {
        self.sequence += 1;
        self.decoded_records += 1;
        if self.records.len() == 500 {
            self.records.pop_front();
        }
        self.records
            .push_back(Record::new(self.session_id, self.sequence, decode));
    }
}
impl Default for Snapshot {
    fn default() -> Self {
        Self {
            session_id: 0,
            sequence: 0,
            phase: Phase::Idle,
            config_revision: 0,
            swl_locked: true,
            enabled_source_types: ["file", "rtlTcp"],
            effective: None,
            counters: None,
            decoded_records: 0,
            records: VecDeque::new(),
            last_error: None,
        }
    }
}

#[derive(Default)]
struct Inner {
    state: Snapshot,
    cancel: Option<Cancel>,
    closing: bool,
    pending_replay: Option<PathBuf>,
}

#[derive(Clone, Default)]
pub struct Controller(Arc<Mutex<Inner>>);

impl Controller {
    pub fn new(pending_replay: Option<PathBuf>) -> Self {
        Self(Arc::new(Mutex::new(Inner {
            pending_replay,
            ..Inner::default()
        })))
    }

    pub fn snapshot(&self) -> Snapshot {
        self.0.lock().unwrap().state.clone()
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
    ) -> Result<Snapshot, CommandError> {
        let (accepted, cancel) = {
            let mut inner = self.0.lock().unwrap();
            if inner.closing || inner.state.phase.active() {
                return Err(CommandError::new(
                    "Busy",
                    "A receive session is already active or closing",
                    None,
                ));
            }
            let cancel = Cancel::new();
            inner.cancel = Some(cancel.clone());
            let state = &mut inner.state;
            state.session_id += 1;
            state.sequence += 1;
            state.config_revision += 1;
            state.phase = Phase::Starting;
            state.records.clear();
            state.last_error = None;
            state.counters = None;
            state.decoded_records = 0;
            state.effective = None;
            (state.clone(), cancel)
        };
        let generation = accepted.session_id;
        let controller = self.clone();
        // The supervisor publishes the terminal phase only after the session worker has joined.
        thread::spawn(move || {
            let worker_controller = controller.clone();
            let worker = thread::spawn(move || {
                worker_controller.run(
                    generation,
                    &config_path,
                    fallback.as_deref(),
                    &resource,
                    &cancel,
                    replay_only,
                )
            });
            let result = worker.join().unwrap_or_else(|_| {
                Err(CommandError::new("Worker", "Receive worker panicked", None))
            });
            let mut inner = controller.0.lock().unwrap();
            let state = &mut inner.state;
            if state.session_id != generation {
                return;
            }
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
        config_path: &Path,
        fallback: Option<&Path>,
        resource: &Path,
        cancel: &Cancel,
        replay_only: bool,
    ) -> Result<SessionStats, CommandError> {
        let config = load_config(config_path)
            .map_err(|e| CommandError::new("Config", e, Some("configPath")))?;
        let live = matches!(config.source, Source::RtlTcp { .. });
        validate(&config, live && !replay_only)
            .map_err(|e| CommandError::new("Config", e, Some("configPath")))?;
        let (source_type, rate_hz, center_hz) = match &config.source {
            Source::File { rate, freq_hz, .. } => ("file", *rate, *freq_hz),
            Source::RtlTcp {
                rate,
                freq_hz,
                bias_tee,
                ..
            } => {
                if *bias_tee {
                    return Err(CommandError::new(
                        "Config",
                        "Desktop receive requires bias_tee: false",
                        Some("biasTee"),
                    ));
                }
                ("rtlTcp", *rate, *freq_hz)
            }
        };
        let decoder_path = discovery::discover(
            resource,
            std::env::var_os("PATH")
                .iter()
                .flat_map(std::env::split_paths),
            fallback,
        )
        .map_err(|e| CommandError::new("Decoder", e, Some("fallback")))?;
        let slice = config.slices.into_iter().next().expect("validated slice");
        let effective = Effective {
            source: source_type,
            config_path: config_path.to_owned(),
            rate_hz,
            center_hz,
            offset_hz: slice.offset_hz,
            dial_hz: center_hz + slice.offset_hz,
            decoder_path,
        };
        if cancel.is_cancelled() {
            return Ok(SessionStats::default());
        }
        let source =
            open_source(config.source, cancel).map_err(|e| CommandError::new("Open", e, None))?;
        if cancel.is_cancelled() {
            return Ok(SessionStats::default());
        }
        let session = Session::new(source, slice.name, slice.offset_hz, &effective.decoder_path)
            .map_err(|e| CommandError::new("Decoder", e, None))?;
        {
            let mut inner = self.0.lock().unwrap();
            let state = &mut inner.state;
            if state.session_id != generation || state.phase == Phase::Stopping {
                return Ok(SessionStats::default());
            }
            state.effective = Some(effective.clone());
            state.phase = Phase::Running;
            state.sequence += 1;
        }
        session
            .run(cancel, |decode| {
                let mut inner = self.0.lock().unwrap();
                let state = &mut inner.state;
                if state.session_id == generation && state.phase == Phase::Running {
                    state.record_decode(decode);
                }
            })
            .map_err(|e| {
                CommandError::new(
                    "Session",
                    format!("{}: {e}", effective.decoder_path.display()),
                    None,
                )
            })
    }

    pub fn stop(&self, session_id: u64) -> Snapshot {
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
        inner.state.clone()
    }

    pub fn close(&self) {
        let mut inner = self.0.lock().unwrap();
        inner.closing = true;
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
            });
        }
        assert_eq!(state.decoded_records, 501);
        assert_eq!(state.records.len(), 500);
        assert_eq!(state.records.front().unwrap().message, "1");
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
