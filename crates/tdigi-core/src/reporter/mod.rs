//! Outbound PSK Reporter RX spots. Decoder/UI consumers feed this service the
//! typed receive event stream; only its worker touches DNS and UDP.
mod message;
mod wire;

use crate::{
    Decode, Result,
    decoder::{Mode, Provenance},
    session::{ReceiveRecord, SessionEvent, SlicePhase, SliceState},
};
pub(crate) use message::ft_call;
pub use message::{ParsedMessage, normalize_grid, parse_message, valid_call};
use serde::Serialize;
use std::{
    collections::{HashMap, HashSet},
    hash::{BuildHasher, RandomState},
    io,
    net::{SocketAddr, ToSocketAddrs, UdpSocket},
    sync::{Arc, Condvar, Mutex},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const COLLECTOR: (&str, u16) = ("report.pskreporter.info", 4739);
const QUEUE_LIMIT: usize = 2048;
const CACHE_LIMIT: usize = 8192;
const MIN_INTERVAL: Duration = Duration::from_secs(300);
const REPEAT_INTERVAL: Duration = Duration::from_secs(3600);
const EXPIRE: Duration = Duration::from_secs(900);
const CLOCK_RECHECK: Duration = Duration::from_secs(1);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Receiver {
    pub call: String,
    pub grid: String,
    pub antenna: String,
}

impl Receiver {
    fn normalized(mut self) -> Self {
        self.call = self.call.trim().to_ascii_uppercase();
        if let Some(grid) = normalize_grid(&self.grid) {
            self.grid = grid;
        }
        self
    }

    pub fn valid(&self) -> bool {
        valid_call(&self.call)
            && self.call == self.call.trim().to_ascii_uppercase()
            && normalize_grid(&self.grid).as_deref() == Some(self.grid.as_str())
            && self.antenna.len() <= 128
            && !self.antenna.chars().any(char::is_control)
    }
}

#[derive(Clone, Debug, Default, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ReporterStatus {
    pub enabled: bool,
    pub eligible: bool,
    pub queued: usize,
    pub sent: u64,
    pub datagrams: u64,
    pub dropped: u64,
    pub deduplicated: u64,
    pub expired: u64,
    pub last_send_utc: Option<u32>,
    pub last_error: Option<String>,
    pub last_error_utc: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Spot {
    call: String,
    grid: String,
    frequency_hz: u64,
    snr_db: i8,
    mode: Mode,
    utc: u32,
}

impl Spot {
    fn from_decode(decode: &Decode, receiver: &Receiver, parsed: &ParsedMessage) -> Option<Self> {
        if decode.provenance != Provenance::Live
            || decode.message.contains("<...>")
            || decode.low_confidence
            || decode.off_air == Some(true)
            || !matches!(decode.mode, Mode::Ft8 | Mode::Ft4)
        {
            return None;
        }
        if parsed.sender == receiver.call
            || parsed
                .sender
                .split('/')
                .any(|part| valid_call(part) && receiver.call.split('/').any(|own| own == part))
        {
            return None;
        }
        let spot = Spot {
            call: parsed.sender.clone(),
            grid: parsed.grid.clone().unwrap_or_default(),
            frequency_hz: decode
                .dial_hz
                .checked_add(decode.rf_offset_hz())?
                .try_into()
                .ok()?,
            snr_db: decode.snr_db.try_into().ok()?,
            mode: decode.mode,
            utc: decode.slot_utc.unix_timestamp().try_into().ok()?,
        };
        wire::valid_spot(&spot).then_some(spot)
    }

    fn too_old(&self, utc: u32) -> bool {
        u64::from(utc.saturating_sub(self.utc)) > EXPIRE.as_secs()
    }

    fn band(&self) -> u16 {
        // ADIF 3.0.6 nominal bands as listed in WS 3.2.0
        // models/Bands.cpp:13-48. This is a deduplication category, not
        // an IARU regional band plan or an authorization to transmit.
        const BANDS: &[(u64, u64)] = &[
            (135_700, 137_800),
            (472_000, 479_000),
            (501_000, 504_000),
            (1_800_000, 2_000_000),
            (3_500_000, 4_000_000),
            (5_060_000, 5_450_000),
            (7_000_000, 7_300_000),
            (10_100_000, 10_150_000),
            (14_000_000, 14_350_000),
            (18_068_000, 18_168_000),
            (21_000_000, 21_450_000),
            (24_890_000, 24_990_000),
            (28_000_000, 29_700_000),
            (40_000_000, 45_000_000),
            (50_000_000, 54_000_000),
            (54_000_001, 69_900_000),
            (70_000_000, 71_000_000),
            (144_000_000, 148_000_000),
            (222_000_000, 225_000_000),
            (420_000_000, 450_000_000),
            (902_000_000, 928_000_000),
            (1_240_000_000, 1_300_000_000),
            (2_300_000_000, 2_450_000_000),
            (3_300_000_000, 3_500_000_000),
            (5_650_000_000, 5_925_000_000),
            (10_000_000_000, 10_500_000_000),
            (24_000_000_000, 24_250_000_000),
            (47_000_000_000, 47_200_000_000),
            (75_500_000_000, 81_000_000_000),
            (119_980_000_000, 125_020_000_000),
            (133_000_000_000, 149_000_000_000),
            (241_000_000_000, 250_000_000_000),
        ];
        BANDS
            .iter()
            .position(|&(low, high)| (low..=high).contains(&self.frequency_hz))
            .map_or(0, |i| i as u16 + 1)
    }
}

struct Pending {
    spot: Spot,
    admitted: Duration,
    newer: Option<Spot>,
}

impl Pending {
    // DNS, jitter and retries can all move the actual export past the deadline.
    // Keep the first observation and at most one alternative in its queue slot.
    fn remember(&mut self, spot: Spot, utc: u32) {
        // Prefer a ready observation. If both are ahead, keep the one due first.
        if spot.utc > self.spot.utc
            && self.newer.as_ref().is_none_or(|old| {
                if old.utc > utc {
                    spot.utc < old.utc
                } else {
                    spot.utc <= utc && spot.utc > old.utc
                }
            })
        {
            self.newer = Some(spot);
        }
    }

    fn expired(&mut self, now: Duration, utc: Option<u32>) -> bool {
        if now.saturating_sub(self.admitted) >= EXPIRE {
            return true;
        }
        let Some(utc) = utc else {
            return false;
        };
        if !self.spot.too_old(utc) {
            return false;
        }
        let Some(newer) = self.newer.take() else {
            return true;
        };
        self.spot = newer;
        self.spot.too_old(utc)
    }
}

struct Sent {
    at: Duration,
    band: u16,
    mode: Mode,
}

#[derive(Default)]
struct State {
    generation: u64,
    live_session: bool,
    receiver: Option<Receiver>,
    status: ReporterStatus,
    slices: HashMap<(String, u64, String), SliceState>,
    epochs: HashMap<(String, u64), u64>,
    pending: Vec<Pending>,
    pending_calls: HashSet<String>,
    sent: HashMap<String, Sent>,
    deadline: Duration,
    retry_at: Duration,
    backoff: u32,
    started: bool,
    shutdown: bool,
}

impl State {
    fn update_eligibility(&mut self) {
        self.status.eligible = self.receiver.is_some()
            && self.live_session
            && self.slices.values().any(|s| {
                matches!(s.mode, Mode::Ft8 | Mode::Ft4)
                    && s.offset_hz.is_some()
                    && s.phase == SlicePhase::Capturing
                    && self.epochs.get(&(s.receiver_id.clone(), s.session_id)) == Some(&s.rf_epoch)
            });
    }

    fn expire(&mut self, now: Duration, utc: Option<u32>) {
        self.sent
            .retain(|_, s| now.saturating_sub(s.at) < REPEAT_INTERVAL);
        // Observation times need not follow admission order.
        for p in self.pending.extract_if(.., |p| p.expired(now, utc)) {
            self.pending_calls.remove(&p.spot.call);
            self.status.expired += 1;
        }
        self.status.queued = self.pending.len();
    }

    fn admit(&mut self, spot: Spot, now: Duration, utc: u32, limit: usize) {
        self.expire(now, Some(utc));
        if self.sent.get(&spot.call).is_some_and(|prev| {
            let age = now.saturating_sub(prev.at);
            age < MIN_INTERVAL || (prev.band == spot.band() && prev.mode == spot.mode)
        }) {
            self.status.deduplicated += 1;
        } else if self.pending_calls.contains(&spot.call) {
            if let Some(p) = self.pending.iter_mut().find(|p| p.spot.call == spot.call) {
                p.remember(spot, utc);
            }
            self.status.deduplicated += 1;
        } else if self.pending.len() >= limit
            || (!self.sent.contains_key(&spot.call)
                && self.sent.len() + self.pending.len() >= CACHE_LIMIT)
        {
            self.status.dropped += 1;
        } else {
            self.pending_calls.insert(spot.call.clone());
            self.pending.push(Pending {
                spot,
                admitted: now,
                newer: None,
            });
            self.status.queued = self.pending.len();
        }
    }

    // After expiry, wait only until the next spot becomes eligible or expires.
    fn batch_timing(&self, now: Duration, utc: u32) -> (usize, Duration) {
        let mut ready = 0;
        let mut wait = EXPIRE;
        for p in &self.pending {
            let seconds = if p.spot.utc > utc {
                u64::from(p.spot.utc - utc)
            } else {
                ready += 1;
                EXPIRE.as_secs() + 1 - u64::from(utc - p.spot.utc)
            };
            wait = wait
                .min(Duration::from_secs(seconds))
                .min(EXPIRE - now.saturating_sub(p.admitted));
        }
        (ready, wait)
    }

    fn accepted(&mut self, count: usize, now: Duration, utc: u32, interval: Duration) {
        for p in self
            .pending
            .extract_if(.., |p| p.spot.utc <= utc)
            .take(count)
        {
            let spot = p.spot;
            self.pending_calls.remove(&spot.call);
            let band = spot.band();
            self.sent.insert(
                spot.call,
                Sent {
                    at: now,
                    band,
                    mode: spot.mode,
                },
            );
        }
        self.status.queued = self.pending.len();
        self.status.sent += count as u64;
        self.status.datagrams += 1;
        self.status.last_send_utc = Some(utc);
        self.deadline = now + interval;
        self.retry_at = Duration::ZERO;
        self.backoff = 0;
    }

    fn failed(&mut self, error: &str, now: Duration, utc: Option<u32>) {
        self.status.last_error = Some(error.to_string());
        self.status.last_error_utc = utc;
        self.backoff = (self.backoff + 1).min(6);
        self.retry_at = now + Duration::from_secs(5 * (1 << self.backoff)) + jitter();
    }
}

type Clock = dyn Fn() -> (Duration, Option<u32>) + Send + Sync;
type OpenConnection = dyn Fn(Vec<SocketAddr>) -> io::Result<Connection> + Send + Sync;
type Resolve = dyn Fn() -> io::Result<Vec<SocketAddr>> + Send + Sync;
type SendDatagram = dyn Fn(&UdpSocket, &[u8]) -> io::Result<usize> + Send + Sync;

struct Shared {
    state: Mutex<State>,
    changed: Condvar,
    clock: Box<Clock>,
    resolve: Box<Resolve>,
    open_connection: Box<OpenConnection>,
    send_datagram: Box<SendDatagram>,
    interval: Duration,
    limit: usize,
    offline: bool,
}

struct Owner(Arc<Shared>);

impl Drop for Owner {
    fn drop(&mut self) {
        let mut state = self.0.state.lock().unwrap();
        state.shutdown = true;
        state.receiver = None;
        state.generation = state.generation.wrapping_add(1);
        self.0.changed.notify_one();
    }
}

#[derive(Clone)]
pub struct Reporter(Arc<Owner>);

fn wall_clock() -> Box<Clock> {
    let start = Instant::now();
    Box::new(move || {
        let utc = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .ok()
            .and_then(|d| d.as_secs().try_into().ok());
        (start.elapsed(), utc)
    })
}

fn random_u32() -> u32 {
    RandomState::new().hash_one(Instant::now()) as u32
}

fn jitter() -> Duration {
    Duration::from_millis(1 + u64::from(random_u32() % 15_000))
}

impl Default for Reporter {
    fn default() -> Self {
        Self::new(
            wall_clock(),
            Box::new(|| COLLECTOR.to_socket_addrs().map(Iterator::collect)),
            MIN_INTERVAL + jitter(),
            QUEUE_LIMIT,
            false,
        )
    }
}

impl Reporter {
    fn new(
        clock: Box<Clock>,
        resolve: Box<Resolve>,
        interval: Duration,
        limit: usize,
        offline: bool,
    ) -> Self {
        Self::with_sender(
            clock,
            resolve,
            Box::new(UdpSocket::send),
            interval,
            limit,
            offline,
        )
    }

    fn with_sender(
        clock: Box<Clock>,
        resolve: Box<Resolve>,
        send_datagram: Box<SendDatagram>,
        interval: Duration,
        limit: usize,
        offline: bool,
    ) -> Self {
        Self(Arc::new(Owner(Arc::new(Shared {
            state: Mutex::new(State::default()),
            changed: Condvar::new(),
            clock,
            resolve,
            open_connection: Box::new(Connection::open),
            send_datagram,
            interval,
            limit,
            offline,
        }))))
    }

    /// Smoke/test mode with a hard gate against DNS and network operations.
    pub fn offline() -> Self {
        Self::new(
            wall_clock(),
            Box::new(|| Err(io::Error::other("offline smoke transport"))),
            MIN_INTERVAL,
            QUEUE_LIMIT,
            true,
        )
    }

    /// Smoke adapter, deliberately restricted to local test collectors. The
    /// production endpoint and its schedule cannot be configured.
    pub fn loopback(endpoint: SocketAddr) -> Result<Self> {
        if !endpoint.ip().is_loopback() || endpoint.port() == 0 {
            return Err("reporter smoke endpoint must be loopback".into());
        }
        Ok(Self::new(
            wall_clock(),
            Box::new(move || Ok(vec![endpoint])),
            Duration::from_millis(250),
            QUEUE_LIMIT,
            false,
        ))
    }

    fn shared(&self) -> &Arc<Shared> {
        &self.0.0
    }

    /// The caller must verify explicit, identity-bound station consent before
    /// enabling. Repeated equivalent settings do not restart the worker.
    pub fn configure(&self, receiver: Option<Receiver>) -> Result<()> {
        if receiver.as_ref().is_some_and(|r| {
            r.call.chars().any(char::is_control) || r.grid.chars().any(char::is_control)
        }) {
            return Err("control character in receiver identity".into());
        }
        let receiver = receiver.map(Receiver::normalized);
        if receiver.as_ref().is_some_and(|r| !r.valid()) {
            return Err("valid My Call and My Grid are required for reporting".into());
        }
        let shared = self.shared();
        let (now, utc) = (shared.clock)();
        let mut state = shared.state.lock().unwrap();
        if state.receiver == receiver {
            return Ok(());
        }
        if let (Some(old), Some(new)) = (&state.receiver, &receiver)
            && old.call == new.call
            && old.grid == new.grid
        {
            state.receiver = receiver;
            shared.changed.notify_one();
            return Ok(());
        }
        // Lock is also held during the final nonblocking send; when disable
        // returns, there can be no new send from the former consent.
        state.generation = state.generation.wrapping_add(1);
        state.status.dropped += state.pending.len() as u64;
        state.pending.clear();
        state.pending_calls.clear();
        state.sent.clear();
        state.deadline = now + shared.interval;
        state.retry_at = Duration::ZERO;
        state.backoff = 0;
        state.receiver = receiver;
        if state.receiver.is_some() {
            state.status = ReporterStatus {
                enabled: true,
                ..ReporterStatus::default()
            };
            if shared.offline {
                state.status.last_error = Some("offline smoke transport".into());
                state.status.last_error_utc = utc;
            } else if !state.started {
                let worker = Arc::clone(shared);
                if let Err(error) = thread::Builder::new()
                    .name("psk-reporter".into())
                    .spawn(move || run(worker))
                {
                    state.receiver = None;
                    state.status.enabled = false;
                    return Err(error.into());
                }
                state.started = true;
            }
        } else {
            state.status.enabled = false;
            state.status.eligible = false;
            state.status.queued = 0;
        }
        state.update_eligibility();
        shared.changed.notify_one();
        Ok(())
    }

    pub fn status(&self) -> ReporterStatus {
        self.shared().state.lock().unwrap().status.clone()
    }

    /// The reporter ignores events until the caller marks a session live.
    /// Ending the session clears its slices and RF epochs. Pending spots
    /// stay queued with their original RF and UTC.
    pub fn set_session_live(&self, live: bool) {
        let mut state = self.shared().state.lock().unwrap();
        state.live_session = live;
        if !live {
            state.slices.clear();
            state.epochs.clear();
        }
        state.update_eligibility();
    }

    pub fn clear_session(&self) {
        self.set_session_live(false);
    }

    /// Call from the current session's typed event consumer. No network I/O or
    /// queue-capacity waits; duplicate/full admissions are discarded locally.
    pub fn on_event(&self, event: &SessionEvent) {
        let parsed = match event {
            SessionEvent::Decode(ReceiveRecord::Digital(decode))
            | SessionEvent::DecodeInEpoch {
                record: ReceiveRecord::Digital(decode),
                ..
            } => ParsedMessage::from_decode(decode),
            _ => None,
        };
        self.on_event_parsed(event, parsed.as_ref());
    }

    /// Use a parsed message from the same event, shared with other consumers.
    pub fn on_event_parsed(&self, event: &SessionEvent, parsed: Option<&ParsedMessage>) {
        let shared = self.shared();
        let mut state = shared.state.lock().unwrap();
        if !state.live_session {
            return;
        }
        match event {
            SessionEvent::SliceState(slice) => {
                let epoch = state
                    .epochs
                    .entry((slice.receiver_id.clone(), slice.session_id))
                    .or_default();
                if slice.rf_epoch < *epoch {
                    return;
                }
                *epoch = slice.rf_epoch;
                let key = (
                    slice.receiver_id.clone(),
                    slice.session_id,
                    slice.slice.clone(),
                );
                state.slices.insert(key, slice.clone());
            }
            SessionEvent::BandRetuned(_) => {
                state.slices.clear();
                state.status.eligible = false;
            }
            SessionEvent::VfoState(vfo) => {
                let epoch = state
                    .epochs
                    .entry((vfo.receiver_id.clone(), vfo.session_id))
                    .or_default();
                *epoch = (*epoch).max(vfo.rf_epoch);
                let current_epoch = *epoch;
                state.slices.retain(|(receiver, session, _), slice| {
                    receiver != &vfo.receiver_id
                        || *session != vfo.session_id
                        || slice.rf_epoch >= current_epoch
                });
            }
            SessionEvent::DecodeInEpoch {
                context,
                record: ReceiveRecord::Digital(decode),
            } => {
                if state.receiver.is_none() || shared.offline {
                    return;
                }
                let key = (
                    context.receiver_id.clone(),
                    context.session_id,
                    context.slice_id.clone(),
                );
                if state
                    .epochs
                    .get(&(context.receiver_id.clone(), context.session_id))
                    != Some(&context.rf_epoch)
                    || !state.slices.get(&key).is_some_and(|s| {
                        s.rf_epoch == context.rf_epoch
                            && s.slice == decode.slice
                            && s.dial_hz == decode.dial_hz
                            && s.mode == decode.mode
                            && s.offset_hz.is_some()
                            && matches!(s.phase, SlicePhase::Capturing | SlicePhase::CaptureEnded)
                    })
                {
                    return;
                }
                let Some(spot) = parsed.and_then(|parsed| {
                    Spot::from_decode(decode, state.receiver.as_ref().unwrap(), parsed)
                }) else {
                    return;
                };
                let (now, Some(utc)) = (shared.clock)() else {
                    return;
                };
                // Reject stale or implausibly future reception times (no
                // decoder DD/DT heuristics and no local time invention).
                if spot.utc > utc.saturating_add(15) || spot.too_old(utc) {
                    return;
                }
                state.admit(spot, now, utc, shared.limit);
                shared.changed.notify_one();
            }
            _ => {}
        }
        state.update_eligibility();
    }
}

struct Connection {
    socket: UdpSocket,
    domain: u32,
    sequence: u32,
    templates_remaining: u8,
    last_templates: Option<Duration>,
}

impl Connection {
    fn open(addresses: Vec<SocketAddr>) -> io::Result<Self> {
        let mut last = None;
        for address in addresses {
            let attempt = (|| {
                let socket = UdpSocket::bind(if address.is_ipv4() {
                    "0.0.0.0:0"
                } else {
                    "[::]:0"
                })?;
                socket.connect(address)?;
                socket.set_nonblocking(true)?;
                Ok(Self {
                    socket,
                    domain: random_u32(),
                    sequence: 0,
                    templates_remaining: 3,
                    last_templates: None,
                })
            })();
            match attempt {
                Ok(connection) => return Ok(connection),
                Err(error) => last = Some(error),
            }
        }
        Err(last.unwrap_or_else(|| io::Error::other("no collector address")))
    }

    fn templates_due(&self, now: Duration) -> bool {
        self.templates_remaining > 0
            || self
                .last_templates
                .is_none_or(|last| now.saturating_sub(last) >= REPEAT_INTERVAL)
    }

    fn accepted(&mut self, count: usize, now: Duration, templates: bool) {
        self.sequence = self.sequence.wrapping_add(count as u32);
        if templates {
            self.templates_remaining = self.templates_remaining.saturating_sub(1);
            self.last_templates = Some(now);
        }
    }
}

fn run(shared: Arc<Shared>) {
    let mut generation = 0;
    let mut connection: Option<Connection> = None;
    let mut state = shared.state.lock().unwrap();
    loop {
        if state.shutdown {
            return;
        }
        if state.generation != generation {
            generation = state.generation;
            connection = None;
        }
        let (now, utc) = (shared.clock)();
        state.expire(now, utc);
        if state.receiver.is_none() || state.pending.is_empty() {
            state = shared.changed.wait(state).unwrap();
            continue;
        }
        let utc = match utc {
            Some(utc) => utc,
            None => {
                state.failed("invalid UTC clock for reporter", now, None);
                state = shared.changed.wait_timeout(state, CLOCK_RECHECK).unwrap().0;
                continue;
            }
        };
        let (ready, mut wait) = state.batch_timing(now, utc);
        if ready == 0 || now < state.retry_at {
            if now < state.retry_at {
                wait = wait.min(state.retry_at - now);
            } else {
                // A clock correction cannot wake the worker when every slot is in the future.
                wait = wait.min(CLOCK_RECHECK);
            }
            state = shared.changed.wait_timeout(state, wait).unwrap().0;
            continue;
        }
        let include_templates = connection.as_ref().is_none_or(|c| c.templates_due(now));
        let (domain, sequence) = connection
            .as_ref()
            .map_or((0, 0), |c| (c.domain, c.sequence));
        let encoded = wire::encode(
            state.receiver.as_ref().unwrap(),
            state
                .pending
                .iter()
                .map(|p| &p.spot)
                .filter(|s| s.utc <= utc),
            utc,
            sequence,
            domain,
            include_templates,
        );
        let (packet, count) = match encoded {
            Ok(packet) => packet,
            Err(error) => {
                state.failed(&error.to_string(), now, Some(utc));
                continue;
            }
        };
        if now < state.deadline && count == ready {
            let wait = (state.deadline - now).min(wait);
            state = shared.changed.wait_timeout(state, wait).unwrap().0;
            continue;
        }
        if connection.is_none() {
            // DNS and socket construction are off the ingestion/UI path. A
            // separate generation check after DNS closes the revocation race.
            drop(state);
            let opened =
                (shared.resolve)().and_then(|addresses| (shared.open_connection)(addresses));
            state = shared.state.lock().unwrap();
            if state.shutdown || state.generation != generation {
                continue;
            }
            match opened {
                Ok(socket) => connection = Some(socket),
                Err(error) => state.failed(&error.to_string(), (shared.clock)().0, Some(utc)),
            }
            continue;
        }
        let socket = connection.as_mut().unwrap();
        // UDP is nonblocking. Serialize the final attempt with consent changes.
        match (shared.send_datagram)(&socket.socket, &packet) {
            Ok(n) if n == packet.len() => {
                socket.accepted(count, now, include_templates);
                state.accepted(count, now, utc, shared.interval);
            }
            result => {
                let error = match result {
                    Err(error) => error.to_string(),
                    Ok(_) => "partial UDP datagram".into(),
                };
                connection = None;
                state.failed(&error, now, Some(utc));
            }
        }
    }
}

#[cfg(test)]
mod tests;
