//! Local WSJT-X UDP output (GridTracker, WRL Logger, JTAlert-style tools).
//!
//! The controller feeds receive events in under its lock; they are handed to
//! a worker thread over a bounded queue so socket I/O never blocks decoding.
//! Each FT8/FT4 slice gets its own WSJT-X client id so a listener can keep
//! per-band state: the first slice seen in a session uses the configured id,
//! later ones append "-2", "-3" and so on. Each id starts with a Heartbeat
//! and gets a Status before its first Decode and on dial or mode changes.
//! Heartbeat and Status repeat every heartbeat interval. TDIGI never acts on
//! inbound datagrams such as Reply, Halt Tx or Free Text.

use crate::{
    Decode,
    decoder::Mode,
    settings::Settings,
    wsjt_udp::{
        encode::{self, Heartbeat, Message, Status},
        logged::LoggedQso,
    },
};
use serde::Serialize;
use std::{
    collections::{HashMap, VecDeque},
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, UdpSocket},
    sync::{
        Arc, Mutex,
        mpsc::{self, Receiver, RecvTimeoutError, SyncSender, TrySendError},
    },
    thread,
    time::{Duration, Instant},
};
use time::OffsetDateTime;

pub const HEARTBEAT_INTERVAL: Duration = Duration::from_secs(15);
const QUEUE: usize = 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Config {
    pub target: SocketAddr,
    pub client_id: String,
    pub multicast_ttl: u8,
    pub de_call: String,
    pub de_grid: String,
    pub tx_df: u32,
}

impl Config {
    fn same_listener(old: &Option<Self>, new: &Option<Self>) -> bool {
        matches!((old, new), (Some(a), Some(b))
            if a.target == b.target && a.client_id == b.client_id)
    }

    /// The enabled output described by saved settings, if any.
    pub fn from_settings(settings: &Settings) -> Option<Self> {
        let udp = &settings.reporting.wsjtx_udp;
        if !udp.enabled {
            return None;
        }
        Some(Self {
            target: udp.target().ok()?,
            client_id: udp.client_id.clone(),
            multicast_ttl: udp.multicast_ttl,
            de_call: settings.station.call.clone(),
            de_grid: settings.station.grid.clone(),
            tx_df: u32::from(settings.transmit.offset_hz),
        })
    }

    fn outgoing(&self, id: String, message: Message) -> Outgoing {
        Outgoing {
            target: self.target,
            multicast_ttl: self.multicast_ttl,
            id,
            message,
        }
    }
}

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WsjtxStatus {
    pub enabled: bool,
    pub target: Option<String>,
    pub clients: Vec<String>,
    pub sent: u64,
    pub dropped: u64,
    pub errors: u64,
    pub last_send_utc: Option<i64>,
    pub last_error: Option<String>,
}

/// One batch can close old IDs and announce new ones at the same target with different TTLs.
#[derive(Clone, Debug, PartialEq)]
pub struct Outgoing {
    pub target: SocketAddr,
    multicast_ttl: u8,
    pub id: String,
    pub message: Message,
}

#[derive(Debug)]
struct Identity {
    slice: String,
    id: String,
    dial_hz: u64,
    mode: Mode,
    announced: Option<(u64, Mode)>,
}

#[derive(Debug, PartialEq, Eq)]
enum FirstHeartbeat {
    Planned,
    Sent,
}

/// The worker sends each batch before planning the next one.
#[derive(Debug, Default)]
pub struct Planner {
    config: Option<Config>,
    live: bool,
    identities: Vec<Identity>,
    heartbeats: HashMap<String, FirstHeartbeat>,
}

impl Planner {
    pub fn config(&self) -> Option<&Config> {
        self.config.as_ref()
    }

    pub fn clients(&self) -> Vec<String> {
        let mut ids: Vec<_> = self.identities.iter().map(|i| i.id.clone()).collect();
        if let Some(config) = &self.config
            && !ids.contains(&config.client_id)
        {
            ids.insert(0, config.client_id.clone());
        }
        ids
    }

    fn close_all(&mut self, out: &mut Vec<Outgoing>) {
        if let Some(config) = &self.config {
            for id in self.clients() {
                if !self.heartbeats.contains_key(&id) {
                    continue;
                }
                out.push(config.outgoing(id, Message::Close));
            }
        }
        self.identities.clear();
        self.heartbeats.clear();
    }

    pub fn configure(&mut self, config: Option<Config>) -> Vec<Outgoing> {
        if config == self.config {
            return Vec::new();
        }
        self.refresh(config, Vec::new())
    }

    fn refresh(&mut self, config: Option<Config>, pending: Vec<PendingSlice>) -> Vec<Outgoing> {
        let mut out = Vec::new();
        if Config::same_listener(&self.config, &config) {
            self.config = config;
        } else {
            let slices: Vec<_> = self
                .identities
                .iter()
                .map(|i| (i.slice.clone(), i.dial_hz, i.mode))
                .collect();
            self.close_all(&mut out);
            self.config = config;
            if self.config.is_none() {
                return out;
            }
            for (slice, dial_hz, mode) in slices {
                self.identity(&slice, dial_hz, mode);
            }
        }
        for slice in pending {
            if slice.from_decode && self.identities.iter().any(|i| i.slice == slice.name) {
                continue;
            }
            if let Ok(dial) = u64::try_from(slice.dial_hz) {
                self.identity(&slice.name, dial, slice.mode);
            }
        }
        out.extend(self.heartbeat());
        out
    }

    pub fn begin_session(&mut self, live: bool) -> Vec<Outgoing> {
        let out = self.end_session();
        self.live = live;
        out
    }

    pub fn end_session(&mut self) -> Vec<Outgoing> {
        let mut out = Vec::new();
        if !self.identities.is_empty() {
            self.close_all(&mut out);
            // The base id stays announced while output is enabled.
            out.extend(self.heartbeat());
        }
        out
    }

    fn end_receiver(&mut self, id: usize, keep_base: bool) -> Vec<Outgoing> {
        let mut out = Vec::new();
        let Some(config) = &self.config else {
            return out;
        };
        let prefix = format!("kiwi{}-", id + 1);
        let mut closed_base = false;
        self.identities.retain(|identity| {
            if !identity.slice.starts_with(&prefix) {
                return true;
            }
            if self.heartbeats.remove(&identity.id).is_some() {
                out.push(config.outgoing(identity.id.clone(), Message::Close));
            }
            closed_base |= identity.id == config.client_id;
            false
        });
        // The configured ID remains available for logging while no slice owns it.
        if closed_base && keep_base {
            self.queue_heartbeat(&config.client_id.clone(), false, &mut out);
        }
        out
    }

    fn identity(&mut self, slice: &str, dial_hz: u64, mode: Mode) -> Option<usize> {
        let config = self.config.as_ref()?;
        encode::status_mode(mode)?;
        if let Some(index) = self.identities.iter().position(|i| i.slice == slice) {
            let identity = &mut self.identities[index];
            identity.dial_hz = dial_hz;
            identity.mode = mode;
            return Some(index);
        }
        // A disconnected receiver can leave holes. Keep the other IDs stable.
        let mut id = config.client_id.clone();
        let mut suffix = 2;
        while self.identities.iter().any(|identity| identity.id == id) {
            id = format!("{}-{suffix}", config.client_id);
            suffix += 1;
        }
        self.identities.push(Identity {
            slice: slice.to_owned(),
            id,
            dial_hz,
            mode,
            announced: None,
        });
        Some(self.identities.len() - 1)
    }

    fn status_message(&self, identity: &Identity) -> Message {
        let config = self.config.as_ref().expect("configured");
        let mode = encode::status_mode(identity.mode).unwrap_or_default();
        Message::Status(Status {
            dial_hz: identity.dial_hz,
            mode: mode.into(),
            dx_call: String::new(),
            report: String::new(),
            tx_mode: mode.into(),
            tx_enabled: false,
            transmitting: false,
            decoding: false,
            rx_df: 0,
            tx_df: config.tx_df,
            de_call: config.de_call.clone(),
            de_grid: config.de_grid.clone(),
            dx_grid: String::new(),
            tx_watchdog: false,
            sub_mode: String::new(),
            fast_mode: false,
            special_op_mode: 0,
            frequency_tolerance: None,
            tr_period: None,
            config_name: identity.slice.clone(),
            tx_message: String::new(),
        })
    }

    fn announce(&mut self, index: usize, after_heartbeat: bool, out: &mut Vec<Outgoing>) {
        let identity = &self.identities[index];
        let current = (identity.dial_hz, identity.mode);
        if !after_heartbeat && identity.announced == Some(current) {
            return;
        }
        let id = identity.id.clone();
        let message = self.status_message(identity);
        self.queue_heartbeat(&id, false, out);
        let config = self.config.as_ref().expect("configured");
        out.push(config.outgoing(id, message));
        // A failed Status invalidates this provisional announcement before the next Decode.
        self.identities[index].announced = Some(current);
    }

    pub fn slice(&mut self, slice: &str, dial_hz: i64, mode: Mode) -> Vec<Outgoing> {
        let mut out = Vec::new();
        let Ok(dial) = u64::try_from(dial_hz) else {
            return out;
        };
        if let Some(index) = self.identity(slice, dial, mode) {
            self.announce(index, false, &mut out);
        }
        out
    }

    pub fn decode(&mut self, decode: &Decode) -> Vec<Outgoing> {
        // WSJT-X Decode carries an unsigned offset above the dial.
        if decode.lower_sideband {
            return Vec::new();
        }
        let mut out = Vec::new();
        let (Ok(dial), Some(symbol)) = (
            u64::try_from(decode.dial_hz),
            encode::decode_symbol(decode.mode),
        ) else {
            return out;
        };
        let Some(index) = self.identity(&decode.slice, dial, decode.mode) else {
            return out;
        };
        self.announce(index, false, &mut out);
        let config = self.config.as_ref().expect("configured");
        out.push(config.outgoing(
            self.identities[index].id.clone(),
            Message::Decode(encode::Decode {
                new: true,
                time_ms: encode::ms_since_midnight(decode.slot_utc),
                snr_db: decode.snr_db,
                dt_s: decode.dt_s,
                df_hz: decode.df_hz,
                mode: symbol.into(),
                message: decode.message.clone(),
                low_confidence: decode.low_confidence,
                off_air: !self.live
                    || decode.provenance == crate::decoder::Provenance::Replay
                    || decode.off_air == Some(true),
            }),
        ));
        out
    }

    fn queue_heartbeat(&mut self, id: &str, refresh: bool, out: &mut Vec<Outgoing>) {
        if !refresh && self.heartbeats.contains_key(id) {
            return;
        }
        self.heartbeats
            .entry(id.to_owned())
            .or_insert(FirstHeartbeat::Planned);
        let config = self.config.as_ref().expect("configured");
        out.push(config.outgoing(
            id.to_owned(),
            Message::Heartbeat(Heartbeat {
                max_schema: encode::MAX_SCHEMA,
                version: env!("CARGO_PKG_VERSION").into(),
                revision: option_env!("TDIGI_REVISION").unwrap_or("").into(),
            }),
        ));
    }

    fn heartbeat_result(&mut self, id: &str, sent: bool) {
        let Some(first) = self.heartbeats.get_mut(id) else {
            return;
        };
        if sent {
            *first = FirstHeartbeat::Sent;
        } else if *first == FirstHeartbeat::Planned {
            self.heartbeats.remove(id);
            self.clear_status(id);
        }
    }

    fn clear_status(&mut self, id: &str) {
        if let Some(identity) = self.identities.iter_mut().find(|i| i.id == id) {
            identity.announced = None;
        }
    }

    pub fn heartbeat(&mut self) -> Vec<Outgoing> {
        let mut out = Vec::new();
        for id in self.clients() {
            self.queue_heartbeat(&id, true, &mut out);
        }
        for index in 0..self.identities.len() {
            self.announce(index, true, &mut out);
        }
        out
    }

    pub fn logged(&mut self, qso: &LoggedQso) -> Vec<Outgoing> {
        use crate::adif::band_from_hz;

        let Some(config) = &self.config else {
            return Vec::new();
        };
        let mut same_mode = self.identities.iter().filter(|i| i.mode == qso.mode);
        let unique_on_band = band_from_hz(qso.tx_frequency_hz).and_then(|band| {
            let mut matches = same_mode
                .clone()
                .filter(|i| band_from_hz(i.dial_hz) == Some(band));
            let candidate = matches.next()?;
            matches.next().is_none().then_some(candidate)
        });
        let id = unique_on_band
            .or_else(|| same_mode.next())
            .map_or_else(|| config.client_id.clone(), |i| i.id.clone());
        let mut out = Vec::new();
        self.queue_heartbeat(&id, false, &mut out);
        let config = self.config.as_ref().expect("configured");
        out.push(config.outgoing(id.clone(), qso.message()));
        out.push(config.outgoing(id, Message::LoggedAdif(qso.adif(env!("CARGO_PKG_VERSION")))));
        out
    }
}

/// Open the sending socket for a target, applying the multicast TTL.
pub fn open_socket(target: SocketAddr, multicast_ttl: u8) -> std::io::Result<UdpSocket> {
    let bind = match target.ip() {
        IpAddr::V4(_) => SocketAddr::new(Ipv4Addr::UNSPECIFIED.into(), 0),
        IpAddr::V6(_) => SocketAddr::new(Ipv6Addr::UNSPECIFIED.into(), 0),
    };
    let socket = UdpSocket::bind(bind)?;
    if let IpAddr::V4(ip) = target.ip() {
        if ip.is_multicast() {
            socket.set_multicast_ttl_v4(u32::from(multicast_ttl))?;
            socket.set_multicast_loop_v4(true)?;
        } else if ip.is_broadcast() {
            socket.set_broadcast(true)?;
        }
    }
    Ok(socket)
}

struct PendingSlice {
    name: String,
    dial_hz: i64,
    mode: Mode,
    from_decode: bool,
}

enum Command {
    Configure(Option<Config>),
    Begin(bool),
    End,
    EndReceiver(usize),
    Slice(PendingSlice),
    Decode(Box<Decode>),
    Logged(Box<LoggedQso>),
}

impl Command {
    fn slice(name: String, dial_hz: i64, mode: Mode) -> Self {
        Self::Slice(PendingSlice {
            name,
            dial_hz,
            mode,
            from_decode: false,
        })
    }
}

const OUTPUT_OFF: &str = "WSJT-X UDP output is off";
const QUEUE_FULL: &str = "WSJT-X UDP queue is full. Try logging the contact again.";
const START_FAILED: &str = "WSJT-X UDP output could not start";

#[derive(Default)]
struct Outbox {
    config: Option<Config>,
    listener_generation: u64,
    close_first: bool,
    commands: VecDeque<Command>,
    status: WsjtxStatus,
}

impl Outbox {
    // Keep the last edit on each side of a session boundary so closing
    // receivers use their own settings. With no intervening data, only
    // the latest boundary matters, even behind a full queue.
    fn queue_control(&mut self, command: Command) {
        if let Command::Configure(next) = &command {
            if matches!(self.commands.back(), Some(Command::Configure(_))) {
                self.commands.pop_back();
            }
            // Reverting a draft need not consume a second slot after the boundary.
            let mut tail = self.commands.iter().rev();
            if matches!(tail.next(), Some(Command::Begin(_) | Command::End))
                && matches!(tail.next(), Some(Command::Configure(previous)) if previous == next)
            {
                return;
            }
        } else if let Some(boundary @ (Command::Begin(_) | Command::End)) = self
            .commands
            .iter_mut()
            .rev()
            .find(|item| !matches!(item, Command::Configure(_)))
        {
            // A retune closes the old IDs but keeps the source's live/replay flag,
            // even if the worker has not processed Begin yet.
            if !matches!(command, Command::End) {
                *boundary = command;
            }
            return;
        }
        self.commands.push_back(command);
    }

    // The planner carries active receivers across a listener change. Include
    // slices it hasn't processed yet, preserving their first-seen order.
    fn change_listener(&mut self, enabled: bool) -> (Option<Command>, Vec<PendingSlice>) {
        self.listener_generation = self.listener_generation.wrapping_add(1);
        self.status.clients.clear();
        let mut boundary = None;
        let mut ended = Vec::new();
        let mut slices: Vec<PendingSlice> = Vec::new();
        for queued in self.commands.drain(..) {
            let update = match queued {
                Command::Configure(_) => continue,
                Command::Begin(_) | Command::End => {
                    self.status.dropped += slices.iter().filter(|s| !s.from_decode).count() as u64;
                    slices.clear();
                    ended.clear();
                    boundary = Some(queued);
                    continue;
                }
                Command::EndReceiver(id) => {
                    let prefix = format!("kiwi{}-", id + 1);
                    slices.retain(|s| {
                        let retired = s.name.starts_with(&prefix);
                        if retired && !s.from_decode {
                            self.status.dropped += 1;
                        }
                        !retired
                    });
                    if enabled && boundary.is_none() && !ended.contains(&id) {
                        ended.push(id);
                    }
                    continue;
                }
                Command::Slice(slice) if enabled => slice,
                Command::Slice(slice) if slice.from_decode => continue, // Already counted the decode.
                Command::Decode(row) if enabled && row.dial_hz >= 0 => {
                    self.status.dropped += 1;
                    // A dropped decode can establish an ID before the first
                    // SliceState. A late decode must never undo a newer dial.
                    PendingSlice {
                        name: row.slice,
                        dial_hz: row.dial_hz,
                        mode: row.mode,
                        from_decode: true,
                    }
                }
                _ => {
                    self.status.dropped += 1;
                    continue;
                }
            };
            if let Some(known) = slices.iter_mut().find(|s| s.name == update.name) {
                if !update.from_decode {
                    *known = update;
                }
            } else {
                slices.push(update);
            }
        }
        // Retire the old planner's identities before carrying its active slices to the new listener.
        self.commands
            .extend(ended.into_iter().map(Command::EndReceiver));
        self.close_first |= !enabled || boundary.is_some();
        (boundary, slices)
    }

    fn push(&mut self, command: Command) -> Result<(), &'static str> {
        match command {
            Command::Configure(config) => {
                if self.config == config {
                    return Ok(());
                }
                let (mut boundary, slices) = if Config::same_listener(&self.config, &config) {
                    (None, Vec::new())
                } else {
                    self.change_listener(config.is_some())
                };
                self.status.enabled = config.is_some();
                self.status.target = config.as_ref().map(|c| c.target.to_string());
                self.config = config.clone();
                if !slices.is_empty() {
                    // Keep the saved receivers adjacent to Configure so its first
                    // announcement can include their current dials.
                    self.commands.extend(boundary.take());
                }
                self.queue_control(Command::Configure(config));
                self.commands.extend(boundary);
                self.commands.extend(slices.into_iter().map(Command::Slice));
            }
            Command::Begin(_) | Command::End => self.queue_control(command),
            _ if self.config.is_none() => return Err(OUTPUT_OFF),
            Command::EndReceiver(id) => {
                // A disconnect follows accepted decodes even when the data queue is full.
                // Coalesce repeats until the receiver contributes another slice or decode.
                let prefix = format!("kiwi{}-", id + 1);
                for item in self.commands.iter().rev() {
                    match item {
                        Command::EndReceiver(old) if *old == id => return Ok(()),
                        Command::Begin(_) | Command::End => return Ok(()),
                        Command::Slice(s) if s.name.starts_with(&prefix) => break,
                        Command::Decode(d) if d.slice.starts_with(&prefix) => break,
                        _ => {}
                    }
                }
                self.commands.push_back(command);
            }
            _ if self.commands.len() >= QUEUE => {
                self.status.dropped += 1;
                return Err(QUEUE_FULL);
            }
            _ => self.commands.push_back(command),
        }
        Ok(())
    }

    fn pop(&mut self) -> Option<Command> {
        if std::mem::take(&mut self.close_first) && self.config.is_some() {
            return Some(Command::Configure(None));
        }
        self.commands.pop_front()
    }

    // Use the latest queued dials and station on the very first Status. Never
    // move changes across a decode, a logged contact or a session boundary.
    fn take_update(&mut self) -> (Option<Command>, Vec<PendingSlice>) {
        let mut next = self.pop();
        let mut slices = Vec::new();
        if matches!(next, Some(Command::Configure(Some(_)))) {
            while matches!(
                self.commands.front(),
                Some(Command::Slice(..) | Command::Configure(Some(_)))
            ) {
                match self.commands.pop_front() {
                    Some(Command::Slice(slice)) => slices.push(slice),
                    config => next = config,
                }
            }
        }
        (next, slices)
    }
}

struct Worker {
    sender: SyncSender<()>,
    finished: Receiver<()>,
}

#[derive(Clone)]
pub struct Broadcaster {
    worker: Arc<Mutex<Option<Worker>>>,
    outbox: Arc<Mutex<Outbox>>,
    interval: Duration,
}

impl Default for Broadcaster {
    fn default() -> Self {
        Self::with_interval(HEARTBEAT_INTERVAL)
    }
}

impl Broadcaster {
    pub fn with_interval(interval: Duration) -> Self {
        Self {
            worker: Arc::default(),
            outbox: Arc::default(),
            interval,
        }
    }

    pub fn status(&self) -> WsjtxStatus {
        self.outbox.lock().unwrap().status.clone()
    }

    /// After the last producer stops, drain queued events and send Close for
    /// every client. Disconnecting works even when the command queue is full.
    pub fn finish(self, timeout: Duration) -> Result<WsjtxStatus, RecvTimeoutError> {
        let worker = self.worker.lock().unwrap().take();
        if let Some(Worker { sender, finished }) = worker {
            drop(sender);
            finished.recv_timeout(timeout)?;
        }
        let mut outbox = self.outbox.lock().unwrap();
        outbox.config = None;
        outbox.status.enabled = false;
        outbox.status.target = None;
        outbox.status.clients.clear();
        Ok(outbox.status.clone())
    }

    fn submit(&self, command: Command) -> Result<(), &'static str> {
        let mut worker = self.worker.lock().unwrap();
        if worker.is_none() && matches!(command, Command::Configure(Some(_))) {
            let (tx, rx) = mpsc::sync_channel(1);
            let (done, finished) = mpsc::channel();
            let outbox = self.outbox.clone();
            let interval = self.interval;
            if thread::Builder::new()
                .name("wsjtx-udp".into())
                .spawn(move || {
                    run(Planner::default(), rx, outbox, interval);
                    let _ = done.send(());
                })
                .is_err()
            {
                let status = &mut self.outbox.lock().unwrap().status;
                status.errors += 1;
                status.last_error = Some(START_FAILED.into());
                return Err(START_FAILED);
            }
            *worker = Some(Worker {
                sender: tx,
                finished,
            });
        }
        let mut outbox = self.outbox.lock().unwrap();
        outbox.push(command)?;
        // The channel only wakes the worker. Full means a wakeup is pending.
        if let Some(Worker { sender: tx, .. }) = worker.as_ref()
            && let Err(TrySendError::Disconnected(_)) = tx.try_send(())
        {
            *worker = None;
            outbox.push(Command::Configure(None))?;
            outbox.status.errors += 1;
            outbox.status.last_error = Some(START_FAILED.into());
            return Err(START_FAILED);
        }
        Ok(())
    }

    pub fn configure(&self, config: Option<Config>) {
        let _ = self.submit(Command::Configure(config));
    }

    pub fn begin_session(&self, live: bool) {
        let _ = self.submit(Command::Begin(live));
    }

    pub fn end_session(&self) {
        let _ = self.submit(Command::End);
    }

    pub fn end_receiver(&self, id: usize) {
        let _ = self.submit(Command::EndReceiver(id));
    }

    /// Feed one session event to the output worker.
    pub fn on_event(&self, event: &crate::session::SessionEvent) {
        use crate::session::{ReceiveRecord, SessionEvent};
        if !self.outbox.lock().unwrap().status.enabled {
            return;
        }
        match event {
            // Live decoders can still emit after CaptureEnded. Only a
            // successful retune starts a new plan after the old one drains.
            SessionEvent::BandRetuned(_) => self.end_session(),
            SessionEvent::SliceState(slice) if encode::status_mode(slice.mode).is_some() => {
                let _ = self.submit(Command::slice(
                    slice.slice.clone(),
                    slice.dial_hz,
                    slice.mode,
                ));
            }
            SessionEvent::Decode(ReceiveRecord::Digital(decode))
            | SessionEvent::DecodeInEpoch {
                record: ReceiveRecord::Digital(decode),
                ..
            } if !decode.lower_sideband && encode::decode_symbol(decode.mode).is_some() => {
                let _ = self.submit(Command::Decode(Box::new(decode.clone())));
            }
            _ => {}
        }
    }

    pub fn log_qso(&self, qso: LoggedQso) -> Result<(), &'static str> {
        self.submit(Command::Logged(Box::new(qso)))
    }
}

fn run(mut planner: Planner, wake: Receiver<()>, outbox: Arc<Mutex<Outbox>>, interval: Duration) {
    let mut socket = None;
    let mut next_beat = Instant::now() + interval;
    loop {
        let wait = next_beat.saturating_duration_since(Instant::now());
        let ((pending, slices), generation) = {
            let mut outbox = outbox.lock().unwrap();
            (outbox.take_update(), outbox.listener_generation)
        };
        let command = match pending {
            Some(command) => Ok(command),
            None => match wake.recv_timeout(wait) {
                Ok(()) => continue,
                Err(reason) => Err(reason),
            },
        };
        // A busy data queue can outlast the heartbeat interval. Refresh
        // quiet receivers and still process this command in the same turn.
        if Instant::now() >= next_beat
            && matches!(
                command,
                Ok(Command::Slice(..) | Command::Decode(_) | Command::Logged(_))
            )
        {
            let beat = planner.heartbeat();
            send_all(&mut socket, beat, &mut planner, generation, &outbox);
            next_beat = Instant::now() + interval;
        }
        let (outgoing, stop) = match command {
            Ok(Command::Configure(config)) => {
                next_beat = Instant::now() + interval;
                // The queue filters no-ops. A switch away and back can
                // suppress an in-flight Status even with identical settings.
                (planner.refresh(config, slices), false)
            }
            Ok(Command::Begin(live)) => (planner.begin_session(live), false),
            Ok(Command::End) => (planner.end_session(), false),
            Ok(Command::EndReceiver(id)) => {
                let keep_base =
                    Config::same_listener(&planner.config, &outbox.lock().unwrap().config);
                (planner.end_receiver(id, keep_base), false)
            }
            Ok(Command::Slice(slice)) => {
                (planner.slice(&slice.name, slice.dial_hz, slice.mode), false)
            }
            Ok(Command::Decode(decode)) => (planner.decode(&decode), false),
            Ok(Command::Logged(qso)) => (planner.logged(&qso), false),
            Err(RecvTimeoutError::Timeout) => {
                next_beat = Instant::now() + interval;
                (planner.heartbeat(), false)
            }
            Err(RecvTimeoutError::Disconnected) => (planner.configure(None), true),
        };
        send_all(&mut socket, outgoing, &mut planner, generation, &outbox);
        {
            let mut pending = outbox.lock().unwrap();
            if pending.listener_generation == generation
                && pending.config.as_ref() == planner.config()
            {
                pending.status.clients = planner.clients();
            }
        }
        if planner.config().is_none() {
            socket = None;
        }
        if stop {
            return;
        }
    }
}

type OpenSocket = (SocketAddr, u8, UdpSocket);

fn send_all(
    socket: &mut Option<OpenSocket>,
    outgoing: Vec<Outgoing>,
    planner: &mut Planner,
    generation: u64,
    outbox: &Mutex<Outbox>,
) {
    send_datagrams(planner, outgoing, outbox, |bytes, datagram| {
        let target = datagram.target;
        let ttl = datagram.multicast_ttl;
        if socket.as_ref().is_none_or(|s| s.0 != target || s.1 != ttl) {
            *socket = None;
            let opened = open_socket(target, ttl)?;
            *socket = Some((target, ttl, opened));
        }
        let (_, _, udp) = socket.as_ref().expect("socket open");
        // A listener change can arrive between Status and Decode, or while opening the socket.
        if !matches!(datagram.message, Message::Close)
            && outbox.lock().unwrap().listener_generation != generation
        {
            return Ok(None);
        }
        udp.send_to(bytes, target).map(Some)
    });
}

fn send_datagrams(
    planner: &mut Planner,
    outgoing: Vec<Outgoing>,
    outbox: &Mutex<Outbox>,
    mut write: impl FnMut(&[u8], &Outgoing) -> std::io::Result<Option<usize>>,
) {
    for datagram in outgoing {
        // The reference listener reads the version only from the first packet.
        // Close belongs to the previous client even if its ID is reused.
        let ready = match datagram.message {
            Message::Heartbeat(_) | Message::Close => true,
            _ if planner.heartbeats.get(&datagram.id) != Some(&FirstHeartbeat::Sent) => false,
            Message::Decode(_) => planner
                .identities
                .iter()
                .any(|i| i.id == datagram.id && i.announced.is_some()),
            _ => true,
        };
        if !ready {
            outbox.lock().unwrap().status.dropped += 1;
            continue;
        }
        let result = encode::encode(&datagram.id, &datagram.message)
            .map_err(|e| e.to_string())
            .and_then(|bytes| {
                let Some(sent) = write(&bytes, &datagram).map_err(|e| e.to_string())? else {
                    return Ok(false);
                };
                if sent != bytes.len() {
                    return Err(format!("WSJT-X UDP sent {sent} of {} bytes", bytes.len()));
                }
                Ok(true)
            });
        if matches!(datagram.message, Message::Heartbeat(_)) {
            planner.heartbeat_result(&datagram.id, matches!(result, Ok(true)));
        } else if !matches!(result, Ok(true)) && matches!(datagram.message, Message::Status(_)) {
            planner.clear_status(&datagram.id);
        }
        let status = &mut outbox.lock().unwrap().status;
        match result {
            Ok(false) => status.dropped += 1,
            Ok(true) => {
                status.sent += 1;
                status.last_send_utc = Some(OffsetDateTime::now_utc().unix_timestamp());
            }
            Err(error) => {
                status.errors += 1;
                status.last_error = Some(error);
            }
        }
    }
}

#[cfg(test)]
mod tests;
