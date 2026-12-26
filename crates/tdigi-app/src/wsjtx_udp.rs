//! Local WSJT-X UDP output (GridTracker, WRL Logger, JTAlert-style tools).
//!
//! The controller feeds receive events in under its lock; they are handed to
//! a worker thread over a bounded queue so socket I/O never blocks decoding.
//! Each FT8/FT4 slice gets its own WSJT-X client id so a listener can keep
//! per-band state: the first slice seen in a session uses the configured id,
//! later ones append "-2", "-3" and so on. Every id gets a Status before its
//! first Decode and whenever its dial or mode changes, and a Heartbeat plus
//! Status every heartbeat interval. Requests from listeners (Reply, Halt Tx,
//! Free Text...) are not accepted: TDIGI never acts on inbound datagrams.

use serde::Serialize;
use std::{
    collections::VecDeque,
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, UdpSocket},
    sync::{
        Arc, Mutex,
        mpsc::{self, Receiver, RecvTimeoutError, SyncSender, TrySendError},
    },
    thread,
    time::{Duration, Instant},
};
use tdigi_core::{
    Decode,
    decoder::Mode,
    settings::Settings,
    wsjt_udp::{
        encode::{self, Heartbeat, Message, Status},
        logged::LoggedQso,
    },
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

/// One datagram for a target.
#[derive(Clone, Debug, PartialEq)]
pub struct Outgoing {
    pub target: SocketAddr,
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

/// Pure ordering and identity logic; returns the datagrams to send.
#[derive(Debug, Default)]
pub struct Planner {
    config: Option<Config>,
    live: bool,
    identities: Vec<Identity>,
}

impl Planner {
    pub fn config(&self) -> Option<&Config> {
        self.config.as_ref()
    }

    pub fn clients(&self) -> Vec<String> {
        let mut ids: Vec<_> = self.identities.iter().map(|i| i.id.clone()).collect();
        if ids.is_empty()
            && let Some(config) = &self.config
        {
            ids.push(config.client_id.clone());
        }
        ids
    }

    fn close_all(&mut self, out: &mut Vec<Outgoing>) {
        if let Some(config) = &self.config {
            for id in self.clients() {
                out.push(Outgoing {
                    target: config.target,
                    id,
                    message: Message::Close,
                });
            }
        }
        self.identities.clear();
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
        let mut out = Vec::new();
        if !self.identities.is_empty() {
            self.close_all(&mut out);
        }
        self.live = live;
        out
    }

    pub fn end_session(&mut self) -> Vec<Outgoing> {
        let mut out = Vec::new();
        if !self.identities.is_empty() {
            self.close_all(&mut out);
            if let Some(config) = &self.config {
                // The base id stays announced while output is enabled.
                out.push(Outgoing {
                    target: config.target,
                    id: config.client_id.clone(),
                    message: self.heartbeat_message(),
                });
            }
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
        let id = match self.identities.len() {
            0 => config.client_id.clone(),
            n => format!("{}-{}", config.client_id, n + 1),
        };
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

    fn announce(&mut self, index: usize, force: bool, out: &mut Vec<Outgoing>) {
        let identity = &self.identities[index];
        let current = (identity.dial_hz, identity.mode);
        if !force && identity.announced == Some(current) {
            return;
        }
        let target = self.config.as_ref().expect("configured").target;
        out.push(Outgoing {
            target,
            id: identity.id.clone(),
            message: self.status_message(identity),
        });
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
        out.push(Outgoing {
            target: self.config.as_ref().expect("configured").target,
            id: self.identities[index].id.clone(),
            message: Message::Decode(encode::Decode {
                new: true,
                time_ms: encode::ms_since_midnight(decode.slot_utc),
                snr_db: decode.snr_db,
                dt_s: decode.dt_s,
                df_hz: decode.df_hz,
                mode: symbol.into(),
                message: decode.message.clone(),
                low_confidence: decode.low_confidence,
                off_air: !self.live
                    || decode.provenance == tdigi_core::decoder::Provenance::Replay
                    || decode.off_air == Some(true),
            }),
        });
        out
    }

    fn heartbeat_message(&self) -> Message {
        Message::Heartbeat(Heartbeat {
            max_schema: encode::MAX_SCHEMA,
            version: env!("CARGO_PKG_VERSION").into(),
            revision: option_env!("TDIGI_REVISION").unwrap_or("").into(),
        })
    }

    pub fn heartbeat(&mut self) -> Vec<Outgoing> {
        let mut out = Vec::new();
        let Some(config) = &self.config else {
            return out;
        };
        let target = config.target;
        for id in self.clients() {
            out.push(Outgoing {
                target,
                id,
                message: self.heartbeat_message(),
            });
        }
        for index in 0..self.identities.len() {
            self.announce(index, true, &mut out);
        }
        out
    }

    pub fn logged(&mut self, qso: &LoggedQso) -> Vec<Outgoing> {
        let Some(config) = &self.config else {
            return Vec::new();
        };
        let id = self
            .identities
            .iter()
            .find(|i| i.mode == qso.mode)
            .map_or_else(|| config.client_id.clone(), |i| i.id.clone());
        vec![
            Outgoing {
                target: config.target,
                id: id.clone(),
                message: qso.message(),
            },
            Outgoing {
                target: config.target,
                id,
                message: Message::LoggedAdif(qso.adif(env!("CARGO_PKG_VERSION"))),
            },
        ]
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
            *boundary = command;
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
        let mut slices: Vec<PendingSlice> = Vec::new();
        for queued in self.commands.drain(..) {
            let update = match queued {
                Command::Configure(_) => continue,
                Command::Begin(_) | Command::End => {
                    self.status.dropped += slices.iter().filter(|s| !s.from_decode).count() as u64;
                    slices.clear();
                    boundary = Some(queued);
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

#[derive(Clone)]
pub struct Broadcaster {
    sender: Arc<Mutex<Option<SyncSender<()>>>>,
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
            sender: Arc::default(),
            outbox: Arc::default(),
            interval,
        }
    }

    pub fn status(&self) -> WsjtxStatus {
        self.outbox.lock().unwrap().status.clone()
    }

    fn submit(&self, command: Command) -> Result<(), &'static str> {
        let mut sender = self.sender.lock().unwrap();
        if sender.is_none() && matches!(command, Command::Configure(Some(_))) {
            let (tx, rx) = mpsc::sync_channel(1);
            let outbox = self.outbox.clone();
            let interval = self.interval;
            if thread::Builder::new()
                .name("wsjtx-udp".into())
                .spawn(move || run(Planner::default(), rx, outbox, interval))
                .is_err()
            {
                let status = &mut self.outbox.lock().unwrap().status;
                status.errors += 1;
                status.last_error = Some(START_FAILED.into());
                return Err(START_FAILED);
            }
            *sender = Some(tx);
        }
        let mut outbox = self.outbox.lock().unwrap();
        outbox.push(command)?;
        // The channel only wakes the worker. Full means a wakeup is pending.
        if let Some(tx) = sender.as_ref()
            && let Err(TrySendError::Disconnected(_)) = tx.try_send(())
        {
            *sender = None;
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

    /// Feed one session event; only slice state and digital decodes matter.
    pub fn on_event(&self, event: &tdigi_core::session::SessionEvent) {
        use tdigi_core::session::{ReceiveRecord, SessionEvent};
        if !self.outbox.lock().unwrap().status.enabled {
            return;
        }
        match event {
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
            } if encode::decode_symbol(decode.mode).is_some() => {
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
            send_all(&mut socket, beat, planner.config(), generation, &outbox);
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
        let desired = planner.config();
        send_all(&mut socket, outgoing, desired, generation, &outbox);
        {
            let mut pending = outbox.lock().unwrap();
            if pending.listener_generation == generation && pending.config.as_ref() == desired {
                pending.status.clients = planner.clients();
            }
        }
        if desired.is_none() {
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
    desired: Option<&Config>,
    generation: u64,
    outbox: &Mutex<Outbox>,
) {
    for datagram in outgoing {
        // Close datagrams for a previous target keep that socket's TTL.
        let ttl = match desired {
            Some(config) if config.target == datagram.target => config.multicast_ttl,
            _ => socket.as_ref().map_or(1, |s| s.1),
        };
        let result = encode::encode(&datagram.id, &datagram.message)
            .map_err(|e| e.to_string())
            .and_then(|bytes| {
                if socket
                    .as_ref()
                    .is_none_or(|s| s.0 != datagram.target || s.1 != ttl)
                {
                    *socket = None;
                    let opened = open_socket(datagram.target, ttl).map_err(|e| e.to_string())?;
                    *socket = Some((datagram.target, ttl, opened));
                }
                let (_, _, udp) = socket.as_ref().expect("socket open");
                // A listener change can arrive between Status and Decode,
                // or while opening the socket. Check just before sending.
                if !matches!(datagram.message, Message::Close)
                    && outbox.lock().unwrap().listener_generation != generation
                {
                    return Ok(None);
                }
                udp.send_to(&bytes, datagram.target)
                    .map(Some)
                    .map_err(|e| e.to_string())
            });
        let status = &mut outbox.lock().unwrap().status;
        match result {
            Ok(None) => status.dropped += 1,
            Ok(Some(_)) => {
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
