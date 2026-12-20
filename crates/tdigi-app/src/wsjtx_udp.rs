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
    retired: Vec<String>,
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
                out.push(Outgoing {
                    target: config.target,
                    id,
                    message: Message::Close,
                });
            }
        }
        self.identities.clear();
        self.retired.clear();
    }

    pub fn configure(&mut self, config: Option<Config>) -> Vec<Outgoing> {
        let mut out = Vec::new();
        if config == self.config {
            return out;
        }
        let same_endpoint = matches!((&self.config, &config), (Some(old), Some(new))
            if old.target == new.target && old.client_id == new.client_id);
        if same_endpoint {
            // Station or TX offset changed: keep identities, re-announce status.
            self.config = config;
            for identity in &mut self.identities {
                identity.announced = None;
            }
            return self.heartbeat();
        }
        let slices: Vec<_> = self
            .identities
            .iter()
            .map(|i| (i.slice.clone(), i.dial_hz, i.mode))
            .collect();
        self.close_all(&mut out);
        self.config = config;
        if self.config.is_some() {
            for (slice, dial_hz, mode) in slices {
                self.identity(&slice, dial_hz, mode);
            }
            out.extend(self.heartbeat());
        }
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

    fn end_receiver(&mut self, id: usize) -> Vec<Outgoing> {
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
            out.push(Outgoing {
                target: config.target,
                id: identity.id.clone(),
                message: Message::Close,
            });
            if identity.id == config.client_id {
                closed_base = true;
            } else {
                self.retired.push(identity.id.clone());
            }
            false
        });
        // The configured ID remains available for logging while no slice owns it.
        if closed_base {
            out.push(Outgoing {
                target: config.target,
                id: config.client_id.clone(),
                message: self.heartbeat_message(),
            });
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

    fn announce(&mut self, index: usize, force: bool, out: &mut Vec<Outgoing>) {
        let identity = &self.identities[index];
        let current = (identity.dial_hz, identity.mode);
        if !force && identity.announced == Some(current) {
            return;
        }
        let target = self.config.as_ref().expect("configured").target;
        if let Some(position) = self.retired.iter().position(|id| *id == identity.id) {
            self.retired.swap_remove(position);
            if !force {
                out.push(Outgoing {
                    target,
                    id: identity.id.clone(),
                    message: self.heartbeat_message(),
                });
            }
        }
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

enum Command {
    Configure(Option<Config>),
    Begin(bool),
    End,
    EndReceiver(usize),
    Slice(String, i64, Mode),
    Decode(Box<Decode>),
    Logged(Box<LoggedQso>),
}

#[derive(Default)]
struct ReceiverEnds {
    sent: u64,
    handled: u64,
    after: VecDeque<(u64, usize)>,
}

struct Sender {
    tx: SyncSender<Command>,
    ends: Arc<Mutex<ReceiverEnds>>,
}

impl Sender {
    fn submit(&mut self, command: Command) -> Result<(), TrySendError<Command>> {
        let mut ends = self.ends.lock().unwrap();
        // Attach a disconnect to the last queued command. It must follow all
        // accepted decodes without competing with Stop for a free queue slot.
        if let Command::EndReceiver(id) = command
            && ends.sent != ends.handled
        {
            let boundary = (ends.sent, id);
            if !ends.after.contains(&boundary) {
                ends.after.push_back(boundary);
            }
            return Ok(());
        }
        self.tx.try_send(command)?;
        ends.sent = ends.sent.wrapping_add(1);
        Ok(())
    }
}

#[derive(Clone)]
pub struct Broadcaster {
    sender: Arc<Mutex<Option<Sender>>>,
    status: Arc<Mutex<WsjtxStatus>>,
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
            status: Arc::default(),
            interval,
        }
    }

    pub fn status(&self) -> WsjtxStatus {
        self.status.lock().unwrap().clone()
    }

    fn submit(&self, command: Command) {
        let mut sender = self.sender.lock().unwrap();
        if sender.is_none() {
            if !matches!(command, Command::Configure(Some(_))) {
                return;
            }
            let (tx, rx) = mpsc::sync_channel(QUEUE);
            let status = self.status.clone();
            let interval = self.interval;
            let ends = Arc::new(Mutex::new(ReceiverEnds::default()));
            let pending = ends.clone();
            if thread::Builder::new()
                .name("wsjtx-udp".into())
                .spawn(move || run(rx, status, interval, pending))
                .is_err()
            {
                let mut status = self.status.lock().unwrap();
                status.errors += 1;
                status.last_error = Some("WSJT-X UDP output could not start".into());
                return;
            }
            *sender = Some(Sender { tx, ends });
        }
        match sender.as_mut().expect("worker started").submit(command) {
            Ok(()) => {}
            Err(TrySendError::Full(_)) => self.status.lock().unwrap().dropped += 1,
            Err(TrySendError::Disconnected(_)) => *sender = None,
        }
    }

    pub fn configure(&self, config: Option<Config>) {
        {
            let mut status = self.status.lock().unwrap();
            status.enabled = config.is_some();
            status.target = config.as_ref().map(|c| c.target.to_string());
            if config.is_none() {
                status.clients.clear();
            }
        }
        self.submit(Command::Configure(config));
    }

    pub fn begin_session(&self, live: bool) {
        self.submit(Command::Begin(live));
    }

    pub fn end_session(&self) {
        self.submit(Command::End);
    }

    pub fn end_receiver(&self, id: usize) {
        if self.status.lock().unwrap().enabled {
            self.submit(Command::EndReceiver(id));
        }
    }

    /// Feed one session event; only slice state and digital decodes matter.
    pub fn on_event(&self, event: &tdigi_core::session::SessionEvent) {
        use tdigi_core::session::{ReceiveRecord, SessionEvent};
        if !self.status.lock().unwrap().enabled {
            return;
        }
        match event {
            SessionEvent::SliceState(slice) if encode::status_mode(slice.mode).is_some() => {
                self.submit(Command::Slice(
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
                self.submit(Command::Decode(Box::new(decode.clone())));
            }
            _ => {}
        }
    }

    pub fn log_qso(&self, qso: LoggedQso) -> Result<(), &'static str> {
        if !self.status.lock().unwrap().enabled {
            return Err("WSJT-X UDP output is off");
        }
        self.submit(Command::Logged(Box::new(qso)));
        Ok(())
    }
}

fn run(
    commands: Receiver<Command>,
    status: Arc<Mutex<WsjtxStatus>>,
    interval: Duration,
    pending: Arc<Mutex<ReceiverEnds>>,
) {
    let mut planner = Planner::default();
    let mut socket = None;
    let mut next_beat = Instant::now() + interval;
    loop {
        let wait = next_beat.saturating_duration_since(Instant::now());
        let received = commands.recv_timeout(wait);
        let handled = received.is_ok();
        let (mut outgoing, stop) = match received {
            Ok(Command::Configure(config)) => {
                next_beat = Instant::now() + interval;
                (planner.configure(config), false)
            }
            Ok(Command::Begin(live)) => (planner.begin_session(live), false),
            Ok(Command::End) => (planner.end_session(), false),
            Ok(Command::EndReceiver(id)) => (planner.end_receiver(id), false),
            Ok(Command::Slice(slice, dial, mode)) => (planner.slice(&slice, dial, mode), false),
            Ok(Command::Decode(decode)) => (planner.decode(&decode), false),
            Ok(Command::Logged(qso)) => (planner.logged(&qso), false),
            Err(RecvTimeoutError::Timeout) => {
                next_beat = Instant::now() + interval;
                (planner.heartbeat(), false)
            }
            Err(RecvTimeoutError::Disconnected) => (planner.configure(None), true),
        };
        if handled {
            let mut ends = pending.lock().unwrap();
            ends.handled = ends.handled.wrapping_add(1);
            while let Some(&(position, id)) = ends.after.front()
                && position == ends.handled
            {
                ends.after.pop_front();
                outgoing.extend(planner.end_receiver(id));
            }
        }
        let desired = planner.config().map(|c| (c.target, c.multicast_ttl));
        send_all(&mut socket, outgoing, desired, &status);
        status.lock().unwrap().clients = planner.clients();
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
    desired: Option<(SocketAddr, u8)>,
    status: &Mutex<WsjtxStatus>,
) {
    for datagram in outgoing {
        // Close datagrams for a previous target keep that socket's TTL.
        let ttl = match desired {
            Some((target, ttl)) if target == datagram.target => ttl,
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
                udp.send_to(&bytes, datagram.target)
                    .map_err(|e| e.to_string())
            });
        let mut status = status.lock().unwrap();
        match result {
            Ok(_) => {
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
