//! One receive-only KiwiSDR / Web-888 `SND` IQ socket.
//!
//! The bytes are written from the public protocol notes in `docs/WEBSDR.md`.
//! No reference-tree source is copied.

use std::{
    collections::VecDeque,
    io::{self, ErrorKind},
    net::{Shutdown, TcpStream},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use num_complex::Complex32;
use time::OffsetDateTime;
use tungstenite::{Message, stream::MaybeTlsStream};

use crate::{
    Cancel, Cancelled, Result,
    radio::{CentreProvenance, RetuneOutcome, TuningCapability, TuningRange},
};

use super::{
    GapKind, IqBlock, IqSource, ReadOutcome, SourceInfo, block_samples, make_block, validate_rate,
};

const AGC: &str = "SET agc=1 hang=0 thresh=-100 slope=6 decay=1000 manGain=50";
const SQUELCH: &str = "SET squelch=0 param=0";
const COMPRESSION: &str = "SET compression=0";
const LITTLE_ENDIAN: &str = "SET little-endian";
const KEEPALIVE: &str = "SET keepalive";
const POLL_WAIT: Duration = Duration::from_millis(5);
const WRITE_BUDGET: Duration = Duration::from_secs(5);
const CLOSE_BUDGET: Duration = Duration::from_millis(200);
const HF_MAX_HZ: i64 = 2_000_000_000;

/// The peer reset or closed the TCP connection. Windows reports that as
/// `WSAECONNRESET` when the other side drops a socket that still has unread bytes.
#[derive(Debug)]
struct PeerDown;

impl std::fmt::Display for PeerDown {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("pending:websdr.closed")
    }
}

impl std::error::Error for PeerDown {}

type Socket = tungstenite::WebSocket<MaybeTlsStream<TcpStream>>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KiwiKick {
    TooBusy(String),
    Down(String),
    Redirect(String),
    Badp(String),
    Backoff(String),
    Inactivity(String),
}

impl std::fmt::Display for KiwiKick {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::TooBusy(value) => write!(f, "pending:websdr.too_busy {value}"),
            Self::Down(value) => write!(f, "pending:websdr.down {value}"),
            Self::Redirect(value) => write!(f, "pending:websdr.redirect {value}"),
            Self::Badp(value) => write!(f, "pending:websdr.badp {value}"),
            Self::Backoff(value) => write!(f, "pending:websdr.backoff {value}"),
            Self::Inactivity(value) => write!(f, "pending:websdr.inactivity {value}"),
        }
    }
}

impl std::error::Error for KiwiKick {}

#[derive(Clone, Debug)]
pub struct KiwiIqConfig {
    pub url: String,
    pub password: Option<String>,
    pub callsign: String,
    pub dial_hz: i64,
    pub low_cut_hz: i32,
    pub high_cut_hz: i32,
    pub opted_in: bool,
}

impl KiwiIqConfig {
    pub fn validate(&self) -> Result<()> {
        if !self.opted_in {
            return Err("pending:websdr.opt_in".into());
        }
        prepare_url(&self.url)?;
        auth_line(self.password.as_deref())?;
        ident_line(&self.callsign)?;
        tune_line(self.dial_hz, self.low_cut_hz, self.high_cut_hz)?;
        if self.low_cut_hz >= self.high_cut_hz {
            return Err("pending:websdr.dial".into());
        }
        Ok(())
    }
}

pub struct KiwiIqSource {
    socket: Socket,
    info: SourceInfo,
    provenance: CentreProvenance,
    next_index: u64,
    ready: Vec<Complex32>,
    after_gap: Vec<Complex32>,
    missing: Option<Option<u64>>,
    clock: Clock,
    last_seq: Option<u32>,
    kick: Option<KiwiKick>,
    last_keepalive: Instant,
    keepalive_every: Duration,
    tuned: bool,
    interactive: bool,
    config: KiwiIqConfig,
}

struct Clock {
    input_hz: f64,
    output_hz: f64,
    pos: f64,
    origin: f64,
    held: VecDeque<Complex32>,
}

impl Clock {
    fn new(input_hz: f64, output_hz: u32) -> Self {
        Self {
            input_hz,
            output_hz: f64::from(output_hz),
            pos: 0.0,
            origin: 0.0,
            held: VecDeque::new(),
        }
    }

    fn set_input(&mut self, hz: f64) {
        self.input_hz = hz;
    }

    fn reset(&mut self) {
        self.pos = 0.0;
        self.origin = 0.0;
        self.held.clear();
    }

    fn buffered(&self) -> usize {
        self.held.len()
    }

    fn push(&mut self, samples: &[Complex32]) -> Vec<Complex32> {
        self.held.extend(samples.iter().copied());
        let step = self.input_hz / self.output_hz;
        let mut out = Vec::new();
        loop {
            let x = self.pos - self.origin;
            if x < 0.0 {
                break;
            }
            let index = x.floor() as usize;
            if index >= self.held.len() {
                break;
            }
            let frac = x - index as f64;
            if frac < 1e-12 {
                out.push(self.held[index]);
            } else if index + 1 < self.held.len() {
                let left = self.held[index];
                let right = self.held[index + 1];
                let mix = frac as f32;
                out.push(Complex32::new(
                    left.re + (right.re - left.re) * mix,
                    left.im + (right.im - left.im) * mix,
                ));
            } else {
                break;
            }
            self.pos += step;
        }
        let drop = (self.pos - self.origin).floor().max(0.0) as usize;
        let drop = drop.min(self.held.len().saturating_sub(1));
        if drop > 0 {
            self.held.drain(..drop);
            self.origin += drop as f64;
        }
        out
    }
}

enum Incoming {
    Cancel,
    Closed,
    Message(Message),
}

impl KiwiIqSource {
    pub fn connect(config: KiwiIqConfig, cancel: &Cancel) -> Result<Self> {
        Self::connect_keepalive(config, cancel, Duration::from_secs(5))
    }

    pub fn connect_keepalive(
        config: KiwiIqConfig,
        cancel: &Cancel,
        keepalive_every: Duration,
    ) -> Result<Self> {
        config.validate()?;
        if cancel.is_cancelled() {
            return Err(Cancelled.into());
        }
        let url = prepare_url(&config.url)?;
        let mut socket = dial(&url)?;
        if let Err(error) = announce(&mut socket, &config) {
            end_socket(&mut socket);
            return Err(closed_error(error));
        }
        let mut source = Self {
            socket,
            info: SourceInfo {
                rate_hz: 12_000,
                rf_center_hz: config.dial_hz,
                start_utc: OffsetDateTime::now_utc(),
            },
            provenance: CentreProvenance::Requested,
            next_index: 0,
            ready: Vec::new(),
            after_gap: Vec::new(),
            missing: None,
            clock: Clock::new(12_000.0, 12_000),
            last_seq: None,
            kick: None,
            last_keepalive: Instant::now(),
            keepalive_every,
            tuned: false,
            interactive: false,
            config,
        };
        while !source.tuned {
            match source.poll(cancel) {
                Ok(Incoming::Cancel) => return Err(Cancelled.into()),
                Ok(Incoming::Closed) => return Err("pending:websdr.closed".into()),
                Ok(Incoming::Message(message)) => {
                    if let Err(error) = source.ingest(message) {
                        return Err(closed_error(error));
                    }
                }
                Err(error) => return Err(closed_error(error)),
            }
        }
        Ok(source)
    }

    fn poll(&mut self, cancel: &Cancel) -> Result<Incoming> {
        loop {
            if cancel.is_cancelled() {
                return Ok(Incoming::Cancel);
            }
            if self.tuned
                && let Err(error) = self.keepalive()
            {
                return peer_or(error);
            }
            match self.socket.read() {
                Ok(Message::Ping(payload)) => {
                    if let Err(error) = write_message(&mut self.socket, Message::Pong(payload)) {
                        return peer_or(error);
                    }
                }
                Ok(Message::Pong(_) | Message::Frame(_)) => {}
                Ok(Message::Close(_)) => {
                    end_socket(&mut self.socket);
                    return Ok(Incoming::Closed);
                }
                Ok(message) => return Ok(Incoming::Message(message)),
                Err(error) if waiting(&error) => thread::sleep(POLL_WAIT),
                Err(error) if peer_closed(&error) => return Ok(Incoming::Closed),
                Err(error) => return Err(error.into()),
            }
        }
    }

    fn keepalive(&mut self) -> Result<()> {
        if self.last_keepalive.elapsed() < self.keepalive_every {
            return Ok(());
        }
        send_text(&mut self.socket, KEEPALIVE)?;
        self.last_keepalive = Instant::now();
        Ok(())
    }

    fn ingest(&mut self, message: Message) -> Result<()> {
        match message {
            Message::Binary(bytes) if bytes.starts_with(b"SND") => self.ingest_snd(&bytes),
            Message::Binary(bytes) if bytes.starts_with(b"W/F") => Ok(()),
            Message::Binary(bytes) => match msg_text(&bytes) {
                Some(text) => self.ingest_msg(text),
                None => Ok(()),
            },
            Message::Text(text) => self.ingest_msg(text.as_str()),
            _ => Ok(()),
        }
    }

    fn ingest_msg(&mut self, text: &str) -> Result<()> {
        if let Some(kick) = kick_from(text) {
            return self.stop(kick);
        }
        let (audio, sample) = rates(text);
        if let Some(sample) = sample {
            if !sample.is_finite() || sample <= 0.0 {
                return Err("pending:websdr.rate".into());
            }
            self.clock.set_input(sample);
        }
        if let Some(audio) = audio
            && !self.tuned
        {
            validate_rate(audio).map_err(|_| "pending:websdr.rate")?;
            let sample = sample
                .filter(|hz| hz.is_finite() && *hz > 0.0)
                .unwrap_or(f64::from(audio));
            self.clock = Clock::new(sample, audio);
            self.info.rate_hz = audio;
            let line = tune_line(
                self.config.dial_hz,
                self.config.low_cut_hz,
                self.config.high_cut_hz,
            )?;
            for command in [
                ar_ok(audio).as_str(),
                line.as_str(),
                AGC,
                SQUELCH,
                COMPRESSION,
                LITTLE_ENDIAN,
                KEEPALIVE,
            ] {
                send_text(&mut self.socket, command)?;
            }
            self.last_keepalive = Instant::now();
            self.tuned = true;
        }
        Ok(())
    }

    fn ingest_snd(&mut self, bytes: &[u8]) -> Result<()> {
        if !self.tuned {
            return Ok(());
        }
        let frame = decode_snd(bytes)?;
        if frame.flags & 0x04 != 0 {
            self.provenance = CentreProvenance::Verified;
        }
        let count = frame.samples.len();
        if let Some(previous) = self.last_seq {
            let delta = frame.seq.wrapping_sub(previous);
            if delta != 1 {
                self.clock.reset();
                self.ready.clear();
                self.next_index = 0;
                let missing = (delta > 1 && delta < 10_000 && count > 0)
                    .then_some(u64::from(delta - 1) * count as u64);
                self.after_gap = self.clock.push(&frame.samples);
                self.missing = Some(missing);
                self.last_seq = Some(frame.seq);
                return Ok(());
            }
        }
        self.last_seq = Some(frame.seq);
        self.ready.extend(self.clock.push(&frame.samples));
        Ok(())
    }

    fn stop(&mut self, kick: KiwiKick) -> Result<()> {
        self.kick = Some(kick.clone());
        end_socket(&mut self.socket);
        Err(kick.into())
    }

    fn take_block(&mut self) -> Result<Option<IqBlock>> {
        if self.ready.is_empty() {
            return Ok(None);
        }
        let count = self
            .ready
            .len()
            .min(block_samples(self.info.rate_hz, self.interactive));
        let samples: Vec<_> = self.ready.drain(..count).collect();
        if self.next_index == 0 {
            let nanos = samples.len() as i64 * 1_000_000_000 / i64::from(self.info.rate_hz.max(1));
            self.info.start_utc = OffsetDateTime::now_utc() - time::Duration::nanoseconds(nanos);
        }
        make_block(&mut self.next_index, samples).map(Some)
    }
}

impl IqSource for KiwiIqSource {
    fn info(&self) -> SourceInfo {
        self.info
    }

    fn is_live(&self) -> bool {
        true
    }

    fn tuning_capability(&self) -> TuningCapability {
        TuningCapability::RequestedOnly(vec![TuningRange {
            minimum_hz: 1,
            maximum_hz: HF_MAX_HZ,
            step_hz: 0,
        }])
    }

    fn centre_provenance(&self) -> CentreProvenance {
        self.provenance
    }

    fn set_interactive(&mut self, interactive: bool) {
        self.interactive = interactive;
    }

    fn set_rx_center(&mut self, hz: i64, cancel: &Cancel) -> Result<RetuneOutcome> {
        if cancel.is_cancelled() {
            return Err(Cancelled.into());
        }
        if let Some(kick) = self.kick.clone() {
            return Err(kick.into());
        }
        if !self.tuning_capability().can_tune(hz) {
            return Err("pending:websdr.dial".into());
        }
        let discarded = (self.ready.len() + self.after_gap.len() + self.clock.buffered()) as u64;
        let line = tune_line(hz, self.config.low_cut_hz, self.config.high_cut_hz)?;
        send_text(&mut self.socket, &line).map_err(closed_error)?;
        self.config.dial_hz = hz;
        self.ready.clear();
        self.after_gap.clear();
        self.missing = None;
        self.clock.reset();
        self.last_seq = None;
        self.next_index = 0;
        self.provenance = CentreProvenance::Requested;
        self.info.rf_center_hz = hz;
        self.info.start_utc = OffsetDateTime::now_utc();
        Ok(RetuneOutcome {
            info: self.info,
            provenance: CentreProvenance::Requested,
            discarded_samples: discarded,
        })
    }

    fn read_block(&mut self, cancel: &Cancel) -> Result<Option<IqBlock>> {
        match self.read_next(cancel)? {
            ReadOutcome::Block(block) => Ok(Some(block)),
            ReadOutcome::End => Ok(None),
            ReadOutcome::Gap { kind, .. } => Err(format!("web SDR discontinuity: {kind:?}").into()),
        }
    }

    fn read_next(&mut self, cancel: &Cancel) -> Result<ReadOutcome> {
        if let Some(kick) = self.kick.clone() {
            return Err(kick.into());
        }
        loop {
            if let Some(missing) = self.missing.take() {
                self.ready.append(&mut self.after_gap);
                return Ok(ReadOutcome::Gap {
                    kind: GapKind::Discontinuity,
                    missing_samples: missing,
                });
            }
            if let Some(block) = self.take_block()? {
                return Ok(ReadOutcome::Block(block));
            }
            if cancel.is_cancelled() {
                return Ok(ReadOutcome::End);
            }
            match self.poll(cancel) {
                Ok(Incoming::Cancel | Incoming::Closed) => return Ok(ReadOutcome::End),
                Ok(Incoming::Message(message)) => {
                    if let Err(error) = self.ingest(message) {
                        if peer_down(&error) {
                            return Ok(ReadOutcome::End);
                        }
                        return Err(error);
                    }
                }
                Err(error) if peer_down(&error) => return Ok(ReadOutcome::End),
                Err(error) => return Err(error),
            }
        }
    }
}

fn dial(url: &str) -> Result<Socket> {
    let (socket, _) = tungstenite::connect(url)?;
    Ok(socket)
}

fn announce(socket: &mut Socket, config: &KiwiIqConfig) -> Result<()> {
    prepare_socket(socket)?;
    let auth = auth_line(config.password.as_deref())?;
    let ident = ident_line(&config.callsign)?;
    send_text(socket, &auth)?;
    send_text(socket, &ident)?;
    Ok(())
}

fn prepare_socket(socket: &Socket) -> Result<()> {
    let apply = |stream: &TcpStream| {
        stream.set_nodelay(true)?;
        // SO_RCVTIMEO / SO_SNDTIMEO leave a Windows socket indeterminate after the
        // deadline and the next read or write is WSAECONNRESET. Poll instead.
        stream.set_nonblocking(true)?;
        Ok::<(), io::Error>(())
    };
    match socket.get_ref() {
        MaybeTlsStream::Plain(stream) => apply(stream)?,
        MaybeTlsStream::Rustls(stream) => apply(stream.get_ref())?,
        _ => return Err("pending:websdr.tls".into()),
    }
    Ok(())
}

fn send_text(socket: &mut Socket, text: &str) -> Result<()> {
    write_message(socket, Message::text(text))
}

fn write_message(socket: &mut Socket, message: Message) -> Result<()> {
    let deadline = Instant::now() + WRITE_BUDGET;
    if let Err(error) = socket.write(message)
        && !waiting(&error)
    {
        return socket_error(error);
    }
    loop {
        match socket.flush() {
            Ok(()) => return Ok(()),
            Err(error) if waiting(&error) => {
                if Instant::now() >= deadline {
                    return Err(
                        io::Error::new(ErrorKind::TimedOut, "websdr write timed out").into(),
                    );
                }
                thread::sleep(POLL_WAIT);
            }
            Err(error) => return socket_error(error),
        }
    }
}

fn socket_error(error: tungstenite::Error) -> Result<()> {
    if peer_closed(&error) {
        Err(PeerDown.into())
    } else {
        Err(error.into())
    }
}

fn peer_or(error: crate::Error) -> Result<Incoming> {
    if peer_down(&error) {
        Ok(Incoming::Closed)
    } else {
        Err(error)
    }
}

fn peer_down(error: &crate::Error) -> bool {
    error.downcast_ref::<PeerDown>().is_some()
}

fn closed_error(error: crate::Error) -> crate::Error {
    if peer_down(&error) {
        "pending:websdr.closed".into()
    } else {
        error
    }
}

fn waiting(error: &tungstenite::Error) -> bool {
    matches!(
        error,
        tungstenite::Error::Io(io)
            if matches!(
                io.kind(),
                ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted
            )
    )
}

fn peer_closed(error: &tungstenite::Error) -> bool {
    match error {
        tungstenite::Error::ConnectionClosed | tungstenite::Error::AlreadyClosed => true,
        tungstenite::Error::Protocol(protocol) => {
            *protocol == tungstenite::error::ProtocolError::ResetWithoutClosingHandshake
        }
        tungstenite::Error::Io(io) => matches!(
            io.kind(),
            ErrorKind::ConnectionReset
                | ErrorKind::ConnectionAborted
                | ErrorKind::BrokenPipe
                | ErrorKind::UnexpectedEof
        ),
        _ => false,
    }
}

fn end_socket(socket: &mut Socket) {
    let deadline = Instant::now() + CLOSE_BUDGET;
    let _ = socket.close(None);
    loop {
        match socket.flush() {
            Ok(()) => break,
            Err(error) if waiting(&error) && Instant::now() < deadline => thread::sleep(POLL_WAIT),
            Err(_) => break,
        }
    }
    while Instant::now() < deadline {
        match socket.read() {
            Ok(_) => {}
            Err(error) if waiting(&error) => break,
            Err(_) => break,
        }
    }
    let shutdown = |stream: &TcpStream| {
        let _ = stream.shutdown(Shutdown::Write);
    };
    match socket.get_mut() {
        MaybeTlsStream::Plain(stream) => shutdown(stream),
        MaybeTlsStream::Rustls(stream) => shutdown(stream.get_mut()),
        _ => {}
    }
}

impl Drop for KiwiIqSource {
    fn drop(&mut self) {
        end_socket(&mut self.socket);
    }
}

pub fn prepare_url(raw: &str) -> Result<String> {
    let url = raw.trim();
    if url.is_empty() || url.chars().any(|c| c.is_whitespace() || c == '\0') || url.contains('@') {
        return Err("pending:websdr.url".into());
    }
    let Some(rest) = url
        .strip_prefix("ws://")
        .or_else(|| url.strip_prefix("wss://"))
    else {
        return Err("pending:websdr.url".into());
    };
    if rest.is_empty() || rest.starts_with('/') || rest.starts_with('?') {
        return Err("pending:websdr.url".into());
    }
    let (path, query) = match rest.split_once('?') {
        Some((path, query)) => (path, Some(query)),
        None => (rest, None),
    };
    if query.is_some_and(|query| {
        query.split('&').any(|part| {
            let key = part.split('=').next().unwrap_or("");
            key == "camp"
        })
    }) {
        return Err("pending:websdr.camp".into());
    }
    if path.contains("/wb/") || path.ends_with("/wb") {
        return Err("pending:websdr.wideband".into());
    }
    let path = path.trim_end_matches('/');
    let scheme = if url.starts_with("wss://") {
        "wss"
    } else {
        "ws"
    };
    if path.ends_with("/SND") {
        return Ok(match query {
            Some(query) => format!("{scheme}://{path}?{query}"),
            None => format!("{scheme}://{path}"),
        });
    }
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| "pending:websdr.url")?
        .as_millis();
    Ok(match query {
        Some(query) => format!("{scheme}://{path}/{millis}/SND?{query}"),
        None => format!("{scheme}://{path}/{millis}/SND"),
    })
}

fn auth_line(password: Option<&str>) -> Result<String> {
    match password
        .map(str::trim)
        .filter(|password| !password.is_empty())
    {
        None => Ok("SET auth t=kiwi p=".to_owned()),
        Some(password)
            if password
                .chars()
                .any(|c| c.is_whitespace() || c == '#' || c == '\0') =>
        {
            Err("pending:websdr.password".into())
        }
        Some(password) => Ok(format!("SET auth t=prot p={password}")),
    }
}

fn ident_line(callsign: &str) -> Result<String> {
    let callsign = callsign.trim();
    if callsign.len() > 16
        || callsign
            .chars()
            .any(|c| !c.is_ascii_alphanumeric() && c != '/')
    {
        return Err("pending:websdr.callsign".into());
    }
    Ok(format!("SET ident_user={callsign}"))
}

fn tune_line(dial_hz: i64, low_cut_hz: i32, high_cut_hz: i32) -> Result<String> {
    if !(1..=HF_MAX_HZ).contains(&dial_hz) {
        return Err("pending:websdr.dial".into());
    }
    let hz = dial_hz.unsigned_abs();
    Ok(format!(
        "SET mod=iq low_cut={low_cut_hz} high_cut={high_cut_hz} freq={}.{:03}",
        hz / 1000,
        hz % 1000
    ))
}

fn ar_ok(audio_rate: u32) -> String {
    format!("SET AR OK in={audio_rate} out=48000")
}

fn rates(text: &str) -> (Option<u32>, Option<f64>) {
    let mut audio = None;
    let mut sample = None;
    for (key, value) in pairs(text) {
        if key == "audio_rate" {
            audio = value.parse().ok();
        } else if key == "sample_rate" {
            sample = value.parse().ok();
        }
    }
    (audio, sample)
}

fn kick_from(text: &str) -> Option<KiwiKick> {
    let pairs: Vec<_> = pairs(text).collect();
    let value = |key: &str| {
        pairs
            .iter()
            .find(|(name, _)| *name == key)
            .map(|(_, value)| (*value).to_owned())
    };
    if let Some(value) = value("too_busy") {
        return Some(KiwiKick::TooBusy(value));
    }
    if let Some(value) = value("down") {
        return Some(KiwiKick::Down(value));
    }
    if let Some(value) = value("redirect") {
        return Some(KiwiKick::Redirect(value));
    }
    if let Some(value) = value("badp") {
        return Some(KiwiKick::Badp(value));
    }
    if let Some(value) = value("backoff") {
        return Some(KiwiKick::Backoff(value));
    }
    if let Some(value) = value("inactivity_timeout").or_else(|| value("inactivity")) {
        return Some(KiwiKick::Inactivity(value));
    }
    None
}

fn pairs(text: &str) -> impl Iterator<Item = (&str, &str)> {
    text.split_whitespace()
        .filter_map(|item| item.split_once('='))
}

fn msg_text(bytes: &[u8]) -> Option<&str> {
    if bytes.len() >= 4 && bytes.starts_with(b"MSG") {
        std::str::from_utf8(&bytes[4..]).ok()
    } else {
        None
    }
}

struct Snd {
    flags: u8,
    seq: u32,
    samples: Vec<Complex32>,
}

fn decode_snd(bytes: &[u8]) -> Result<Snd> {
    if bytes.len() < 20 || &bytes[..3] != b"SND" {
        return Err("pending:websdr.frame".into());
    }
    let flags = bytes[3];
    if flags & 0x10 != 0 {
        return Err("pending:websdr.compressed".into());
    }
    if flags & 0x08 == 0 {
        return Err("pending:websdr.not_iq".into());
    }
    let seq = u32::from_le_bytes(bytes[4..8].try_into().map_err(|_| "pending:websdr.frame")?);
    let body = &bytes[20..];
    if !body.len().is_multiple_of(4) {
        return Err("pending:websdr.frame".into());
    }
    let little = flags & 0x80 != 0;
    let mut samples = Vec::with_capacity(body.len() / 4);
    for chunk in body.as_chunks::<4>().0 {
        let (i, q) = if little {
            (
                i16::from_le_bytes([chunk[0], chunk[1]]),
                i16::from_le_bytes([chunk[2], chunk[3]]),
            )
        } else {
            (
                i16::from_be_bytes([chunk[0], chunk[1]]),
                i16::from_be_bytes([chunk[2], chunk[3]]),
            )
        };
        let sample = Complex32::new(f32::from(i) / 32768.0, f32::from(q) / 32768.0);
        if !sample.re.is_finite() || !sample.im.is_finite() {
            return Err("pending:websdr.sample".into());
        }
        samples.push(sample);
    }
    Ok(Snd {
        flags,
        seq,
        samples,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::ErrorKind,
        net::{Shutdown, TcpListener},
        sync::{
            Arc, Mutex,
            atomic::{AtomicUsize, Ordering},
            mpsc,
        },
        thread,
    };
    use tungstenite::{Message, accept};

    fn near(sample: Complex32, i: i16, q: i16) -> bool {
        let expect = Complex32::new(f32::from(i) / 32768.0, f32::from(q) / 32768.0);
        (sample.re - expect.re).abs() < 1e-6 && (sample.im - expect.im).abs() < 1e-6
    }

    fn snd(flags: u8, seq: u32, iq: &[(i16, i16)]) -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend(b"SND");
        bytes.push(flags);
        bytes.extend(seq.to_le_bytes());
        bytes.extend(0x04F6u16.to_be_bytes());
        bytes.push(0);
        bytes.push(0);
        bytes.extend(0u32.to_le_bytes());
        bytes.extend(0u32.to_le_bytes());
        for (i, q) in iq {
            bytes.extend(i.to_le_bytes());
            bytes.extend(q.to_le_bytes());
        }
        bytes
    }

    fn send_msg(
        socket: &mut tungstenite::WebSocket<TcpStream>,
        body: &str,
    ) -> std::result::Result<(), String> {
        let mut bytes = b"MSG ".to_vec();
        bytes.extend(body.as_bytes());
        push(socket, Message::binary(bytes))
    }

    fn push(
        socket: &mut tungstenite::WebSocket<TcpStream>,
        message: Message,
    ) -> std::result::Result<(), String> {
        let deadline = Instant::now() + Duration::from_secs(2);
        if let Err(error) = socket.write(message)
            && !mock_waiting(&error)
        {
            return Err(error.to_string());
        }
        loop {
            match socket.flush() {
                Ok(()) => return Ok(()),
                Err(error) if mock_waiting(&error) && Instant::now() < deadline => {
                    thread::sleep(POLL_WAIT);
                }
                Err(error) => return Err(error.to_string()),
            }
        }
    }

    fn read_text(
        socket: &mut tungstenite::WebSocket<TcpStream>,
    ) -> std::result::Result<String, String> {
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            match socket.read() {
                Ok(Message::Text(text)) => return Ok(text.as_str().to_owned()),
                Ok(other) => return Err(format!("expected text, got {other:?}")),
                Err(error) if mock_waiting(&error) && Instant::now() < deadline => {
                    thread::sleep(POLL_WAIT);
                }
                Err(error) => return Err(error.to_string()),
            }
        }
    }

    fn mock_waiting(error: &tungstenite::Error) -> bool {
        matches!(
            error,
            tungstenite::Error::Io(io)
                if matches!(
                    io.kind(),
                    ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted
                )
        )
    }

    fn peer_reset(error: &tungstenite::Error) -> bool {
        match error {
            tungstenite::Error::ConnectionClosed | tungstenite::Error::AlreadyClosed => true,
            tungstenite::Error::Io(io) => matches!(
                io.kind(),
                ErrorKind::ConnectionReset
                    | ErrorKind::ConnectionAborted
                    | ErrorKind::BrokenPipe
                    | ErrorKind::UnexpectedEof
            ),
            _ => false,
        }
    }

    /// After the script's byte checks have passed, a Windows RST is the peer
    /// finishing. It is not a failed assertion.
    fn retire(socket: &mut tungstenite::WebSocket<TcpStream>) {
        let deadline = Instant::now() + CLOSE_BUDGET;
        let _ = socket.close(None);
        loop {
            match socket.flush() {
                Ok(()) => break,
                Err(error) if mock_waiting(&error) && Instant::now() < deadline => {
                    thread::sleep(POLL_WAIT);
                }
                Err(_) => break,
            }
        }
        while Instant::now() < deadline {
            match socket.read() {
                Ok(_) => {}
                Err(error) if mock_waiting(&error) => break,
                Err(error) if peer_reset(&error) => {
                    let _ = socket.get_mut().shutdown(Shutdown::Write);
                    return;
                }
                Err(_) => break,
            }
        }
        let _ = socket.get_mut().shutdown(Shutdown::Write);
    }

    fn expect_handshake(
        socket: &mut tungstenite::WebSocket<TcpStream>,
        auth: &str,
        ident: &str,
        freq: &str,
    ) -> std::result::Result<(), String> {
        let got_auth = read_text(socket)?;
        if got_auth != auth {
            return Err(format!("auth bytes {got_auth:?}"));
        }
        let got_ident = read_text(socket)?;
        if got_ident != ident {
            return Err(format!("ident bytes {got_ident:?}"));
        }
        send_msg(socket, "audio_rate=12000 sample_rate=12001.188000")?;
        let got = [
            read_text(socket)?,
            read_text(socket)?,
            read_text(socket)?,
            read_text(socket)?,
            read_text(socket)?,
            read_text(socket)?,
            read_text(socket)?,
        ];
        let expect = [
            "SET AR OK in=12000 out=48000".to_owned(),
            format!("SET mod=iq low_cut=-5000 high_cut=5000 freq={freq}"),
            AGC.to_owned(),
            SQUELCH.to_owned(),
            COMPRESSION.to_owned(),
            LITTLE_ENDIAN.to_owned(),
            KEEPALIVE.to_owned(),
        ];
        if got != expect {
            return Err(format!("commands {got:?}"));
        }
        Ok(())
    }

    struct Mock {
        port: u16,
        accepts: Arc<AtomicUsize>,
        release: mpsc::Sender<()>,
        thread: thread::JoinHandle<std::result::Result<(), String>>,
    }

    fn serve(
        script: impl FnOnce(&mut tungstenite::WebSocket<TcpStream>) -> std::result::Result<(), String>
        + Send
        + 'static,
    ) -> Mock {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let accepts = Arc::new(AtomicUsize::new(0));
        let seen = Arc::clone(&accepts);
        let (release, gate) = mpsc::channel();
        let thread = thread::spawn(move || {
            listener
                .set_nonblocking(true)
                .map_err(|error| error.to_string())?;
            let started = Instant::now();
            let tcp = loop {
                match listener.accept() {
                    Ok((tcp, _)) => break tcp,
                    Err(error) if error.kind() == ErrorKind::WouldBlock => {
                        if started.elapsed() > Duration::from_secs(2) {
                            return Err("client did not connect to 127.0.0.1".into());
                        }
                        thread::sleep(Duration::from_millis(10));
                    }
                    Err(error) => return Err(error.to_string()),
                }
            };
            seen.fetch_add(1, Ordering::SeqCst);
            tcp.set_nodelay(true).map_err(|error| error.to_string())?;
            let mut socket = accept(tcp).map_err(|error| error.to_string())?;
            socket
                .get_ref()
                .set_nonblocking(true)
                .map_err(|error| error.to_string())?;
            let result = script(&mut socket);
            let _ = gate.recv_timeout(Duration::from_secs(2));
            retire(&mut socket);
            drop(socket);
            listener.set_nonblocking(true).ok();
            thread::sleep(Duration::from_millis(50));
            if listener.accept().is_ok() {
                seen.fetch_add(1, Ordering::SeqCst);
            }
            result
        });
        Mock {
            port,
            accepts,
            release,
            thread,
        }
    }

    fn finish(mock: Mock) -> usize {
        drop(mock.release);
        let result = mock.thread.join().unwrap();
        result.unwrap();
        mock.accepts.load(Ordering::SeqCst)
    }

    fn config(port: u16, password: Option<&str>) -> KiwiIqConfig {
        KiwiIqConfig {
            url: format!("ws://127.0.0.1:{port}/1/SND"),
            password: password.map(str::to_owned),
            callsign: "N0CALL".into(),
            dial_hz: 14_074_000,
            low_cut_hz: -5000,
            high_cut_hz: 5000,
            opted_in: true,
        }
    }

    #[test]
    fn websdr_url_stays_on_the_typed_host_and_rejects_wideband() {
        let url = prepare_url("ws://127.0.0.1:9").unwrap();
        assert!(url.starts_with("ws://127.0.0.1:9/"), "{url}");
        assert!(url.ends_with("/SND"), "{url}");
        assert_eq!(
            prepare_url("ws://127.0.0.1:9/1/SND").unwrap(),
            "ws://127.0.0.1:9/1/SND"
        );
        assert!(prepare_url("http://127.0.0.1:9").is_err());
        assert!(prepare_url("ws://127.0.0.1:9/wb/1/SND").is_err());
        assert!(prepare_url("ws://127.0.0.1:9/1/SND?camp=1").is_err());
    }

    #[test]
    fn websdr_resamples_measured_clock_to_pipeline_rate() {
        let mut clock = Clock::new(24_000.0, 12_000);
        let samples: Vec<_> = (0..4)
            .map(|n| Complex32::new(n as f32, -(n as f32)))
            .collect();
        let out = clock.push(&samples);
        assert_eq!(out, vec![samples[0], samples[2]]);
        let mut constant = Clock::new(12001.188, 12_000);
        let tone = Complex32::new(100.0 / 32768.0, -100.0 / 32768.0);
        let out = constant.push(&[tone; 8]);
        assert!(out.iter().all(|sample| near(*sample, 100, -100)));
        assert!(!out.is_empty());
    }

    #[test]
    fn websdr_handshake_decodes_le_iq_reports_gap_and_confirms_freq() {
        let mock = serve(|socket| {
            expect_handshake(
                socket,
                "SET auth t=kiwi p=",
                "SET ident_user=N0CALL",
                "14074.000",
            )?;
            push(socket, Message::binary(snd(0x88, 1, &[(100, -100)])))?;
            push(socket, Message::binary(snd(0x8C, 3, &[(100, -100)])))?;
            Ok(())
        });
        let cancel = Cancel::default();
        let mut source = KiwiIqSource::connect(config(mock.port, None), &cancel).unwrap();
        let first = match source.read_next(&cancel).unwrap() {
            ReadOutcome::Block(block) => block,
            other => panic!("expected samples, got {other:?}"),
        };
        assert_eq!(source.info().rate_hz, 12_000);
        assert_eq!(source.info().rf_center_hz, 14_074_000);
        assert_eq!(source.centre_provenance(), CentreProvenance::Requested);
        assert_eq!(first.first_index, 0);
        assert!(near(first.samples[0], 100, -100));
        match source.read_next(&cancel).unwrap() {
            ReadOutcome::Gap {
                kind: GapKind::Discontinuity,
                missing_samples: Some(1),
            } => {}
            other => panic!("expected one-frame gap, got {other:?}"),
        }
        let second = match source.read_next(&cancel).unwrap() {
            ReadOutcome::Block(block) => block,
            other => panic!("expected samples after gap, got {other:?}"),
        };
        assert_eq!(second.first_index, 0);
        assert_eq!(source.centre_provenance(), CentreProvenance::Verified);
        assert!(near(second.samples[0], 100, -100));
        assert_eq!(finish(mock), 1);
    }

    #[test]
    fn websdr_retune_sends_set_freq_resets_index_and_stays_requested() {
        let seen = Arc::new(Mutex::new(String::new()));
        let record = Arc::clone(&seen);
        let mock = serve(move |socket| {
            expect_handshake(
                socket,
                "SET auth t=prot p=s3cret",
                "SET ident_user=N0CALL",
                "14074.000",
            )?;
            push(socket, Message::binary(snd(0x88, 1, &[(100, -100)])))?;
            let line = read_text(socket)?;
            *record.lock().unwrap() = line;
            push(socket, Message::binary(snd(0x88, 1, &[(50, -50)])))?;
            Ok(())
        });
        let cancel = Cancel::default();
        let mut source = KiwiIqSource::connect(config(mock.port, Some("s3cret")), &cancel).unwrap();
        let _ = source.read_next(&cancel).unwrap();
        let outcome = source.set_rx_center(7_074_000, &cancel).unwrap();
        assert_eq!(outcome.provenance, CentreProvenance::Requested);
        assert_eq!(outcome.info.rf_center_hz, 7_074_000);
        assert_eq!(source.centre_provenance(), CentreProvenance::Requested);
        let block = match source.read_next(&cancel).unwrap() {
            ReadOutcome::Block(block) => block,
            other => panic!("expected retuned samples, got {other:?}"),
        };
        assert_eq!(block.first_index, 0);
        assert!(near(block.samples[0], 50, -50));
        assert_eq!(source.centre_provenance(), CentreProvenance::Requested);
        drop(source);
        assert_eq!(finish(mock), 1);
        assert_eq!(
            seen.lock().unwrap().as_str(),
            "SET mod=iq low_cut=-5000 high_cut=5000 freq=7074.000"
        );
    }

    #[test]
    fn websdr_keepalive_while_the_server_is_quiet() {
        let mock = serve(|socket| {
            expect_handshake(
                socket,
                "SET auth t=kiwi p=",
                "SET ident_user=N0CALL",
                "14074.000",
            )?;
            let line = read_text(socket)?;
            if line != KEEPALIVE {
                return Err(format!("keepalive bytes {line:?}"));
            }
            push(socket, Message::binary(snd(0x88, 1, &[(1, -1)])))?;
            Ok(())
        });
        let cancel = Cancel::default();
        let mut source = KiwiIqSource::connect_keepalive(
            config(mock.port, None),
            &cancel,
            Duration::from_millis(40),
        )
        .unwrap();
        let block = match source.read_next(&cancel).unwrap() {
            ReadOutcome::Block(block) => block,
            other => panic!("expected samples after keepalive, got {other:?}"),
        };
        assert!(near(block.samples[0], 1, -1));
        assert_eq!(finish(mock), 1);
    }

    #[test]
    fn websdr_kicks_stop_without_reconnect() {
        for (body, display) in [
            ("too_busy=4", "pending:websdr.too_busy 4"),
            ("down=1", "pending:websdr.down 1"),
            (
                "redirect=ws://127.0.0.1:9/nope",
                "pending:websdr.redirect ws://127.0.0.1:9/nope",
            ),
            ("badp=1", "pending:websdr.badp 1"),
            ("backoff=busy", "pending:websdr.backoff busy"),
            ("inactivity_timeout=5", "pending:websdr.inactivity 5"),
        ] {
            let side = TcpListener::bind("127.0.0.1:0").unwrap();
            side.set_nonblocking(true).unwrap();
            let mock = serve({
                let body = body.to_owned();
                move |socket| {
                    expect_handshake(
                        socket,
                        "SET auth t=kiwi p=",
                        "SET ident_user=N0CALL",
                        "14074.000",
                    )?;
                    send_msg(socket, &body)?;
                    Ok(())
                }
            });
            let cancel = Cancel::default();
            let mut source = KiwiIqSource::connect(config(mock.port, None), &cancel).unwrap();
            let error = source.read_next(&cancel).unwrap_err();
            assert_eq!(error.to_string(), display, "{body}");
            assert!(error.downcast_ref::<KiwiKick>().is_some(), "{body}");
            let again = source.read_next(&cancel).unwrap_err();
            assert_eq!(again.to_string(), display, "{body}");
            drop(source);
            assert_eq!(finish(mock), 1, "{body}");
            assert!(side.accept().is_err(), "{body}");
        }
    }
}
