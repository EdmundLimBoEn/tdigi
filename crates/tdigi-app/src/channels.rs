use std::{
    collections::{BTreeMap, VecDeque},
    path::PathBuf,
    sync::{Arc, Condvar, Mutex},
    thread,
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};
use tdigi_core::{
    Cancel, Session,
    config::{Config, open_source, validate_desktop},
    reporter::{ParsedMessage, parse_message},
    session::{ReceiveRecord, SessionEvent},
};
use time::format_description::well_known::Rfc3339;

use crate::{
    controller::{CommandError, Record, decoder_for_slices},
    picker::Applied,
};

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChannelStatus {
    pub id: String,
    pub radio_id: String,
    pub receiver_id: String,
    pub dial_hz: i64,
    pub modes: Vec<String>,
    pub phase: &'static str,
    pub error: Option<String>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChannelRecord {
    pub sequence: u64,
    pub channel_id: String,
    pub radio_id: String,
    pub receiver_id: String,
    pub slot_utc: String,
    pub mark_start_utc: Option<String>,
    pub slice: String,
    pub mode: String,
    pub dial_hz: i64,
    pub df_hz: u32,
    pub snr_db: Option<i32>,
    pub dt_s: Option<f64>,
    pub wpm: Option<f32>,
    pub message: String,
    pub parsed_message: Option<ParsedMessage>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChannelSnapshot {
    pub revision: u64,
    pub channels: Vec<ChannelStatus>,
    pub records: VecDeque<ChannelRecord>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StartRequest {
    pub id: String,
    pub radio_id: String,
    pub receiver_id: String,
    pub config: Config,
    pub password: Option<String>,
    pub fallback: Option<PathBuf>,
}

struct Channel {
    status: ChannelStatus,
    generation: u64,
    cancel: Cancel,
    removing: bool,
    saved_plan: Option<(Applied, PathBuf)>,
    web_server: Option<String>,
}

struct ChannelSpec {
    id: String,
    radio_id: String,
    receiver_id: String,
    dial_hz: i64,
    modes: Vec<String>,
    expected_generation: Option<u64>,
    saved_plan: Option<(Applied, PathBuf)>,
    web_server: Option<String>,
}

#[derive(Default)]
struct WebServer {
    limit: Option<usize>,
    backoff_until: Option<Instant>,
}

fn web_server(source: &tdigi_core::config::Source) -> Option<String> {
    let tdigi_core::config::Source::WebSdr { url, .. } = source else {
        return None;
    };
    let rest = url
        .trim()
        .strip_prefix("ws://")
        .or_else(|| url.trim().strip_prefix("wss://"))?;
    Some(rest.split(['/', '?']).next()?.to_ascii_lowercase())
}

#[derive(Default)]
struct State {
    revision: u64,
    next_generation: u64,
    next_record: u64,
    closing: bool,
    channels: BTreeMap<String, Channel>,
    records: VecDeque<ChannelRecord>,
    last_primary: Option<(u64, u64)>,
    web_servers: BTreeMap<String, WebServer>,
}

#[derive(Clone, Default)]
pub struct ChannelManager(Arc<(Mutex<State>, Condvar)>);

impl ChannelManager {
    pub fn ingest_primary(&self, records: &[Arc<Record>]) {
        let mut state = self.0.0.lock().unwrap();
        for record in records {
            let key = (record.session_id, record.sequence);
            if state.last_primary.is_some_and(|last| key <= last) {
                continue;
            }
            state.next_record += 1;
            let sequence = state.next_record;
            if state.records.len() == 500 {
                state.records.pop_front();
            }
            state.records.push_back(record.as_channel_record(sequence));
            state.last_primary = Some(key);
            state.revision += 1;
        }
    }

    pub fn start_selected(
        &self,
        id: String,
        plan: Applied,
        resource: PathBuf,
    ) -> Result<ChannelStatus, CommandError> {
        self.start_selected_at(id, plan, resource, None)
    }

    fn start_selected_at(
        &self,
        id: String,
        plan: Applied,
        resource: PathBuf,
        expected_generation: Option<u64>,
    ) -> Result<ChannelStatus, CommandError> {
        let requested = plan.requested();
        let radio_id = requested.label.clone();
        let receiver_id = match &plan.config.source {
            tdigi_core::config::Source::Ic7760 { receiver, .. } => receiver.clone(),
            tdigi_core::config::Source::Soapy { channel, .. } => channel.to_string(),
            _ => "default".into(),
        };
        let saved_plan = plan.clone();
        let saved_resource = resource.clone();
        let spec = ChannelSpec {
            id,
            radio_id,
            receiver_id,
            dial_hz: requested.dial_hz,
            modes: requested
                .slices
                .iter()
                .map(|slice| slice.mode.clone())
                .collect(),
            expected_generation,
            saved_plan: Some((saved_plan, saved_resource)),
            web_server: web_server(&plan.config.source),
        };
        self.start(spec, move |cancel| {
            let decoder = decoder_for_slices(
                &plan.config.slices,
                &resource,
                plan.decoder_fallback.as_deref(),
            )
            .map_err(|error| error.message)?;
            let source = plan.open(cancel).map_err(|error| error.to_string())?;
            Session::new_multi_with_depth(source, &plan.config.slices, &decoder, plan.config.depth)
                .map_err(|error| error.to_string())
        })
    }

    pub fn restart(&self, id: &str) -> Result<ChannelStatus, CommandError> {
        let (generation, plan, resource) = self
            .0
            .0
            .lock()
            .unwrap()
            .channels
            .get(id)
            .and_then(|channel| {
                channel
                    .saved_plan
                    .clone()
                    .map(|(plan, resource)| (channel.generation, plan, resource))
            })
            .ok_or_else(|| CommandError::new("Config", "pending:channel.invalid", None))?;
        self.start_selected_at(id.to_owned(), plan, resource, Some(generation))
    }

    pub fn snapshot(&self) -> ChannelSnapshot {
        let state = self.0.0.lock().unwrap();
        ChannelSnapshot {
            revision: state.revision,
            channels: state
                .channels
                .values()
                .map(|channel| channel.status.clone())
                .collect(),
            records: state.records.clone(),
        }
    }

    pub fn start_config(
        &self,
        request: StartRequest,
        resource: PathBuf,
    ) -> Result<ChannelStatus, CommandError> {
        let StartRequest {
            id,
            radio_id,
            receiver_id,
            mut config,
            password,
            fallback,
        } = request;
        if let tdigi_core::config::Source::WebSdr {
            password: saved, ..
        } = &mut config.source
        {
            *saved = password
                .filter(|value| !value.trim().is_empty())
                .map(Into::into);
        } else if password.is_some() {
            return Err(CommandError::new("Config", "pending:channel.invalid", None));
        }
        validate_desktop(&config).map_err(|error| CommandError::new("Config", error, None))?;
        let center = config.source.rate_and_center().1;
        let spec = ChannelSpec {
            id,
            radio_id,
            receiver_id,
            dial_hz: center + config.slices[0].offset_hz,
            modes: config
                .slices
                .iter()
                .map(|slice| slice.mode.to_string())
                .collect(),
            expected_generation: None,
            saved_plan: None,
            web_server: web_server(&config.source),
        };
        self.start(spec, move |cancel| {
            let decoder = decoder_for_slices(&config.slices, &resource, fallback.as_deref())
                .map_err(|error| error.message)?;
            let source = open_source(config.source, cancel).map_err(|error| error.to_string())?;
            Session::new_multi_with_depth(source, &config.slices, &decoder, config.depth)
                .map_err(|error| error.to_string())
        })
    }

    fn start(
        &self,
        spec: ChannelSpec,
        open: impl FnOnce(&Cancel) -> Result<Session, String> + Send + 'static,
    ) -> Result<ChannelStatus, CommandError> {
        let ChannelSpec {
            id,
            radio_id,
            receiver_id,
            dial_hz,
            modes,
            expected_generation,
            saved_plan,
            web_server,
        } = spec;
        if id == "primary"
            || id == "all"
            || [&id, &radio_id, &receiver_id].iter().any(|value| {
                value.is_empty() || value.len() > 128 || value.chars().any(char::is_control)
            })
        {
            return Err(CommandError::new("Config", "pending:channel.invalid", None));
        }
        let (lock, wake) = &*self.0;
        let mut state = lock.lock().unwrap();
        let existing = state.channels.get(&id);
        if state.closing
            || match expected_generation {
                Some(expected) => existing.is_none_or(|channel| {
                    channel.generation != expected
                        || matches!(channel.status.phase, "starting" | "running" | "stopping")
                }),
                None => existing.is_some(),
            }
        {
            return Err(CommandError::new("Busy", "pending:channel.busy", None));
        }
        if let Some(server) = &web_server
            && let Some(policy) = state.web_servers.get(server)
        {
            if policy
                .backoff_until
                .is_some_and(|until| Instant::now() < until)
            {
                return Err(CommandError::new("Busy", "pending:websdr.backoff", None));
            }
            let active = state
                .channels
                .values()
                .filter(|channel| {
                    channel.web_server.as_ref() == Some(server)
                        && matches!(channel.status.phase, "starting" | "running" | "stopping")
                })
                .count();
            if policy.limit.is_some_and(|limit| active >= limit) {
                return Err(CommandError::new(
                    "Busy",
                    format!("pending:websdr.too_busy {}", policy.limit.unwrap()),
                    None,
                ));
            }
        }
        state.next_generation = state
            .next_generation
            .checked_add(1)
            .ok_or_else(|| CommandError::new("Config", "pending:channel.invalid", None))?;
        let generation = state.next_generation;
        let cancel = Cancel::new();
        let status = ChannelStatus {
            id: id.clone(),
            radio_id,
            receiver_id,
            dial_hz,
            modes,
            phase: "starting",
            error: None,
        };
        state.channels.insert(
            id.clone(),
            Channel {
                status: status.clone(),
                generation,
                cancel: cancel.clone(),
                removing: false,
                saved_plan,
                web_server,
            },
        );
        state.revision += 1;
        let manager = self.clone();
        let result = thread::Builder::new()
            .name("decode-channel".into())
            .spawn(move || {
                let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    let session = open(&cancel)?;
                    if cancel.is_cancelled() {
                        return Ok(());
                    }
                    manager.set_running(&id, generation);
                    session
                        .run_events(&cancel, |event| manager.event(&id, generation, event), None)
                        .map(|_| ())
                        .map_err(|error| error.to_string())
                }))
                .unwrap_or_else(|_| Err("pending:channel.worker_failed".into()));
                manager.finished(&id, generation, outcome);
            });
        if let Err(error) = result {
            state.channels.remove(&status.id);
            state.revision += 1;
            wake.notify_all();
            return Err(CommandError::new("Worker", error, None));
        }
        Ok(status)
    }

    fn set_running(&self, id: &str, generation: u64) {
        let mut state = self.0.0.lock().unwrap();
        if let Some(channel) = state.channels.get_mut(id)
            && channel.generation == generation
            && !channel.cancel.is_cancelled()
        {
            channel.status.phase = "running";
            state.revision += 1;
        }
    }

    fn event(&self, id: &str, generation: u64, event: SessionEvent) {
        let record = match event {
            SessionEvent::Decode(record) | SessionEvent::DecodeInEpoch { record, .. } => record,
            _ => return,
        };
        let mut state = self.0.0.lock().unwrap();
        let Some(channel) = state.channels.get(id) else {
            return;
        };
        if channel.generation != generation || channel.cancel.is_cancelled() {
            return;
        }
        let status = channel.status.clone();
        state.next_record += 1;
        let sequence = state.next_record;
        let (slot, mark_start, slice, mode, dial, df, snr, dt, wpm, message, parsed_message) =
            match record {
                ReceiveRecord::Digital(record) => (
                    record.slot_utc,
                    None,
                    record.slice,
                    record.mode.to_string(),
                    record.dial_hz,
                    record.df_hz,
                    Some(record.snr_db),
                    Some(record.dt_s),
                    None,
                    record.message.clone(),
                    parse_message(&record.message),
                ),
                ReceiveRecord::Text(record) => (
                    record.event.utc,
                    None,
                    record.slice,
                    record.mode.to_string(),
                    record.dial_hz,
                    record.event.audio_hz,
                    None,
                    None,
                    None,
                    record.event.text,
                    None,
                ),
                ReceiveRecord::Cw(record) => (
                    record.event.utc,
                    Some(record.event.mark_start_utc),
                    record.slice,
                    "CW".into(),
                    record.dial_hz,
                    record.event.tone_hz.round() as u32,
                    None,
                    None,
                    Some(record.event.wpm),
                    record.event.text,
                    None,
                ),
            };
        if state.records.len() == 500 {
            state.records.pop_front();
        }
        state.records.push_back(ChannelRecord {
            sequence,
            channel_id: status.id,
            radio_id: status.radio_id,
            receiver_id: status.receiver_id,
            slot_utc: slot.format(&Rfc3339).unwrap_or_default(),
            mark_start_utc: mark_start.and_then(|stamp| stamp.format(&Rfc3339).ok()),
            slice,
            mode,
            dial_hz: dial,
            df_hz: df,
            snr_db: snr,
            dt_s: dt,
            wpm,
            message,
            parsed_message,
        });
        state.revision += 1;
    }

    fn finished(&self, id: &str, generation: u64, result: Result<(), String>) {
        let (lock, wake) = &*self.0;
        let mut state = lock.lock().unwrap();
        let Some(channel) = state.channels.get_mut(id) else {
            return;
        };
        if channel.generation != generation {
            return;
        }
        let web_server = channel.web_server.clone();
        if channel.removing {
            state.channels.remove(id);
        } else if channel.cancel.is_cancelled() {
            channel.status.phase = "idle";
        } else if let Err(error) = result {
            if let Some(server) = web_server
                && (error.starts_with("pending:websdr.too_busy")
                    || error.starts_with("pending:websdr.backoff"))
            {
                let policy = state.web_servers.entry(server).or_default();
                if let Some(limit) = error
                    .strip_prefix("pending:websdr.too_busy ")
                    .and_then(|value| value.trim().parse::<usize>().ok())
                    .filter(|limit| *limit > 0)
                {
                    policy.limit = Some(limit);
                }
                policy.backoff_until = Some(Instant::now() + Duration::from_secs(30));
            }
            let channel = state.channels.get_mut(id).unwrap();
            channel.status.phase = "failed";
            channel.status.error = Some(error);
        } else {
            channel.status.phase = "finished";
        }
        state.revision += 1;
        wake.notify_all();
    }

    pub fn remove(&self, id: &str) {
        let mut state = self.0.0.lock().unwrap();
        if let Some(channel) = state.channels.get_mut(id) {
            if matches!(channel.status.phase, "starting" | "running" | "stopping") {
                channel.removing = true;
                channel.status.phase = "stopping";
                channel.cancel.cancel();
            } else {
                state.channels.remove(id);
            }
            state.revision += 1;
        }
    }

    pub fn stop(&self, id: &str) {
        let mut state = self.0.0.lock().unwrap();
        if let Some(channel) = state.channels.get_mut(id)
            && matches!(channel.status.phase, "starting" | "running")
        {
            channel.status.phase = "stopping";
            channel.cancel.cancel();
            state.revision += 1;
        }
    }

    pub fn close(&self) {
        let (lock, wake) = &*self.0;
        let mut state = lock.lock().unwrap();
        state.closing = true;
        for channel in state.channels.values_mut() {
            if matches!(channel.status.phase, "starting" | "running" | "stopping") {
                channel.cancel.cancel();
                channel.status.phase = "stopping";
            }
        }
        while state
            .channels
            .values()
            .any(|channel| channel.status.phase == "stopping")
        {
            state = wake.wait(state).unwrap();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use num_complex::Complex32;
    use std::{path::Path, sync::mpsc, time::Duration};
    use tdigi_core::{
        config::Slice,
        decoder::Mode,
        radio::{
            interfaces::{ReceiverBank, ReceiverId},
            loopback::{LoopbackBank, LoopbackReceiver},
        },
        source::SourceInfo,
    };
    use tungstenite::{Message, accept};

    fn spec(id: &str, radio: &str) -> ChannelSpec {
        ChannelSpec {
            id: id.into(),
            radio_id: radio.into(),
            receiver_id: id.into(),
            dial_hz: 0,
            modes: Vec::new(),
            expected_generation: None,
            saved_plan: None,
            web_server: None,
        }
    }

    fn samples() -> Vec<Complex32> {
        const RATE: usize = 24_000;
        const DIT: usize = RATE * 60 / 1000;
        let mut marks = vec![false; RATE / 2];
        for (character, gap) in [
            ("-.-.", 3),
            ("--.-", 7),
            ("-", 3),
            (".", 3),
            ("...", 3),
            ("-", 7),
        ] {
            for (index, symbol) in character.chars().enumerate() {
                if index != 0 {
                    marks.extend(std::iter::repeat_n(false, DIT));
                }
                marks.extend(std::iter::repeat_n(
                    true,
                    DIT * if symbol == '-' { 3 } else { 1 },
                ));
            }
            marks.extend(std::iter::repeat_n(false, DIT * gap));
        }
        marks.extend(std::iter::repeat_n(false, RATE * 2));
        marks
            .into_iter()
            .enumerate()
            .map(|(index, mark)| {
                let angle = std::f32::consts::TAU * 7_700.0 * index as f32 / RATE as f32;
                Complex32::from_polar(if mark { 1.0 } else { 0.0 }, angle)
            })
            .collect()
    }

    fn wait_finished(manager: &ChannelManager) -> ChannelSnapshot {
        let (lock, wake) = &*manager.0;
        let state = lock.lock().unwrap();
        let (state, result) = wake
            .wait_timeout_while(state, Duration::from_secs(60), |state| {
                state.channels.values().any(|channel| {
                    matches!(channel.status.phase, "starting" | "running" | "stopping")
                })
            })
            .unwrap();
        assert!(!result.timed_out(), "channels did not finish");
        drop(state);
        manager.snapshot()
    }

    #[test]
    fn loopback_bands_merge_and_one_failure_does_not_stop_the_other() {
        let samples = samples();
        let blocks = samples.len().div_ceil(16_384);
        let receiver = |id: &str, center, failure| LoopbackReceiver {
            id: ReceiverId(id.into()),
            info: SourceInfo {
                rate_hz: 24_000,
                rf_center_hz: center,
                start_utc: time::OffsetDateTime::UNIX_EPOCH,
            },
            samples: samples.clone(),
            fail_after_blocks: failure,
        };
        let mut bank = LoopbackBank::new(vec![
            receiver("main", 7_000_000, Some(blocks)),
            receiver("sub", 14_000_000, None),
        ])
        .unwrap();
        let manager = ChannelManager::default();
        for id in ["main", "sub"] {
            let source = bank
                .open_iq(&ReceiverId(id.into()), &Cancel::new())
                .unwrap();
            manager
                .start(spec(id, "loopback"), move |_| {
                    Session::new_multi(
                        source,
                        &[Slice {
                            name: "cw".into(),
                            mode: Mode::Cw,
                            offset_hz: 7000,
                            decoder: "cw".into(),
                        }],
                        Path::new(""),
                    )
                    .map_err(|error| error.to_string())
                })
                .unwrap();
        }
        let snapshot = wait_finished(&manager);
        assert_eq!(
            snapshot
                .channels
                .iter()
                .find(|channel| channel.id == "main")
                .unwrap()
                .phase,
            "failed"
        );
        assert_eq!(
            snapshot
                .channels
                .iter()
                .find(|channel| channel.id == "sub")
                .unwrap()
                .phase,
            "finished"
        );
        for (id, dial) in [("main", 7_007_000), ("sub", 14_007_000)] {
            let records: Vec<_> = snapshot
                .records
                .iter()
                .filter(|record| record.channel_id == id)
                .collect();
            assert_eq!(
                records
                    .iter()
                    .map(|record| record.message.as_str())
                    .collect::<String>(),
                "CQ TEST"
            );
            assert!(records.iter().all(|record| record.dial_hz == dial
                && record.receiver_id == id
                && record.radio_id == "loopback"));
        }
        assert!(
            snapshot
                .records
                .iter()
                .zip(snapshot.records.iter().skip(1))
                .all(|(a, b)| a.sequence < b.sequence)
        );
    }

    #[test]
    fn removal_cancels_open_and_waits_for_resource_release() {
        struct Dropped(mpsc::Sender<()>);
        impl Drop for Dropped {
            fn drop(&mut self) {
                let _ = self.0.send(());
            }
        }
        let manager = ChannelManager::default();
        let (entered_tx, entered_rx) = mpsc::channel();
        let (released_tx, released_rx) = mpsc::channel();
        let (finish_tx, finish_rx) = mpsc::channel();
        manager
            .start(spec("a", "radio"), move |cancel| {
                let _resource = Dropped(released_tx);
                entered_tx.send(()).unwrap();
                while !cancel.is_cancelled() {
                    thread::sleep(Duration::from_millis(10));
                }
                finish_rx.recv_timeout(Duration::from_secs(5)).unwrap();
                Err("cancelled".into())
            })
            .unwrap();
        entered_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        manager.remove("a");
        assert_eq!(manager.snapshot().channels[0].phase, "stopping");
        assert!(
            manager
                .start(spec("a", "radio"), |_| Err("unexpected".into()))
                .is_err()
        );
        finish_tx.send(()).unwrap();
        released_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(wait_finished(&manager).channels.is_empty());
    }

    #[test]
    fn stale_restart_cannot_replace_a_new_channel_with_the_same_id() {
        let manager = ChannelManager::default();
        manager
            .start(spec("a", "radio"), |_| Err("first".into()))
            .unwrap();
        wait_finished(&manager);
        let generation = manager.0.0.lock().unwrap().channels["a"].generation;
        manager.remove("a");
        manager
            .start(spec("a", "radio"), |_| Err("second".into()))
            .unwrap();
        wait_finished(&manager);
        let mut stale = spec("a", "radio");
        stale.expected_generation = Some(generation);
        assert!(manager.start(stale, |_| Err("stale".into())).is_err());
        let snapshot = manager.snapshot();
        assert_eq!(snapshot.channels[0].error.as_deref(), Some("second"));
    }

    #[test]
    fn kiwi_busy_rejection_leaves_other_channels_running_and_backs_off() {
        use std::net::TcpListener;
        use tdigi_core::source::kiwi::{KiwiIqConfig, KiwiIqSource};

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let (release_tx, release_rx) = mpsc::channel();
        let release_rx = Arc::new(Mutex::new(release_rx));
        let server = thread::spawn(move || {
            let mut workers = Vec::new();
            for number in 0..3 {
                let (tcp, _) = listener.accept().unwrap();
                tcp.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
                let release = release_rx.clone();
                workers.push(thread::spawn(move || {
                    let mut socket = accept(tcp).unwrap();
                    assert!(socket.read().unwrap().is_text());
                    assert!(socket.read().unwrap().is_text());
                    if number == 2 {
                        socket
                            .send(Message::binary(b"MSG too_busy=2".to_vec()))
                            .unwrap();
                        return;
                    }
                    for message in ["badp=0", "audio_rate=12000", "sample_rate=12000"] {
                        socket
                            .send(Message::binary(format!("MSG {message}").into_bytes()))
                            .unwrap();
                    }
                    for _ in 0..7 {
                        assert!(socket.read().unwrap().is_text());
                    }
                    let mut samples = b"SND".to_vec();
                    samples.push(0x8c);
                    samples.extend(1u32.to_le_bytes());
                    samples.extend(0u16.to_be_bytes());
                    samples.extend([0; 10]);
                    for _ in 0..1024 {
                        samples.extend(1i16.to_le_bytes());
                        samples.extend(0i16.to_le_bytes());
                    }
                    socket.send(Message::binary(samples)).unwrap();
                    let _ = release
                        .lock()
                        .unwrap()
                        .recv_timeout(Duration::from_secs(10));
                }));
            }
            for worker in workers {
                worker.join().unwrap();
            }
        });
        let manager = ChannelManager::default();
        let start = |id: &str, dial| {
            let mut request = spec(id, "kiwi");
            request.web_server = Some(address.to_string());
            manager.start(request, move |cancel| {
                let source = KiwiIqSource::connect(
                    KiwiIqConfig {
                        url: format!("ws://{address}"),
                        password: None,
                        callsign: "N0CALL".into(),
                        dial_hz: dial,
                        low_cut_hz: -5000,
                        high_cut_hz: 5000,
                        opted_in: true,
                    },
                    cancel,
                )
                .map_err(|error| error.to_string())?;
                Session::new_multi(
                    Box::new(source),
                    &[Slice {
                        name: "cw".into(),
                        mode: Mode::Cw,
                        offset_hz: 0,
                        decoder: "cw".into(),
                    }],
                    Path::new(""),
                )
                .map_err(|error| error.to_string())
            })
        };
        start("40m", 7_074_000).unwrap();
        start("20m", 14_074_000).unwrap();
        let deadline = Instant::now() + Duration::from_secs(8);
        while manager
            .snapshot()
            .channels
            .iter()
            .filter(|channel| channel.phase == "running")
            .count()
            != 2
        {
            assert!(Instant::now() < deadline, "Kiwi channels did not start");
            thread::sleep(Duration::from_millis(10));
        }
        start("busy", 10_136_000).unwrap();
        while manager
            .snapshot()
            .channels
            .iter()
            .find(|channel| channel.id == "busy")
            .is_none_or(|channel| channel.phase != "failed")
        {
            assert!(Instant::now() < deadline, "Kiwi rejection not delivered");
            thread::sleep(Duration::from_millis(10));
        }
        let snapshot = manager.snapshot();
        assert!(
            snapshot
                .channels
                .iter()
                .filter(|channel| channel.id != "busy")
                .all(|channel| channel.phase == "running")
        );
        assert_eq!(
            snapshot
                .channels
                .iter()
                .find(|channel| channel.id == "busy")
                .unwrap()
                .error
                .as_deref(),
            Some("pending:websdr.too_busy 2")
        );
        assert_eq!(
            start("retry", 21_074_000).err().unwrap().message,
            "pending:websdr.backoff"
        );
        manager.stop("40m");
        manager.stop("20m");
        wait_finished(&manager);
        release_tx.send(()).unwrap();
        release_tx.send(()).unwrap();
        server.join().unwrap();
    }
}
