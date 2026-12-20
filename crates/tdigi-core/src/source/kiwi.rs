//! One receive-only KiwiSDR / Web-888 `SND` IQ socket.
//!
//! The bytes are written from the public protocol notes in `docs/WEBSDR.md`.
//! No reference-tree source is copied.

use std::{
    io::{self, ErrorKind},
    net::{Shutdown, TcpStream},
    sync::Arc,
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const TLS_ERROR: &str = "Secure connection failed. Check the hostname and certificate.";
const REDIRECT: &str = "Receiver redirected the connection. Enter the final address directly.";
const DISCONNECTED: &str = "Receiver disconnected. Try connecting again.";
const RATE_ERROR: &str = "Unsupported receiver sample rate. Try another receiver.";
const DIAL_ERROR: &str =
    "Frequency outside the receiver range. Check the band and receiver offset.";
const FRAME_ERROR: &str = "Invalid IQ frame. Reconnect to the receiver.";

use num_complex::Complex32;
use time::OffsetDateTime;
use tungstenite::{
    HandshakeError, Message,
    client::{IntoClientRequest, client_with_config},
    protocol::WebSocketConfig,
    stream::MaybeTlsStream,
};

use crate::{
    Cancel, Cancelled, Result,
    radio::{CentreProvenance, RetuneOutcome, TuningCapability, TuningRange},
};

use super::{
    CaptureInvalidated, GapKind, IqBlock, IqSource, ReadOutcome, SourceInfo, block_samples,
    make_block,
    tcp::{self, POLL_WAIT, TIMEOUT_ERROR, check_budget},
    validate_rate,
};

const AGC: &str = "SET agc=1 hang=0 thresh=-100 slope=6 decay=1000 manGain=50";
const SQUELCH: &str = "SET squelch=0 param=0";
const COMPRESSION: &str = "SET compression=0";
const LITTLE_ENDIAN: &str = "SET little-endian";
const KEEPALIVE: &str = "SET keepalive";
const WRITE_BUDGET: Duration = Duration::from_secs(5);
const SETUP_BUDGET: Duration = Duration::from_secs(10);
const CLOSE_BUDGET: Duration = Duration::from_millis(200);
const HF_MAX_HZ: i64 = 2_000_000_000;
const MAX_MESSAGE_BYTES: usize = 256 * 1024;
// Allow over two seconds of 512-sample frames at 48 kHz. Controls count too.
const MAX_RETUNE_READS: usize = 256;
const NEW_FREQ: u8 = 0x04;

/// The peer reset or closed the TCP connection. Windows reports that as
/// `WSAECONNRESET` when the other side drops a socket that still has unread bytes.
#[derive(Debug)]
struct PeerDown;

impl std::fmt::Display for PeerDown {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(DISCONNECTED)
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
    IpLimit,
    OperatorKick,
}

impl std::fmt::Display for KiwiKick {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Peer-supplied values can contain private addresses or terminal controls.
        f.write_str(match self {
            Self::TooBusy(_) => "Receiver full. Try later or choose another receiver.",
            Self::Down(_) => "Receiver offline. Try another receiver.",
            Self::Redirect(_) => REDIRECT,
            Self::Badp(_) => "Access denied. Check your password and receiver permissions.",
            Self::Backoff(_) => "Receiver requested a pause. Try later.",
            Self::Inactivity(_) => "Receiver disconnected after inactivity. Reconnect.",
            Self::IpLimit => {
                "Receiver listening limit reached. Choose another receiver or try again later."
            }
            Self::OperatorKick => {
                "The receiver operator ended this connection. Choose another receiver."
            }
        })
    }
}

impl std::error::Error for KiwiKick {}

#[derive(Clone, PartialEq, Eq)]
pub struct ReceiverPassword(String);

impl From<String> for ReceiverPassword {
    fn from(value: String) -> Self {
        Self(value)
    }
}

impl std::fmt::Debug for ReceiverPassword {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("[redacted]")
    }
}

#[derive(Clone, Debug)]
pub struct KiwiIqConfig {
    pub url: String,
    pub password: Option<ReceiverPassword>,
    pub callsign: String,
    pub dial_hz: i64,
    pub low_cut_hz: i32,
    pub high_cut_hz: i32,
    pub opted_in: bool,
}

pub(crate) fn rate_dependent_cuts(low: i32, high: i32) -> bool {
    (low, high) == (-5000, 5000)
}

pub fn filter_edge(rate: u32) -> i64 {
    (crate::radio::usable_half_width(rate) - 400).min(i64::from(rate) / 2 - 1000)
}

impl KiwiIqConfig {
    pub fn validate(&self) -> Result<()> {
        if !self.opted_in {
            return Err("Confirm permission to connect to this receiver.".into());
        }
        let url = receiver_url(&self.url)?;
        let password = self.password();
        if password.is_some() && !url.starts_with("wss://") {
            return Err(
                "A receiver password needs a secure connection. Use https:// or wss://.".into(),
            );
        }
        auth_line(password)?;
        ident_line(&self.callsign)?;
        tune_line(self.dial_hz, self.low_cut_hz, self.high_cut_hz)?;
        if self.low_cut_hz >= self.high_cut_hz {
            return Err(DIAL_ERROR.into());
        }
        Ok(())
    }

    fn password(&self) -> Option<&str> {
        self.password
            .as_ref()
            .map(|p| p.0.trim())
            .filter(|p| !p.is_empty())
    }
}

enum TuneState {
    Draining,
    AwaitingNewFrequency,
    AwaitingNextFrame,
    Streaming,
}

pub struct KiwiIqSource {
    socket: Socket,
    info: SourceInfo,
    tune_state: TuneState,
    next_index: u64,
    ready: Vec<Complex32>,
    after_gap: Option<GapFrame>,
    end: Option<Result<()>>,
    clock: Clock,
    // Discarded frames advance this sequence. Gap detection stays local to the segment.
    latest_seq: Option<u32>,
    last_frame: Option<(u32, usize, f64)>,
    kick: Option<KiwiKick>,
    last_keepalive: Instant,
    last_iq: Instant,
    keepalive_every: Duration,
    offset_hz: i64,
    tuned: bool,
    measured_rate: Option<f64>,
    discarded: u64,
    interactive: bool,
    config: KiwiIqConfig,
}

struct GapFrame {
    start_utc: OffsetDateTime,
    missing: Option<u64>,
    samples: Vec<Complex32>,
}

#[cfg(test)]
mod clock_tests;
mod resample;

struct Clock {
    input_hz: f64,
    output_hz: u32,
    resampler: resample::Resampler,
}

impl Clock {
    fn new(output_hz: u32) -> Self {
        Self {
            input_hz: f64::from(output_hz),
            output_hz,
            resampler: resample::Resampler::default(),
        }
    }

    fn set_input(&mut self, hz: f64) -> std::result::Result<(), CaptureInvalidated> {
        // Interpolation cannot recover RF outside the input Nyquist interval.
        // Otherwise a mirrored carrier can decode on a second, unrelated dial.
        let usable_span = 2.0 * crate::radio::usable_half_width(self.output_hz) as f64;
        let output = f64::from(self.output_hz);
        if !(usable_span.max(output / 2.0)..=2.0 * output).contains(&hz) {
            return Err(CaptureInvalidated::new(RATE_ERROR));
        }
        self.input_hz = hz;
        Ok(())
    }

    fn output_count(&self, wire_samples: u64) -> u64 {
        (wire_samples as f64 * f64::from(self.output_hz) / self.input_hz).round() as u64
    }

    fn reset(&mut self) {
        self.resampler = resample::Resampler::default();
    }

    fn buffered(&self) -> u64 {
        // Retain the existing accounting for the one input sample that can
        // straddle frames. Older filter history has already been delivered.
        self.resampler.pending() as u64 + self.output_count(u64::from(self.resampler.has_overlap()))
    }

    fn push(&mut self, samples: &[Complex32]) -> Vec<Complex32> {
        self.resampler
            .push(samples, self.input_hz / f64::from(self.output_hz))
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
        Self::connect_until(
            config,
            cancel,
            keepalive_every,
            Instant::now() + SETUP_BUDGET,
        )
    }

    fn connect_until(
        config: KiwiIqConfig,
        cancel: &Cancel,
        keepalive_every: Duration,
        deadline: Instant,
    ) -> Result<Self> {
        config.validate()?;
        check_budget(cancel, deadline)?;
        let url = prepare_url(&config.url)?;
        let mut socket = dial(&url, cancel, deadline, None)?;
        check_budget(cancel, deadline)?;
        let auth = auth_line(config.password())?;
        let ident = ident_line(&config.callsign)?;
        send_text(&mut socket, &auth, cancel, deadline).map_err(closed_error)?;
        send_text(&mut socket, &ident, cancel, deadline).map_err(closed_error)?;
        let mut source = Self {
            socket,
            info: SourceInfo {
                rate_hz: 12_000,
                rf_center_hz: config.dial_hz,
                start_utc: OffsetDateTime::now_utc(),
            },
            tune_state: TuneState::AwaitingNewFrequency,
            next_index: 0,
            ready: Vec::new(),
            after_gap: None,
            end: None,
            clock: Clock::new(12_000),
            latest_seq: None,
            last_frame: None,
            kick: None,
            last_keepalive: Instant::now(),
            last_iq: Instant::now(),
            keepalive_every,
            offset_hz: 0,
            tuned: false,
            measured_rate: None,
            discarded: 0,
            interactive: false,
            config,
        };
        source.wait_for_iq(cancel, deadline)?;
        Ok(source)
    }

    fn wait_for_iq(&mut self, cancel: &Cancel, deadline: Instant) -> Result<()> {
        while self.ready.is_empty() {
            match self.poll(cancel, Some(deadline)) {
                Ok(Incoming::Cancel) => return Err(Cancelled.into()),
                Ok(Incoming::Closed) => {
                    return Err(DISCONNECTED.into());
                }
                Ok(Incoming::Message(message)) => {
                    self.ingest(message, cancel, deadline)
                        .map_err(closed_error)?;
                }
                Err(error) => return Err(closed_error(error)),
            }
        }
        Ok(())
    }

    fn poll(&mut self, cancel: &Cancel, deadline: Option<Instant>) -> Result<Incoming> {
        loop {
            if cancel.is_cancelled() {
                return Ok(Incoming::Cancel);
            }
            if deadline.is_none() && self.last_iq.elapsed() > Duration::from_secs(20) {
                return Err(TIMEOUT_ERROR.into());
            }
            let write_deadline = deadline.unwrap_or_else(|| Instant::now() + WRITE_BUDGET);
            check_budget(cancel, write_deadline)?;
            if self.tuned
                && let Err(error) = self.keepalive(cancel, write_deadline)
            {
                return peer_or(error);
            }
            match self.socket.read() {
                Ok(message) => return Ok(Incoming::Message(message)),
                Err(error) if waiting(&error) => thread::sleep(POLL_WAIT),
                Err(error) if peer_closed(&error) => return Ok(Incoming::Closed),
                Err(error) => return Err(error.into()),
            }
        }
    }

    fn send_retune(&mut self, line: &str, cancel: &Cancel, deadline: Instant) -> Result<()> {
        // Read through tungstenite and TLS, which can both hold old frames.
        // SND has no request ID, so this cannot exclude a frame still in transit.
        self.tune_state = TuneState::Draining;
        for _ in 0..MAX_RETUNE_READS {
            check_budget(cancel, deadline)?;
            match self.socket.read() {
                Ok(message) => self.ingest(message, cancel, deadline)?,
                Err(tungstenite::Error::Io(error)) if error.kind() == ErrorKind::WouldBlock => {
                    self.tune_state = TuneState::AwaitingNewFrequency;
                    return send_text(&mut self.socket, line, cancel, deadline);
                }
                Err(tungstenite::Error::Io(error)) if error.kind() == ErrorKind::Interrupted => {}
                Err(error) => return socket_error(error),
            }
        }
        check_budget(cancel, deadline)?;
        Err("Too much receiver data is queued. Reconnect before changing frequency.".into())
    }

    fn keepalive(&mut self, cancel: &Cancel, deadline: Instant) -> Result<()> {
        if self.last_keepalive.elapsed() < self.keepalive_every {
            return Ok(());
        }
        send_text(&mut self.socket, KEEPALIVE, cancel, deadline)?;
        self.last_keepalive = Instant::now();
        Ok(())
    }

    fn ingest(&mut self, message: Message, cancel: &Cancel, deadline: Instant) -> Result<()> {
        match message {
            Message::Ping(payload) => {
                write_message(&mut self.socket, Message::Pong(payload), cancel, deadline)
            }
            Message::Close(_) => {
                end_socket(&mut self.socket);
                Err(PeerDown.into())
            }
            Message::Binary(bytes) if bytes.starts_with(b"SND") => self.ingest_snd(&bytes),
            Message::Binary(bytes) if bytes.starts_with(b"W/F") => Ok(()),
            Message::Binary(bytes) => match msg_text(&bytes) {
                Some(text) => self.ingest_msg(text, cancel, deadline),
                None => Ok(()),
            },
            Message::Text(text) => self.ingest_msg(text.as_str(), cancel, deadline),
            _ => Ok(()),
        }
    }

    fn update_tuning(
        &mut self,
        text: &str,
    ) -> std::result::Result<Option<u32>, CaptureInvalidated> {
        for (key, value) in pairs(text) {
            // Kiwi reports the RF offset in kHz but SET mod expects baseband.
            if key == "freq_offset" {
                let offset = value.parse::<f64>().unwrap_or(f64::NAN) * 1000.0;
                if !offset.is_finite()
                    || offset.abs() > 1e12
                    || (self.tuned && self.offset_hz != offset.round() as i64)
                {
                    return Err(CaptureInvalidated::new(
                        "Receiver frequency offset changed or is invalid. Reconnect to check tuning.",
                    ));
                }
                self.offset_hz = offset.round() as i64;
            }
        }
        let (audio, sample) = rates(text)?;
        if self.tuned && audio.is_some_and(|rate| rate != self.info.rate_hz) {
            return Err(CaptureInvalidated::new(
                "Receiver sample rate changed. Reconnect to update the bandwidth.",
            ));
        }
        if let Some(sample) = sample {
            self.measured_rate = Some(sample);
            if self.tuned {
                self.clock.set_input(sample)?;
            }
        }
        Ok(audio)
    }

    fn ingest_msg(&mut self, text: &str, cancel: &Cancel, deadline: Instant) -> Result<()> {
        if let Some(kick) = kick_from(text) {
            self.kick = Some(kick.clone());
            end_socket(&mut self.socket);
            // Retain the server's retry instruction even when this message
            // also makes the last samples unsafe to decode.
            if self.tuned
                && let Err(mut invalid) = self.update_tuning(text)
            {
                invalid.cause = Some(kick.into());
                return Err(invalid.into());
            }
            return Err(kick.into());
        }
        if let Some(audio) = self.update_tuning(text)?
            && !self.tuned
        {
            validate_rate(audio).map_err(|_| RATE_ERROR)?;
            self.clock = Clock::new(audio);
            if let Some(sample) = self.measured_rate {
                self.clock.set_input(sample)?;
            }
            self.info.rate_hz = audio;
            if rate_dependent_cuts(self.config.low_cut_hz, self.config.high_cut_hz) {
                let edge = filter_edge(audio) as i32;
                self.config.low_cut_hz = -edge;
                self.config.high_cut_hz = edge;
            }
            let line = tune_line(
                self.config.dial_hz - self.offset_hz,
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
                send_text(&mut self.socket, command, cancel, deadline)?;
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
        let count = frame.samples.len();
        if count == 0 {
            return Ok(());
        }
        // Sequence numbers continue across SET. Compare modulo 2^32 so MAX → 0
        // advances, and never let a replay move the boundary backwards.
        let fresh = self
            .latest_seq
            .is_none_or(|previous| frame.seq.wrapping_sub(previous) as i32 > 0);
        if fresh {
            self.latest_seq = Some(frame.seq);
        }
        let retain = match self.tune_state {
            TuneState::Draining => false,
            TuneState::AwaitingNewFrequency => fresh && frame.flags & NEW_FREQ != 0,
            TuneState::AwaitingNextFrame => fresh,
            TuneState::Streaming if !fresh => return Ok(()),
            TuneState::Streaming => true,
        };
        if !retain {
            self.discarded += self.clock.output_count(count as u64);
            return Ok(());
        }
        self.tune_state = TuneState::Streaming;
        self.last_iq = Instant::now();
        let previous = self
            .last_frame
            .replace((frame.seq, count, self.clock.input_hz));
        if let Some((previous, previous_count, previous_rate)) = previous {
            let delta = frame.seq.wrapping_sub(previous);
            if delta != 1 {
                let missing = (delta > 1
                    && delta < 10_000
                    && previous_count == count
                    && previous_rate == self.clock.input_hz)
                    .then(|| self.clock.output_count(u64::from(delta - 1) * count as u64));
                self.ready.extend(self.clock.resampler.finish());
                self.clock.reset();
                self.after_gap = Some(GapFrame {
                    start_utc: self.frame_start(count),
                    missing,
                    samples: self.clock.push(&frame.samples),
                });
                return Ok(());
            }
        } else {
            self.info.start_utc = self.frame_start(count);
        }
        self.ready.extend(self.clock.push(&frame.samples));
        Ok(())
    }

    fn frame_start(&self, samples: usize) -> OffsetDateTime {
        let nanos = (samples as f64 / self.clock.input_hz * 1e9).round() as i64;
        OffsetDateTime::now_utc() - time::Duration::nanoseconds(nanos)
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
        make_block(&mut self.next_index, samples).map(Some)
    }

    fn stream_ended(&mut self) -> Result<bool> {
        if let Some(result) = &mut self.end {
            // A retune can consume the terminal result between two short
            // reads of the tail. Never return IQ after reporting that result.
            self.ready.clear();
            std::mem::replace(result, Ok(()))?;
        }
        if let Some(kick) = self.kick.clone() {
            return Err(kick.into());
        }
        Ok(self.end.is_some())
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
        TuningCapability::Verified(vec![TuningRange {
            minimum_hz: (1 + self.offset_hz).max(1),
            maximum_hz: HF_MAX_HZ + self.offset_hz,
            step_hz: 0,
        }])
    }

    fn centre_provenance(&self) -> CentreProvenance {
        match self.tune_state {
            TuneState::Streaming => CentreProvenance::Verified,
            TuneState::Draining
            | TuneState::AwaitingNewFrequency
            | TuneState::AwaitingNextFrame => CentreProvenance::Requested,
        }
    }

    fn set_interactive(&mut self, interactive: bool) {
        self.interactive = interactive;
    }

    fn set_rx_center(&mut self, hz: i64, cancel: &Cancel) -> Result<RetuneOutcome> {
        if cancel.is_cancelled() {
            return Err(Cancelled.into());
        }
        if self.stream_ended()? {
            return Err(DISCONNECTED.into());
        }
        if !self.tuning_capability().can_tune(hz) {
            return Err(DIAL_ERROR.into());
        }
        let after_gap = self.after_gap.take().map_or(0, |frame| frame.samples.len());
        self.discarded = (self.ready.len() + after_gap) as u64 + self.clock.buffered();
        self.ready.clear();
        self.clock.reset();
        self.last_frame = None;
        self.next_index = 0;
        let deadline = Instant::now() + SETUP_BUDGET;
        if hz != self.info.rf_center_hz {
            let line = tune_line(
                hz - self.offset_hz,
                self.config.low_cut_hz,
                self.config.high_cut_hz,
            )?;
            if let Err(error) = self.send_retune(&line, cancel, deadline) {
                end_socket(&mut self.socket);
                return Err(closed_error(error));
            }
        } else {
            self.tune_state = TuneState::AwaitingNextFrame;
        }
        if let Err(error) = self.wait_for_iq(cancel, deadline) {
            end_socket(&mut self.socket);
            return Err(error);
        }
        self.info.rf_center_hz = hz;
        Ok(RetuneOutcome {
            info: self.info,
            provenance: self.centre_provenance(),
            discarded_samples: self.discarded,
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
        loop {
            if self.end.is_some() && cancel.is_cancelled() {
                return Ok(ReadOutcome::End);
            }
            if let Some(block) = self.take_block()? {
                return Ok(ReadOutcome::Block(block));
            }
            if let Some(frame) = self.after_gap.take() {
                self.next_index = 0;
                self.info.start_utc = frame.start_utc;
                self.ready = frame.samples;
                return Ok(ReadOutcome::Gap {
                    kind: GapKind::Discontinuity,
                    missing_samples: frame.missing,
                });
            }
            if self.stream_ended()? || cancel.is_cancelled() {
                return Ok(ReadOutcome::End);
            }
            let end = match self.poll(cancel, None) {
                Ok(Incoming::Cancel) => return Ok(ReadOutcome::End),
                Ok(Incoming::Closed) => Ok(()),
                Ok(Incoming::Message(message)) => {
                    match self.ingest(message, cancel, Instant::now() + WRITE_BUDGET) {
                        Ok(()) => continue,
                        Err(error) if peer_down(&error) => Ok(()),
                        Err(error) if error.is::<Cancelled>() => return Ok(ReadOutcome::End),
                        Err(error) => Err(error),
                    }
                }
                Err(error) if peer_down(&error) => Ok(()),
                Err(error) if error.is::<Cancelled>() => return Ok(ReadOutcome::End),
                Err(error) => Err(error),
            };
            // Only points scheduled from earlier valid frames are outstanding.
            // A later clock or frequency error cannot change their timestamps.
            self.end = Some(end);
            self.ready = self.clock.resampler.finish();
        }
    }
}

fn dial(
    url: &str,
    cancel: &Cancel,
    deadline: Instant,
    tls: Option<Arc<rustls::ClientConfig>>,
) -> Result<Socket> {
    let request = url.into_client_request().map_err(|_| ADDRESS_ERROR)?;
    let uri = request.uri();
    let host = uri.host().ok_or(ADDRESS_ERROR)?.trim_matches(['[', ']']);
    let secure = uri.scheme_str() == Some("wss");
    let port = uri.port_u16().unwrap_or(if secure { 443 } else { 80 });
    let tcp = tcp::connect((host.to_owned(), port), cancel, deadline)?;
    check_budget(cancel, deadline)?;
    tcp.set_nodelay(true)?;
    // SO_RCVTIMEO / SO_SNDTIMEO can leave a Windows socket indeterminate.
    tcp.set_nonblocking(true)?;
    let stream = if secure {
        let config = match tls {
            Some(config) => config,
            None => {
                let mut roots = rustls::RootCertStore::empty();
                roots.add_parsable_certificates(rustls_native_certs::load_native_certs().certs);
                if roots.is_empty() {
                    return Err(TLS_ERROR.into());
                }
                Arc::new(client_tls_config(roots))
            }
        };
        let name =
            rustls::pki_types::ServerName::try_from(host.to_owned()).map_err(|_| ADDRESS_ERROR)?;
        let mut tls = rustls::StreamOwned::new(rustls::ClientConnection::new(config, name)?, tcp);
        while tls.conn.is_handshaking() {
            check_budget(cancel, deadline)?;
            match tls.conn.complete_io(&mut tls.sock) {
                Ok(_) => {}
                Err(error) if error.kind() == ErrorKind::WouldBlock => thread::sleep(POLL_WAIT),
                // Certificate errors may name both the requested host and the peer.
                Err(error) if error.kind() == ErrorKind::InvalidData => {
                    return Err(TLS_ERROR.into());
                }
                Err(error) => return Err(error.into()),
            }
        }
        MaybeTlsStream::Rustls(tls)
    } else {
        MaybeTlsStream::Plain(tcp)
    };
    let limits = WebSocketConfig::default()
        .max_frame_size(Some(MAX_MESSAGE_BYTES))
        .max_message_size(Some(MAX_MESSAGE_BYTES));
    // Handshake on this socket only. The convenience connect API follows redirects.
    let mut upgrade = client_with_config(request, stream, Some(limits));
    loop {
        check_budget(cancel, deadline)?;
        match upgrade {
            Ok((socket, _)) => return Ok(socket),
            Err(HandshakeError::Interrupted(pending)) => {
                thread::sleep(POLL_WAIT);
                upgrade = pending.handshake();
            }
            Err(HandshakeError::Failure(tungstenite::Error::Http(response)))
                if response.status().is_redirection() =>
            {
                return Err(REDIRECT.into());
            }
            Err(HandshakeError::Failure(error)) => return Err(error.into()),
        }
    }
}

fn client_tls_config(roots: rustls::RootCertStore) -> rustls::ClientConfig {
    rustls::ClientConfig::builder()
        .with_root_certificates(roots)
        .with_no_client_auth()
}

fn send_text(socket: &mut Socket, text: &str, cancel: &Cancel, deadline: Instant) -> Result<()> {
    write_message(socket, Message::text(text), cancel, deadline)
}

fn write_message(
    socket: &mut Socket,
    message: Message,
    cancel: &Cancel,
    deadline: Instant,
) -> Result<()> {
    let deadline = deadline.min(Instant::now() + WRITE_BUDGET);
    check_budget(cancel, deadline)?;
    if let Err(error) = socket.write(message)
        && !waiting(&error)
    {
        return socket_error(error);
    }
    loop {
        match socket.flush() {
            Ok(()) => return Ok(()),
            Err(error) if waiting(&error) => {
                if cancel.is_cancelled() {
                    return Err(Cancelled.into());
                }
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
        DISCONNECTED.into()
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

const ADDRESS_ERROR: &str =
    "Couldn't read that receiver address. Try host:8073 or http://host:8073.";

/// Bare receivers use Kiwi's port. Explicit schemes retain browser port defaults.
pub fn receiver_url(raw: &str) -> Result<String> {
    let raw = raw.trim().split('#').next().unwrap_or_default();
    let (address, query) = raw.split_once('?').unwrap_or((raw, ""));
    if query
        .split('&')
        .any(|part| part.split('=').next() == Some("camp"))
    {
        return Err("Camp mode is unsupported. Open the regular receiver address.".into());
    }
    let (scheme, rest, bare) = match address.split_once("://") {
        Some((scheme, rest)) => match scheme.to_ascii_lowercase().as_str() {
            "http" | "ws" => ("ws", rest, false),
            "https" | "wss" => ("wss", rest, false),
            _ => return Err(ADDRESS_ERROR.into()),
        },
        None => ("ws", address, true),
    };
    let (host, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
    let authority: tungstenite::http::uri::Authority = host.parse().map_err(|_| ADDRESS_ERROR)?;
    let name = authority.host();
    let valid = if name.starts_with('[') {
        name.trim_matches(['[', ']'])
            .parse::<std::net::Ipv6Addr>()
            .is_ok()
    } else {
        name.trim_end_matches('.').split('.').all(|part| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        })
    };
    if !valid
        || host.contains('@')
        || (host != name && authority.port_u16().is_none_or(|port| port == 0))
    {
        return Err(ADDRESS_ERROR.into());
    }
    if path.split('/').any(|part| part == "wb") {
        return Err("Wideband mode is unsupported. Use the regular receiver address.".into());
    }
    let port = if bare && host == name { ":8073" } else { "" };
    let url = format!("{scheme}://{host}{port}{}", path.trim_end_matches('/'));
    url.as_str()
        .into_client_request()
        .map_err(|_| ADDRESS_ERROR)?;
    Ok(url)
}

pub fn prepare_url(raw: &str) -> Result<String> {
    let url = receiver_url(raw)?;
    if url.ends_with("/SND") {
        return Ok(url);
    }
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis() as u64;
    let previous = NEXT
        .try_update(
            std::sync::atomic::Ordering::Relaxed,
            std::sync::atomic::Ordering::Relaxed,
            |old| Some(now.max(old + 1)),
        )
        .unwrap();
    let id = now.max(previous + 1);
    Ok(format!("{url}/{id}/SND"))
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
            Err("Invalid receiver password. Check for spaces or control characters.".into())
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
        return Err("Invalid station callsign. Check your station settings.".into());
    }
    Ok(format!("SET ident_user={callsign}"))
}

fn tune_line(dial_hz: i64, low_cut_hz: i32, high_cut_hz: i32) -> Result<String> {
    if !(1..=HF_MAX_HZ).contains(&dial_hz) {
        return Err(DIAL_ERROR.into());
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

fn rates(text: &str) -> std::result::Result<(Option<u32>, Option<f64>), CaptureInvalidated> {
    let mut audio = None;
    let mut sample = None;
    for (key, value) in pairs(text) {
        if key == "audio_rate" {
            let rate = value
                .parse()
                .map_err(|_| CaptureInvalidated::new(RATE_ERROR))?;
            if audio.replace(rate).is_some_and(|old| old != rate) {
                return Err(CaptureInvalidated::new(RATE_ERROR));
            }
        } else if key == "sample_rate" {
            let rate = value
                .parse()
                .map_err(|_| CaptureInvalidated::new(RATE_ERROR))?;
            if sample.replace(rate).is_some_and(|old| old != rate) {
                return Err(CaptureInvalidated::new(RATE_ERROR));
            }
        }
    }
    Ok((audio, sample))
}

fn kick_from(text: &str) -> Option<KiwiKick> {
    // These refusals occupy the whole MSG body. Only text frames can still have the tag.
    let body = text.strip_prefix("MSG ").unwrap_or(text).trim();
    match body {
        "exclusive_use" => return Some(KiwiKick::TooBusy(body.into())),
        "wb_only" => return Some(KiwiKick::Down(body.into())),
        "password_timeout" => return Some(KiwiKick::Badp(body.into())),
        _ => {}
    }
    let pairs: Vec<_> = pairs(body).collect();
    // These messages override retryable notices and may contain the client's
    // address or a private note from the operator. Keep only the reason.
    for (key, _) in &pairs {
        match *key {
            "ip_limit" => return Some(KiwiKick::IpLimit),
            "kiwi_kick" => return Some(KiwiKick::OperatorKick),
            _ => {}
        }
    }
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
    if let Some(value) = value("badp").filter(|value| value.parse::<u32>() != Ok(0)) {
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
        return Err(FRAME_ERROR.into());
    }
    let flags = bytes[3];
    if flags & 0x10 != 0 {
        return Err("Compressed IQ is unsupported. Choose a regular KiwiSDR channel.".into());
    }
    if flags & 0x08 == 0 {
        return Err("Expected IQ samples. Choose a regular KiwiSDR channel.".into());
    }
    let seq = u32::from_le_bytes(bytes[4..8].try_into().map_err(|_| FRAME_ERROR)?);
    let body = &bytes[20..];
    if !body.len().is_multiple_of(4) {
        return Err(FRAME_ERROR.into());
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
            return Err("Invalid IQ sample. Reconnect to the receiver.".into());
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
#[path = "../../../test-support/analytic.rs"]
mod analytic;

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{ErrorKind, Read, Write},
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
            return Err("unexpected auth command".into());
        }
        let got_ident = read_text(socket)?;
        if got_ident != ident {
            return Err(format!("ident bytes {got_ident:?}"));
        }
        send_msg(socket, "badp=0")?;
        send_msg(socket, "audio_rate=12000")?;
        send_msg(socket, "sample_rate=12001.188000")?;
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
        serve_with_timeout(Duration::from_secs(2), script)
    }

    fn serve_with_timeout(
        connect_timeout: Duration,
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
                        if started.elapsed() > connect_timeout {
                            return Err("client did not connect to 127.0.0.1".into());
                        }
                        thread::sleep(Duration::from_millis(10));
                    }
                    Err(error) => return Err(error.to_string()),
                }
            };
            seen.fetch_add(1, Ordering::SeqCst);
            tcp.set_nodelay(true).map_err(|error| error.to_string())?;
            // BSD-derived systems (macOS) hand an accepted socket the listener's
            // non-blocking mode and Linux does not. The handshake below needs a
            // blocking socket, or it gives up whenever the request has not
            // arrived yet; only the script runs non-blocking, and sets it itself.
            tcp.set_nonblocking(false)
                .map_err(|error| error.to_string())?;
            tcp.set_read_timeout(Some(Duration::from_secs(2)))
                .map_err(|error| error.to_string())?;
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

    #[test]
    #[ignore = "requires the packaged desktop app, jt9 and ft8sim"]
    fn packaged_kiwi_ft8() {
        use std::{env, fs, path::PathBuf, process::Command};

        let app = env::var_os("TDIGI_TEST_APP").unwrap();
        let decoder = PathBuf::from(env::var_os("TDIGI_JT9_EXE").unwrap())
            .canonicalize()
            .unwrap();
        let simulator = PathBuf::from(env::var_os("TDIGI_FT8SIM").unwrap());
        let work = tempfile::tempdir().unwrap();
        let report = work.path().join("report.json");
        let message = "CQ K1ABC FN42";
        let slot = analytic::analytic_audio(&simulator, &work.path().join("ft8"), message, "1200");
        let iq: Vec<_> = slot
            .iter()
            .enumerate()
            .map(|(n, z)| {
                let z =
                    *z * Complex32::from_polar(1., -std::f32::consts::TAU * 0.375 * (n % 8) as f32);
                ((z.re * 16000.) as i16, (z.im * 16000.) as i16)
            })
            .collect();
        let done = report.clone();
        let mock = serve_with_timeout(Duration::from_secs(30), move |socket| {
            expect_handshake(socket, "SET auth t=kiwi p=", "SET ident_user=", "14078.500")?;
            eprintln!("Kiwi IQ handshake completed");
            // Kiwi timestamps the end of the first frame on arrival. Repeat the
            // fixture on UTC slot boundaries so even a partial first slot is safe.
            let phase = (OffsetDateTime::now_utc().unix_timestamp_nanos() % 15_000_000_000 * 12000
                / 1_000_000_000) as usize;
            let mut samples = iq
                .iter()
                .copied()
                .cycle()
                .skip((phase + iq.len() - 512) % iq.len());
            for seq in 1..=1100 {
                if done.exists() {
                    return Ok(());
                }
                let block: Vec<_> = samples.by_ref().take(512).collect();
                let flags = if seq == 1 { 0x8c } else { 0x88 };
                if let Err(error) = push(socket, Message::binary(snd(flags, seq, &block))) {
                    // The receiver can close between the report check and this write.
                    if done.exists() {
                        return Ok(());
                    }
                    return Err(format!("Kiwi frame {seq} before report: {error}"));
                }
                thread::sleep(Duration::from_millis(20));
            }
            Err("no desktop decode after two complete FT8 slots".into())
        });
        let mut child = Command::new(app)
            .arg("--smoke-report")
            .arg(&report)
            .arg("--smoke-kiwi-port")
            .arg(mock.port.to_string())
            .spawn()
            .unwrap();
        let start = Instant::now();
        let status = loop {
            if let Some(status) = child.try_wait().unwrap() {
                break status;
            }
            // The hosted macOS runner needed 47 s for one FT8 decode with a single
            // slice; FT8 + FT4 (+ JS8) on one Kiwi stream needs more headroom there.
            if start.elapsed() > Duration::from_secs(150)
                || (mock.thread.is_finished() && !report.exists())
            {
                eprintln!(
                    "Stopping desktop after {:?}, report present: {}, mock finished: {}",
                    start.elapsed(),
                    report.exists(),
                    mock.thread.is_finished()
                );
                let _ = child.kill();
                break child.wait().unwrap();
            }
            thread::sleep(Duration::from_millis(50));
        };
        assert_eq!(finish(mock), 1);
        assert!(status.success(), "{status}");
        let data: serde_json::Value = serde_json::from_slice(&fs::read(report).unwrap()).unwrap();
        let effective = &data["state"]["effective"];
        assert_eq!(effective["source"], "webSdr");
        assert_eq!(effective["decoderPath"], decoder.to_str().unwrap());
        assert!(
            data["rows"]
                .as_array()
                .unwrap()
                .iter()
                .any(|row| row["cells"][7] == message),
            "missing FT8 message in the webview: {}",
            data["rows"]
        );
        assert!(
            data["records"]
                .as_array()
                .unwrap()
                .iter()
                .any(|r| r["provenance"] == "live"
                    && r["message"] == message
                    && r["dialHz"] == 14_074_000),
            "unexpected records: {}",
            data["records"]
        );
    }

    fn config(port: u16) -> KiwiIqConfig {
        KiwiIqConfig {
            url: format!("ws://127.0.0.1:{port}/1/SND"),
            password: None,
            callsign: "N0CALL".into(),
            dial_hz: 14_074_000,
            low_cut_hz: -5000,
            high_cut_hz: 5000,
            opted_in: true,
        }
    }

    #[test]
    fn browser_addresses_keep_the_proxy_and_drop_browser_controls() {
        for (address, expected) in [
            (
                " http://sdr.autreradioautreculture.com:8073/ ",
                "ws://sdr.autreradioautreculture.com:8073",
            ),
            (
                "sdr.autreradioautreculture.com:8073",
                "ws://sdr.autreradioautreculture.com:8073",
            ),
            ("https://host/", "wss://host"),
            ("host", "ws://host:8073"),
            ("http://host:8073/?f=14074usb", "ws://host:8073"),
            (
                "wss://host:443/kiwi/a/?f=14074usb#x",
                "wss://host:443/kiwi/a",
            ),
            ("host/proxy/", "ws://host:8073/proxy"),
            ("[::1]:8073", "ws://[::1]:8073"),
            ("[::1]", "ws://[::1]:8073"),
            ("ws://host", "ws://host"),
            ("HTTP://host/", "ws://host"),
        ] {
            assert_eq!(receiver_url(address).unwrap(), expected);
            let url = prepare_url(address).unwrap();
            let token = url
                .strip_prefix(expected)
                .unwrap()
                .strip_prefix('/')
                .unwrap()
                .strip_suffix("/SND")
                .unwrap();
            assert!(token.parse::<u128>().is_ok());
        }
        for invalid in [
            "",
            "http://",
            "not an address",
            "ftp://host",
            "http:///path",
            "@host",
            "user:pw@host",
            "host:65536",
            "[junk]:80",
            "host/wb/?x=1",
            "host?f=1&camp=1",
        ] {
            assert!(receiver_url(invalid).is_err(), "{invalid}");
        }
    }

    #[test]
    fn negotiated_kiwi_preset_replans_before_decoding_and_keeps_mode_exclusions() {
        use crate::{config, decoder::Mode};

        let mock = serve(|socket| {
            expect_handshake(
                socket,
                "SET auth t=kiwi p=",
                "SET ident_user=N0CALL",
                "10136.550",
            )?;
            push(socket, Message::binary(snd(0x8c, 1, &[(10, -10); 128])))?;
            assert_eq!(
                read_text(socket)?,
                "SET mod=iq low_cut=-5000 high_cut=5000 freq=10139.550"
            );
            push(socket, Message::binary(snd(0x88, 2, &[(20, -20); 128])))?;
            push(socket, Message::binary(snd(0x8c, 3, &[(30, -30); 128])))?;
            Ok(())
        });
        let document = serde_json::json!({
            "version": 1, "swl": true, "station": {"iaru_region": 3},
            "source": {"type": "web_sdr", "url": config(mock.port).url, "rate": 24_000,
                       "freq_hz": 10_136_000, "callsign": "N0CALL", "opted_in": true},
            "receive_plan": {"kind": "kiwi", "meters": 30, "focus": "FT8"},
            "working_frequencies": [{"region": 3, "meters": 30, "mode": "FT4",
                                      "dial_hz": 10_140_100, "enabled": true}],
            "decode": {"hidden_modes": ["JS8Call"]}
        });
        let mut plan = config::parse_config(&document.to_string()).unwrap();
        let cancel = Cancel::new();
        let mut source = config::open_source(plan.source.clone(), &cancel).unwrap();
        plan.retain_modes(|mode| mode != Mode::Ft8).unwrap();
        assert!(
            plan.apply_kiwi_rate(&mut *source, std::path::Path::new("jt9"), &cancel)
                .unwrap()
        );
        assert_eq!(plan.source.rate_and_center(), (12_000, 10_139_550));
        assert_eq!(plan.slices.len(), 1);
        let slice = &plan.slices[0];
        assert_eq!(slice.mode, Mode::Ft4);
        assert_eq!(source.info().rf_center_hz + slice.offset_hz, 10_140_100);
        config::validate(&plan, true).unwrap();
        let first = source.read_block(&cancel).unwrap().unwrap();
        assert_eq!(first.first_index, 0);
        assert!(near(first.samples[0], 30, -30));
        drop(source);
        assert_eq!(finish(mock), 1);
    }

    #[test]
    fn negotiated_kiwi_preset_keeps_both_receivers_on_their_own_dials() {
        use crate::{
            config::parse_config,
            decoder::{Depth, Mode},
            session::{SessionEvent, SlicePhase},
            source::multi_kiwi::{ConnectionPhase, MultiKiwiEvent, MultiKiwiSource},
        };

        let main = serve(|socket| {
            expect_handshake(
                socket,
                "SET auth t=kiwi p=",
                "SET ident_user=N0CALL",
                "3574.000",
            )?;
            push(socket, Message::binary(snd(0x8c, 1, &[(10, 0); 512])))?;
            assert_eq!(
                read_text(socket)?,
                "SET mod=iq low_cut=-5000 high_cut=5000 freq=3572.000"
            );
            push(socket, Message::binary(snd(0x8c, 2, &[(20, 0); 512])))
        });
        let cw = serve(|socket| {
            expect_handshake(
                socket,
                "SET auth t=kiwi p=",
                "SET ident_user=N0CALL",
                "3559.300",
            )?;
            push(socket, Message::binary(snd(0x8c, 1, &[(30, 0); 512])))
        });
        let extra = |mode: &str| {
            serde_json::json!({
                "url": config(cw.port).url, "center_hz": 3_559_300,
                "slices": [{"name":"extra","mode":mode,"offset_hz":0,"decoder":mode.to_lowercase()}]
            })
        };
        let document = serde_json::json!({
            "version": 1, "swl": true, "station": {"iaru_region": 3},
            "source": {"type": "web_sdr", "url": config(main.port).url, "rate": 24_000,
                       "freq_hz": 3_574_000, "callsign": "N0CALL", "opted_in": true,
                       "allow_shared_receiver": true, "extra_slices": [extra("RTTY"), extra("CW")]},
            "receive_plan": {"kind": "kiwi", "meters": 80, "focus": "FT8"},
            "decode": {"hidden_modes": ["JS8Call"]}
        });
        let mut runtime = parse_config(&document.to_string()).unwrap();
        runtime.retain_modes(|mode| mode != Mode::Rtty).unwrap();
        let receivers = MultiKiwiSource::from_runtime(&runtime).unwrap();
        let cancel = Cancel::new();
        let mut live = std::collections::BTreeMap::new();
        let mut confirmed = std::collections::BTreeMap::new();
        let result = receivers.run(
            &cancel,
            7,
            &std::env::current_exe().unwrap(),
            Depth::Normal,
            |event| match event {
                MultiKiwiEvent::Session(event) => {
                    if let SessionEvent::SliceState(state) = *event
                        && state.phase == SlicePhase::Capturing
                    {
                        live.insert(state.slice, (state.dial_hz, state.offset_hz));
                        if live.len() == 3 {
                            cancel.cancel();
                        }
                    }
                }
                MultiKiwiEvent::Status(s) if s.phase == ConnectionPhase::Connected => {
                    for slice in s.negotiated_slices {
                        confirmed.insert(
                            slice.name,
                            (s.center_hz + slice.offset_hz, Some(slice.offset_hz)),
                        );
                    }
                }
                MultiKiwiEvent::Status(s)
                    if matches!(s.phase, ConnectionPhase::Dropped | ConnectionPhase::TooBusy) =>
                {
                    cancel.cancel()
                }
                _ => {}
            },
        );
        assert_eq!(finish(main), 1);
        assert_eq!(finish(cw), 1);
        result.unwrap();
        assert_eq!(confirmed, live);
        assert_eq!(
            live,
            std::collections::BTreeMap::from([
                ("kiwi1-ft8".into(), (3_573_000, Some(1_000))),
                ("kiwi1-ft4".into(), (3_568_000, Some(-4_000))),
                ("kiwi2-cw".into(), (3_559_300, Some(0))),
            ])
        );
    }

    #[test]
    fn negotiated_kiwi_preset_keeps_confirmed_iq_when_no_new_slice_can_use_wider_bandwidth() {
        use crate::{config, decoder::Mode};

        for (cut, wire) in [(4500, 4500), (5000, 8712)] {
            let mock = serve(move |socket| {
                read_text(socket)?;
                read_text(socket)?;
                send_msg(socket, "badp=0 audio_rate=20250 sample_rate=20250")?;
                assert_eq!(read_text(socket)?, "SET AR OK in=20250 out=48000");
                assert_eq!(
                    read_text(socket)?,
                    format!("SET mod=iq low_cut=-{wire} high_cut={wire} freq=14077.000")
                );
                for _ in 0..5 {
                    read_text(socket)?;
                }
                push(socket, Message::binary(snd(0x8c, 1, &[(10, 20); 512])))?;
                push(socket, Message::binary(snd(0x8c, 2, &[(30, 40); 512])))
            });
            let document = serde_json::json!({
                "version": 1, "swl": true, "station": {"iaru_region": 3},
                "source": {"type": "web_sdr", "url": config(mock.port).url, "rate": 12_000,
                           "freq_hz": 14_074_000, "callsign": "N0CALL", "opted_in": true,
                           "low_cut_hz": -cut, "high_cut_hz": cut},
                "receive_plan": {"kind": "kiwi", "meters": 20, "focus": "FT8"},
                "working_frequencies": [{"region": 3, "meters": 20, "mode": "FT4",
                                          "dial_hz": 14_087_000, "enabled": true}],
                "decode": {"hidden_modes": ["JS8Call"]}
            });
            let mut plan = config::parse_config(&document.to_string()).unwrap();
            plan.retain_modes(|mode| mode != Mode::Ft4).unwrap();
            let cancel = Cancel::new();
            let mut source = config::open_source(plan.source.clone(), &cancel).unwrap();
            let replanned = plan
                .apply_kiwi_rate(&mut *source, std::path::Path::new("jt9"), &cancel)
                .unwrap();
            assert_eq!(replanned, cut == 5000);
            assert_eq!(source.info().rate_hz, 20_250);
            assert_eq!(source.info().rf_center_hz, 14_077_000);
            assert_eq!(plan.slices.len(), 1);
            assert_eq!(plan.slices[0].offset_hz, -3_000);
            let first = source.read_block(&cancel).unwrap().unwrap();
            assert!(near(first.samples[0], 10, 20));
            drop(source);
            assert_eq!(finish(mock), 1);
        }
    }

    #[test]
    fn negotiated_rate_and_offset_apply_to_initial_and_subsequent_tunes() {
        let mock = serve(|socket| {
            read_text(socket)?;
            read_text(socket)?;
            send_msg(
                socket,
                "freq_offset=1000.250 sample_rate=20249.99 audio_rate=20250",
            )?;
            assert_eq!(read_text(socket)?, "SET AR OK in=20250 out=48000");
            assert_eq!(
                read_text(socket)?,
                "SET mod=iq low_cut=-8712 high_cut=8712 freq=13073.750"
            );
            for _ in 0..5 {
                read_text(socket)?;
            }
            push(socket, Message::binary(snd(0x8c, 1, &[(10, 20); 512])))?;
            assert_eq!(
                read_text(socket)?,
                "SET mod=iq low_cut=-8712 high_cut=8712 freq=6073.750"
            );
            push(socket, Message::binary(snd(0x8c, 2, &[(10, 20); 512])))?;
            Ok(())
        });
        let cancel = Cancel::new();
        let mut source = KiwiIqSource::connect(config(mock.port), &cancel).unwrap();
        assert_eq!(source.info().rate_hz, 20250);
        assert_eq!(source.info().rf_center_hz, 14_074_000);
        assert_eq!(
            source
                .set_rx_center(7_074_000, &cancel)
                .unwrap()
                .info
                .rf_center_hz,
            7_074_000
        );
        drop(source);
        assert_eq!(finish(mock), 1);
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
        assert!(prepare_url("http://127.0.0.1:9").is_ok());
        assert!(prepare_url("ws://127.0.0.1:9/wb/1/SND").is_err());
        assert!(prepare_url("ws://127.0.0.1:9/1/SND?camp=1").is_err());
        for port in ["", "0", "65536", "http"] {
            assert!(prepare_url(&format!("ws://example.com:{port}/1/SND")).is_err());
        }
        assert_eq!(
            prepare_url("wss://[::1]:8073/1/SND").unwrap(),
            "wss://[::1]:8073/1/SND"
        );
        assert!(prepare_url("ws://[::1]/1/SND").is_ok());
    }

    #[test]
    fn websdr_refuses_an_input_clock_too_narrow_for_the_usable_band() {
        for messages in [
            &["audio_rate=12000 sample_rate=6000"][..],
            &["sample_rate=6000", "audio_rate=12000"],
            &["audio_rate=12000 sample_rate=10799.99"],
            &["audio_rate=20250 sample_rate=18223.99"],
            &["audio_rate=24000 sample_rate=12000"],
        ] {
            let mock = serve(move |socket| {
                read_text(socket)?;
                read_text(socket)?;
                for message in messages {
                    send_msg(socket, message)?;
                }
                let deadline = Instant::now() + Duration::from_secs(2);
                loop {
                    match socket.read() {
                        Ok(Message::Close(_)) => return Ok(()),
                        Err(error) if peer_closed(&error) => return Ok(()),
                        Err(error) if mock_waiting(&error) && Instant::now() < deadline => {
                            thread::sleep(POLL_WAIT);
                        }
                        Err(error) => return Err(error.to_string()),
                        Ok(frame) => return Err(format!("unexpected command: {frame:?}")),
                    }
                }
            });
            let Err(error) = KiwiIqSource::connect(config(mock.port), &Cancel::new()) else {
                panic!("accepted {messages:?}");
            };
            assert_eq!(error.to_string(), RATE_ERROR, "{messages:?}");
            assert_eq!(finish(mock), 1);
        }
    }

    #[test]
    fn websdr_keeps_the_full_usable_band_at_the_clock_boundary() {
        let mock = serve(|socket| {
            read_text(socket)?;
            read_text(socket)?;
            send_msg(socket, "sample_rate=10800 audio_rate=12000")?;
            for _ in 0..7 {
                read_text(socket)?;
            }
            let ramp: Vec<_> = (0..=9).map(|i| (100 * i, 0)).collect();
            push(socket, Message::binary(snd(0x8c, 1, &ramp)))?;
            send_msg(socket, "sample_rate=6000")
        });
        let cancel = Cancel::new();
        let mut source = KiwiIqSource::connect(config(mock.port), &cancel).unwrap();
        let block = source.read_block(&cancel).unwrap().unwrap();
        assert_eq!(block.first_index, 0);
        assert_eq!(block.samples.len(), 11);
        for (n, sample) in block.samples.iter().enumerate() {
            assert!((sample.re * 32768.0 - 90.0 * n as f32).abs() < 0.001);
            assert_eq!(sample.im, 0.0);
        }
        assert_eq!(
            source.read_next(&cancel).unwrap_err().to_string(),
            RATE_ERROR
        );
        drop(source);
        assert_eq!(finish(mock), 1);
    }

    fn assert_clock_epochs(mock: Mock, epochs: [(u64, i16, i16); 2], missing: Option<u64>) {
        let cancel = Cancel::default();
        let mut source = KiwiIqSource::connect(config(mock.port), &cancel).unwrap();
        source.set_interactive(true);
        source.info.start_utc = OffsetDateTime::UNIX_EPOCH;
        for (epoch, (length, i, q)) in epochs.into_iter().enumerate() {
            let start = source.info().start_utc;
            let mut count = 0;
            while count < length {
                let block = source.read_block(&cancel).unwrap().unwrap();
                assert_eq!(block.first_index, count);
                assert!((1..=96).contains(&block.samples.len()));
                assert!(block.samples.iter().all(|&sample| near(sample, i, q)));
                assert_eq!(source.info().start_utc, start);
                count += block.samples.len() as u64;
            }
            assert_eq!(count, length);
            if epoch == 0 {
                assert!(matches!(
                    source.read_next(&cancel).unwrap(),
                    ReadOutcome::Gap {
                        kind: GapKind::Discontinuity,
                        missing_samples,
                    } if missing_samples == missing
                ));
                assert_ne!(source.info().start_utc, start);
            }
        }
        for _ in 0..2 {
            assert!(matches!(
                source.read_next(&cancel).unwrap(),
                ReadOutcome::End
            ));
        }
        drop(source);
        assert_eq!(finish(mock), 1);
    }

    #[test]
    fn websdr_clock_emits_each_tail_before_the_gap_or_disconnect() {
        let mock = serve(|socket| {
            expect_handshake(
                socket,
                "SET auth t=kiwi p=",
                "SET ident_user=N0CALL",
                "14074.000",
            )?;
            send_msg(socket, "sample_rate=12300")?;
            push(
                socket,
                Message::binary(snd(0x8c, 1, &[(16000, -8000); 410])),
            )?;
            push(socket, Message::binary(snd(0x88, 3, &[(-4000, 2000); 410])))?;
            push(socket, Message::Close(None))
        });
        assert_clock_epochs(mock, [(400, 16000, -8000), (400, -4000, 2000)], Some(400));
    }

    #[test]
    fn websdr_clock_drains_the_old_rate_across_wrap_replay_and_a_gap() {
        let mock = serve(|socket| {
            expect_handshake(
                socket,
                "SET auth t=kiwi p=",
                "SET ident_user=N0CALL",
                "14074.000",
            )?;
            send_msg(socket, "sample_rate=10800")?;
            push(
                socket,
                Message::binary(snd(0x8c, u32::MAX, &[(5000, -9000); 512])),
            )?;
            send_msg(socket, "sample_rate=12300")?;
            push(
                socket,
                Message::binary(snd(0x8c, u32::MAX, &[(42, 42); 512])),
            )?;
            push(socket, Message::binary(snd(0x88, 0, &[])))?;
            push(socket, Message::binary(snd(0x88, 1, &[(-9000, 5000); 512])))?;
            push(socket, Message::Close(None))
        });
        // Both frames span 511 wire intervals. The old clock still governs
        // the two reads of the first frame's tail after the rate update.
        assert_clock_epochs(mock, [(568, 5000, -9000), (499, -9000, 5000)], None);
    }

    #[test]
    fn websdr_clock_keeps_valid_samples_before_terminal_errors() {
        for notice in ["down=1", "sample_rate=NaN", "freq_offset=0.001", "SND"] {
            let mock = serve(move |socket| {
                expect_handshake(
                    socket,
                    "SET auth t=kiwi p=",
                    "SET ident_user=N0CALL",
                    "14074.000",
                )?;
                push(socket, Message::binary(snd(0x8c, 1, &[(100, -100); 512])))?;
                if notice == "SND" {
                    push(socket, Message::binary(b"SND".to_vec()))
                } else {
                    send_msg(socket, notice)
                }
            });
            let cancel = Cancel::default();
            let mut source = KiwiIqSource::connect(config(mock.port), &cancel).unwrap();
            let mut count = 0;
            let error = loop {
                match source.read_next(&cancel) {
                    Ok(ReadOutcome::Block(block)) => {
                        assert_eq!(block.first_index, count);
                        assert!(block.samples.iter().all(|&sample| near(sample, 100, -100)));
                        count += block.samples.len() as u64;
                    }
                    Err(error) => break error,
                    other => panic!("expected IQ then an error, got {other:?}"),
                }
            };
            assert_eq!(count, 511);
            match notice {
                "down=1" => {
                    assert!(matches!(
                        error.downcast_ref::<KiwiKick>(),
                        Some(KiwiKick::Down(_))
                    ));
                    assert!(source.read_next(&cancel).unwrap_err().is::<KiwiKick>());
                }
                "SND" => assert_eq!(error.to_string(), FRAME_ERROR),
                "sample_rate=NaN" => assert!(error.to_string().contains("rate")),
                _ => assert!(error.to_string().contains("offset")),
            }
            drop(source);
            assert_eq!(finish(mock), 1);
        }
    }

    #[test]
    fn websdr_clock_cancellation_does_not_drain_the_filter() {
        let mock = serve(|socket| {
            expect_handshake(
                socket,
                "SET auth t=kiwi p=",
                "SET ident_user=N0CALL",
                "14074.000",
            )?;
            push(socket, Message::binary(snd(0x8c, 1, &[(33, 77); 512])))
        });
        let cancel = Cancel::default();
        let mut source = KiwiIqSource::connect(config(mock.port), &cancel).unwrap();
        let first = source.read_block(&cancel).unwrap().unwrap();
        assert!(first.samples.len() < 511);
        cancel.cancel();
        assert!(matches!(
            source.read_next(&cancel).unwrap(),
            ReadOutcome::End
        ));
        assert!(
            source
                .set_rx_center(7_074_000, &cancel)
                .unwrap_err()
                .is::<Cancelled>()
        );
        drop(source);
        assert_eq!(finish(mock), 1);
    }

    #[test]
    fn websdr_clock_retune_cannot_hide_a_pending_frame_error() {
        for (clock, threshold) in [(12001.188, 511), (10800.0, 512)] {
            let mock = serve(move |socket| {
                expect_handshake(
                    socket,
                    "SET auth t=kiwi p=",
                    "SET ident_user=N0CALL",
                    "14074.000",
                )?;
                send_msg(socket, &format!("sample_rate={clock}"))?;
                push(socket, Message::binary(snd(0x8c, 1, &[(33, 77); 512])))?;
                push(socket, Message::binary(b"SND".to_vec()))
            });
            let cancel = Cancel::default();
            let mut source = KiwiIqSource::connect(config(mock.port), &cancel).unwrap();
            source.set_interactive(true);
            let mut count = 0;
            while count < threshold {
                let block = source.read_block(&cancel).unwrap().unwrap();
                assert_eq!(block.first_index, count as u64);
                count += block.samples.len();
            }
            // At 10,800 Hz, the tail of the 568 samples spans two interactive
            // blocks. Retune between those two blocks.
            if threshold == 512 {
                assert!(count < 568);
                let stopped = Cancel::new();
                stopped.cancel();
                assert!(matches!(
                    source.read_next(&stopped).unwrap(),
                    ReadOutcome::End
                ));
            }
            let error = source.set_rx_center(14_080_000, &cancel).unwrap_err();
            assert_eq!(error.to_string(), FRAME_ERROR);
            assert!(matches!(
                source.read_next(&cancel).unwrap(),
                ReadOutcome::End
            ));
            drop(source);
            assert_eq!(finish(mock), 1);
        }
    }

    #[test]
    fn websdr_clock_retune_during_a_gap_tail_discards_both_sides() {
        let mock = serve(|socket| {
            expect_handshake(
                socket,
                "SET auth t=kiwi p=",
                "SET ident_user=N0CALL",
                "14074.000",
            )?;
            send_msg(socket, "sample_rate=10800")?;
            push(socket, Message::binary(snd(0x8c, 1, &[(5000, -9000); 512])))?;
            send_msg(socket, "sample_rate=12300")?;
            push(socket, Message::binary(snd(0x88, 3, &[(-9000, 5000); 410])))?;
            if !read_text(socket)?.ends_with("freq=7074.000") {
                return Err("unexpected tuning request".into());
            }
            push(socket, Message::binary(snd(0x8c, 4, &[(900, -600)])))?;
            push(socket, Message::Close(None))
        });
        let cancel = Cancel::new();
        let mut source = KiwiIqSource::connect(config(mock.port), &cancel).unwrap();
        source.set_interactive(true);
        let mut count = 0;
        while count < 512 {
            let block = source.read_block(&cancel).unwrap().unwrap();
            assert_eq!(block.first_index, count);
            assert!(block.samples.iter().all(|&s| near(s, 5000, -9000)));
            count += block.samples.len() as u64;
        }
        assert!(count < 568);
        let outcome = source.set_rx_center(7_074_000, &cancel).unwrap();
        // The old tail, the entire 400-sample frame following the gap and
        // one retained wire sample all belonged to the previous frequency.
        assert_eq!(count + outcome.discarded_samples, 568 + 400 + 1);
        let block = source.read_block(&cancel).unwrap().unwrap();
        assert_eq!(block.first_index, 0);
        assert_eq!(block.samples.len(), 1);
        assert!(near(block.samples[0], 900, -600));
        assert!(matches!(
            source.read_next(&cancel).unwrap(),
            ReadOutcome::End
        ));
        drop(source);
        assert_eq!(finish(mock), 1);
    }

    #[test]
    fn websdr_clock_retune_discards_only_pending_iq_and_the_overlap() {
        let mock = serve(|socket| {
            expect_handshake(
                socket,
                "SET auth t=kiwi p=",
                "SET ident_user=N0CALL",
                "14074.000",
            )?;
            send_msg(socket, "sample_rate=12300")?;
            push(
                socket,
                Message::binary(snd(0x8c, 1, &[(16000, -8000); 410])),
            )?;
            if !read_text(socket)?.ends_with("freq=7074.000") {
                return Err("unexpected tuning request".into());
            }
            push(socket, Message::binary(snd(0x8c, 2, &[(-4000, 2000); 410])))?;
            push(socket, Message::Close(None))
        });
        let cancel = Cancel::default();
        let mut source = KiwiIqSource::connect(config(mock.port), &cancel).unwrap();
        let first = source.read_block(&cancel).unwrap().unwrap();
        let outcome = source.set_rx_center(7_074_000, &cancel).unwrap();
        assert_eq!(first.samples.len() as u64 + outcome.discarded_samples, 401);
        let mut count = 0;
        while let Some(block) = source.read_block(&cancel).unwrap() {
            assert_eq!(block.first_index, count);
            assert!(block.samples.iter().all(|&s| near(s, -4000, 2000)));
            count += block.samples.len() as u64;
        }
        assert_eq!(count, 400);
        drop(source);
        assert_eq!(finish(mock), 1);
    }

    #[test]
    fn websdr_resamples_measured_clock_to_pipeline_rate() {
        let mock = serve(|socket| {
            expect_handshake(
                socket,
                "SET auth t=kiwi p=",
                "SET ident_user=N0CALL",
                "14074.000",
            )?;
            send_msg(socket, "sample_rate=12300")?;
            let ramp: Vec<_> = (0..82).map(|n| (100 * n, -100 * n)).collect();
            push(socket, Message::binary(snd(0x8c, 1, &ramp[..41])))?;
            push(socket, Message::binary(snd(0x88, 2, &ramp[41..])))?;
            push(socket, Message::binary(snd(0x88, 4, &ramp[..41])))?;
            push(socket, Message::binary(snd(0x88, 6, &ramp[..20])))
        });
        let cancel = Cancel::default();
        let mut source = KiwiIqSource::connect(config(mock.port), &cancel).unwrap();
        for frame in 0..2 {
            let block = source.read_block(&cancel).unwrap().unwrap();
            assert_eq!(block.first_index, 40 * frame);
            assert_eq!(block.samples.len(), 40);
            for (n, sample) in block.samples.iter().enumerate() {
                let expected = (40 * frame + n as u64) as f32 * 1.025 * 100.0 / 32768.0;
                assert!((sample.re - expected).abs() < 1e-6);
                assert!((sample.im + expected).abs() < 1e-6);
            }
        }
        assert!(matches!(
            source.read_next(&cancel).unwrap(),
            ReadOutcome::Gap {
                missing_samples: Some(40),
                ..
            }
        ));
        assert!(source.read_block(&cancel).unwrap().is_some());
        assert!(matches!(
            source.read_next(&cancel).unwrap(),
            ReadOutcome::Gap {
                missing_samples: None,
                ..
            }
        ));
        drop(source);
        assert_eq!(finish(mock), 1);
    }

    #[test]
    fn websdr_empty_snd_cannot_postpone_inactivity_timeout() {
        let mock = serve(|socket| {
            expect_handshake(
                socket,
                "SET auth t=kiwi p=",
                "SET ident_user=N0CALL",
                "14074.000",
            )?;
            push(socket, Message::binary(snd(0x8c, 1, &[(100, -100)])))
        });
        let cancel = Cancel::default();
        let mut source = KiwiIqSource::connect(config(mock.port), &cancel).unwrap();
        source.read_block(&cancel).unwrap().unwrap();
        let expired = source.last_iq - Duration::from_secs(21);
        source.last_iq = expired;
        for (flags, seq) in [(0x88, 2), (0x08, u32::MAX), (0x8c, 0)] {
            source.ingest_snd(&snd(flags, seq, &[])).unwrap();
        }
        for flags in [0x80, 0x98] {
            assert!(source.ingest_snd(&snd(flags, 1, &[])).is_err());
        }
        for seq in [1, 0, 1, u32::MAX, 1, 1 + (1 << 31)] {
            source.ingest_snd(&snd(0x8c, seq, &[(100, -100)])).unwrap();
        }
        assert_eq!(source.last_iq, expired);
        assert_eq!(
            source.read_next(&cancel).unwrap_err().to_string(),
            TIMEOUT_ERROR
        );
        drop(source);
        assert_eq!(finish(mock), 1);
    }

    #[test]
    fn websdr_duplicate_snd_preserves_the_stream_across_wrap_and_calibration() {
        let mock = serve(|socket| {
            expect_handshake(
                socket,
                "SET auth t=kiwi p=",
                "SET ident_user=N0CALL",
                "14074.000",
            )?;
            push(
                socket,
                Message::binary(snd(0x8c, u32::MAX, &[(100, -100); 8])),
            )?;
            push(socket, Message::binary(snd(0x88, u32::MAX, &[(800, -800)])))?;
            push(socket, Message::binary(snd(0x88, 0, &[(200, -200); 8])))?;
            // Neither half of a replayed pair may reset the clock or add a gap.
            for seq in [u32::MAX, 0] {
                push(socket, Message::binary(snd(0x8c, seq, &[(800, -800); 8])))?;
            }
            send_msg(socket, "sample_rate=12300")?;
            push(socket, Message::binary(snd(0x8c, 0, &[(800, -800); 8])))?;
            push(socket, Message::binary(snd(0x88, 2, &[(300, -300); 8])))
        });
        let cancel = Cancel::default();
        let mut source = KiwiIqSource::connect(config(mock.port), &cancel).unwrap();
        let first = source.read_block(&cancel).unwrap().unwrap();
        let origin = source.info().start_utc;
        let next = source.read_block(&cancel).unwrap().unwrap();
        assert_eq!(next.first_index, first.samples.len() as u64);
        assert_eq!(source.info().start_utc, origin);
        // The fractional input clock leaves the last sample of frame MAX
        // waiting for its neighbour in frame zero.
        let (boundary, rest) = next.samples.split_first().unwrap();
        assert!((100.0..101.0).contains(&(boundary.re * 32768.0)));
        assert_eq!(rest.len(), 7);
        assert!(rest.iter().all(|&sample| near(sample, 200, -200)));
        // The two accepted frames around the hole have different rates.
        assert!(matches!(
            source.read_next(&cancel).unwrap(),
            ReadOutcome::Gap {
                missing_samples: None,
                ..
            }
        ));
        let after_gap = source.read_block(&cancel).unwrap().unwrap();
        assert_eq!(after_gap.first_index, 0);
        assert!(near(after_gap.samples[0], 300, -300));
        drop(source);
        assert_eq!(finish(mock), 1);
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
            push(socket, Message::binary(snd(0x0c, u32::MAX, &[])))?;
            push(socket, Message::binary(snd(0x88, 0, &[(99, -99)])))?;
            push(socket, Message::binary(snd(0x8c, 1, &[(100, -100)])))?;
            push(socket, Message::binary(snd(0x88, 2, &[])))?;
            push(socket, Message::binary(snd(0x88, 3, &[(100, -100)])))?;
            Ok(())
        });
        let cancel = Cancel::default();
        let mut source = KiwiIqSource::connect(config(mock.port), &cancel).unwrap();
        let first = match source.read_next(&cancel).unwrap() {
            ReadOutcome::Block(block) => block,
            other => panic!("expected samples, got {other:?}"),
        };
        assert_eq!(source.info().rate_hz, 12_000);
        assert_eq!(source.info().rf_center_hz, 14_074_000);
        assert_eq!(source.centre_provenance(), CentreProvenance::Verified);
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
    fn websdr_retune_drops_queued_iq_and_returns_verified() {
        let seen = Arc::new(Mutex::new(String::new()));
        let record = Arc::clone(&seen);
        let mock = serve(move |socket| {
            expect_handshake(
                socket,
                "SET auth t=kiwi p=",
                "SET ident_user=N0CALL",
                "14074.000",
            )?;
            push(socket, Message::binary(snd(0x8c, 1, &[(100, -100)])))?;
            push(socket, Message::binary(snd(0x88, 2, &[(99, -99)])))?;
            let line = read_text(socket)?;
            *record.lock().unwrap() = line;
            push(socket, Message::binary(snd(0x8c, 3, &[])))?;
            push(socket, Message::binary(snd(0x88, 4, &[(98, -98)])))?;
            push(socket, Message::binary(snd(0x8c, 5, &[(50, -50)])))?;
            Ok(())
        });
        let cancel = Cancel::default();
        let mut source = KiwiIqSource::connect(config(mock.port), &cancel).unwrap();
        let _ = source.read_next(&cancel).unwrap();
        let outcome = source.set_rx_center(7_074_000, &cancel).unwrap();
        assert_eq!(outcome.provenance, CentreProvenance::Verified);
        assert_eq!(outcome.info.rf_center_hz, 7_074_000);
        assert_eq!(source.centre_provenance(), CentreProvenance::Verified);
        assert!(outcome.discarded_samples > 0);
        let block = match source.read_next(&cancel).unwrap() {
            ReadOutcome::Block(block) => block,
            other => panic!("expected retuned samples, got {other:?}"),
        };
        assert_eq!(block.first_index, 0);
        assert!(near(block.samples[0], 50, -50));
        assert_eq!(source.centre_provenance(), CentreProvenance::Verified);
        drop(source);
        assert_eq!(finish(mock), 1);
        assert_eq!(
            seen.lock().unwrap().as_str(),
            "SET mod=iq low_cut=-5000 high_cut=5000 freq=7074.000"
        );
    }

    fn queued_before_retune(
        messages: Vec<Message>,
    ) -> (KiwiIqSource, tungstenite::WebSocket<TcpStream>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let peer = thread::spawn(move || {
            let (tcp, _) = listener.accept().unwrap();
            tcp.set_nodelay(true).unwrap();
            tcp.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
            let mut socket = accept(tcp).unwrap();
            expect_handshake(
                &mut socket,
                "SET auth t=kiwi p=",
                "SET ident_user=N0CALL",
                "14074.000",
            )
            .unwrap();
            socket
                .send(Message::binary(snd(0x8c, u32::MAX - 1, &[(10, -10)])))
                .unwrap();
            socket
        });
        let cancel = Cancel::default();
        let mut source = KiwiIqSource::connect(config(port), &cancel).unwrap();
        source.read_block(&cancel).unwrap().unwrap();
        let mut socket = peer.join().unwrap();

        // Queue only after the last client read. A successful server flush alone
        // doesn't prove these short, unmasked frames reached the client yet.
        let mut bytes = 0;
        for message in messages {
            assert!(message.len() <= 125);
            bytes += 2 + message.len();
            socket.write(message).unwrap();
        }
        socket.flush().unwrap();
        let MaybeTlsStream::Plain(tcp) = source.socket.get_ref() else {
            unreachable!()
        };
        let mut buf = vec![0; bytes];
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            match tcp.peek(&mut buf) {
                Ok(len) if len == bytes => break,
                Ok(_) => {}
                Err(error) if error.kind() == ErrorKind::WouldBlock => {}
                Err(error) => panic!("{error}"),
            }
            assert!(Instant::now() < deadline, "frames did not arrive");
            thread::yield_now();
        }
        (source, socket)
    }

    #[test]
    fn websdr_retune_requires_fresh_nonempty_markers_from_startup() {
        let mock = serve(|socket| {
            expect_handshake(
                socket,
                "SET auth t=kiwi p=",
                "SET ident_user=N0CALL",
                "14074.000",
            )?;
            push(socket, Message::binary(snd(0x8c, 11, &[])))?;
            for (flags, seq, value) in [
                (0x88, 10, 10),
                (0x8c, 9, 20),
                (0x8c, 10, 30),
                (0x8c, 10 + (1 << 31), 40),
                (0x8c, 11, 50),
            ] {
                push(socket, Message::binary(snd(flags, seq, &[(value, -value)])))?;
            }
            assert_eq!(
                read_text(socket)?,
                "SET mod=iq low_cut=-5000 high_cut=5000 freq=7074.000"
            );
            push(socket, Message::binary(snd(0x8c, 11, &[(60, -60)])))?;
            push(socket, Message::binary(snd(0x8c, 12, &[(70, -70)])))
        });
        let cancel = Cancel::default();
        let mut source = KiwiIqSource::connect(config(mock.port), &cancel).unwrap();
        let first = source.read_block(&cancel).unwrap().unwrap();
        assert_eq!(first.first_index, 0);
        assert!(near(first.samples[0], 50, -50));
        assert_eq!(source.discarded, 4);
        assert_eq!(source.centre_provenance(), CentreProvenance::Verified);

        // A replay during streaming must not make seq 11 eligible again.
        let last_iq = source.last_iq;
        source.ingest_snd(&snd(0x88, 9, &[(90, -90)])).unwrap();
        assert_eq!(source.last_iq, last_iq);
        assert_eq!(source.discarded, 4);
        let outcome = source.set_rx_center(7_074_000, &cancel).unwrap();
        assert_eq!(outcome.provenance, CentreProvenance::Verified);
        let block = source.read_block(&cancel).unwrap().unwrap();
        assert_eq!(block.first_index, 0);
        assert!(near(block.samples[0], 70, -70));
        drop(source);
        assert_eq!(finish(mock), 1);
    }

    #[test]
    fn websdr_retune_same_center_waits_for_new_iq_without_a_frequency_flag() {
        let (mut source, _socket) = queued_before_retune(vec![
            Message::binary(snd(0x8c, u32::MAX - 2, &[(20, -20); 2])),
            Message::binary(snd(0x88, u32::MAX - 1, &[(30, -30)])),
            Message::binary(snd(0x8c, 0, &[])),
            Message::binary(snd(0x88, 0, &[(40, -40)])),
            Message::binary(snd(0x8c, 0, &[(50, -50)])),
            Message::binary(snd(0x88, 1, &[(60, -60)])),
        ]);
        let cancel = Cancel::default();
        let first = source.set_rx_center(14_074_000, &cancel).unwrap();
        assert_eq!(first.discarded_samples, 4);
        assert_eq!(first.provenance, CentreProvenance::Verified);
        assert!(near(source.ready[0], 40, -40));

        // Reset again before consuming the first block.
        let next = source.set_rx_center(14_074_000, &cancel).unwrap();
        assert_eq!(next.discarded_samples, 3);
        assert_eq!(next.provenance, CentreProvenance::Verified);
        let block = source.read_block(&cancel).unwrap().unwrap();
        assert_eq!(block.first_index, 0);
        assert!(near(block.samples[0], 60, -60));
    }

    #[test]
    fn websdr_retune_needs_a_fresh_boundary_after_set() {
        let old = Message::binary(snd(0x8c, u32::MAX, &[(20, -20); 4]));
        let (mut source, mut socket) = queued_before_retune(vec![
            Message::text("MSG sample_rate=24000"),
            old.clone(),
            Message::binary(snd(0x88, 1, &[])),
        ]);
        let peer = thread::spawn(move || {
            assert_eq!(
                read_text(&mut socket).unwrap(),
                "SET mod=iq low_cut=-5000 high_cut=5000 freq=7074.000"
            );
            socket.send(old).unwrap();
            socket.send(Message::binary(snd(0x8c, 1, &[]))).unwrap();
            socket
                .send(Message::binary(snd(0x88, 0, &[(30, -30); 2])))
                .unwrap();
            socket
                .send(Message::binary(snd(0x8c, 0, &[(35, -35); 2])))
                .unwrap();
            socket
                .send(Message::binary(snd(0x8c, 1, &[(40, -40); 4])))
                .unwrap();
            socket
        });
        let cancel = Cancel::default();
        let outcome = source.set_rx_center(7_074_000, &cancel).unwrap();
        let block = source.read_block(&cancel).unwrap().unwrap();
        peer.join().unwrap();
        assert_eq!(outcome.info.rf_center_hz, 7_074_000);
        assert_eq!(outcome.provenance, CentreProvenance::Verified);
        assert_eq!(block.first_index, 0);
        assert_eq!(block.samples.len(), 2);
        assert!(block.samples.iter().all(|&sample| near(sample, 40, -40)));
        // One held sample, two queued, two replayed, one unflagged, one replay.
        assert_eq!(outcome.discarded_samples, 7);
    }

    #[test]
    fn websdr_queued_refusal_prevents_retune() {
        for (notice, reason) in [
            (
                Message::binary(b"MSG inactivity_timeout=10".to_vec()),
                KiwiKick::Inactivity("10".into()),
            ),
            (
                Message::text("MSG too_busy=4 ip_limit=60,192.0.2.1"),
                KiwiKick::IpLimit,
            ),
            (
                Message::binary(b"MSG badp=1 kiwi_kick=0,private%20note".to_vec()),
                KiwiKick::OperatorKick,
            ),
        ] {
            let (mut source, mut socket) =
                queued_before_retune(vec![Message::Ping(vec![42].into()), notice]);
            let cancel = Cancel::default();
            let error = source.set_rx_center(7_074_000, &cancel).unwrap_err();
            assert_eq!(error.downcast_ref::<KiwiKick>(), Some(&reason));
            assert_eq!(source.info().rf_center_hz, 14_074_000);
            let again = source.read_next(&cancel).unwrap_err();
            assert_eq!(again.downcast_ref::<KiwiKick>(), Some(&reason));
            assert_eq!(socket.read().unwrap(), Message::Pong(vec![42].into()));
            assert!(matches!(socket.read().unwrap(), Message::Close(_)));
        }
    }

    #[test]
    fn websdr_retune_stops_before_set_on_invalid_or_excess_queued_data() {
        for (messages, reason) in [
            (vec![Message::text("MSG freq_offset=1")], "offset"),
            (vec![Message::text("MSG sample_rate=6000")], RATE_ERROR),
            (vec![Message::text("MSG audio_rate=24000")], "rate changed"),
            (vec![Message::binary(b"SND".to_vec())], "Invalid IQ"),
            (vec![Message::Close(None)], "disconnected"),
            (vec![Message::Pong(Default::default()); 512], "queued"),
        ] {
            let (mut source, mut socket) = queued_before_retune(messages);
            let error = source
                .set_rx_center(7_074_000, &Cancel::default())
                .unwrap_err();
            assert!(error.to_string().contains(reason), "{error}");
            assert_eq!(source.info().rf_center_hz, 14_074_000);
            assert!(matches!(socket.read().unwrap(), Message::Close(_)));
        }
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
            push(socket, Message::binary(snd(0x8c, 1, &[(1, -1)])))?;
            Ok(())
        });
        let cancel = Cancel::default();
        let mut source =
            KiwiIqSource::connect_keepalive(config(mock.port), &cancel, Duration::from_millis(40))
                .unwrap();
        let block = match source.read_next(&cancel).unwrap() {
            ReadOutcome::Block(block) => block,
            other => panic!("expected samples after keepalive, got {other:?}"),
        };
        assert!(near(block.samples[0], 1, -1));
        assert_eq!(finish(mock), 1);
    }

    #[test]
    fn websdr_anchors_first_block_at_arrival() {
        let (tx, sent) = mpsc::channel();
        let mock = serve(move |socket| {
            expect_handshake(
                socket,
                "SET auth t=kiwi p=",
                "SET ident_user=N0CALL",
                "14074.000",
            )?;
            thread::sleep(Duration::from_secs(2));
            tx.send(OffsetDateTime::now_utc()).unwrap();
            push(socket, Message::binary(snd(0x8c, 1, &[(25, -25)])))
        });
        let cancel = Cancel::default();
        let mut source = KiwiIqSource::connect(config(mock.port), &cancel).unwrap();
        let anchor = source.info().start_utc;
        assert!(
            anchor
                >= sent.recv_timeout(Duration::from_secs(3)).unwrap()
                    - time::Duration::milliseconds(50)
        );
        assert_eq!(source.read_block(&cancel).unwrap().unwrap().first_index, 0);
        assert_eq!(source.info().start_utc, anchor);
        drop(source);
        assert_eq!(finish(mock), 1);
    }

    #[test]
    fn websdr_stops_on_invalid_clock_or_changed_tuning() {
        for update in [
            "sample_rate=bad",
            "audio_rate=bad",
            "sample_rate=1e-320",
            "sample_rate=100000000",
            "audio_rate=20250",
            "freq_offset=0.001",
            "freq_offset=NaN",
            "backoff=5 freq_offset=0.001",
            "audio_rate=20250 down=1",
            "sample_rate=bad too_busy=2",
            "sample_rate=10799.99 ip_limit=60,192.0.2.1",
            "freq_offset=0.001 kiwi_kick=1,private%20note",
            "audio_rate=20250 audio_rate=12000",
            "sample_rate=0 sample_rate=12001.188",
        ] {
            let mock = serve(move |socket| {
                expect_handshake(
                    socket,
                    "SET auth t=kiwi p=",
                    "SET ident_user=N0CALL",
                    "14074.000",
                )?;
                push(socket, Message::binary(snd(0x8c, 1, &[(25, -25)])))?;
                send_msg(socket, update)
            });
            let cancel = Cancel::default();
            let mut source = KiwiIqSource::connect(config(mock.port), &cancel).unwrap();
            assert!(source.read_block(&cancel).unwrap().is_some());
            let error = source.read_next(&cancel).unwrap_err();
            assert!(error.is::<crate::source::CaptureInvalidated>(), "{update}");
            let field = if update.contains("freq_offset") {
                "offset"
            } else {
                "rate"
            };
            let reason = error.to_string();
            assert!(reason.contains(field), "{update}");
            assert!(!reason.contains("192.0.2.1") && !reason.contains("private"));
            let expected = match update {
                "backoff=5 freq_offset=0.001" => Some(KiwiKick::Backoff("5".into())),
                "audio_rate=20250 down=1" => Some(KiwiKick::Down("1".into())),
                "sample_rate=bad too_busy=2" => Some(KiwiKick::TooBusy("2".into())),
                "sample_rate=10799.99 ip_limit=60,192.0.2.1" => Some(KiwiKick::IpLimit),
                "freq_offset=0.001 kiwi_kick=1,private%20note" => Some(KiwiKick::OperatorKick),
                _ => None,
            };
            assert_eq!(
                error.source().and_then(|e| e.downcast_ref::<KiwiKick>()),
                expected.as_ref(),
                "{update}"
            );
            if let Some(kick) = expected {
                let again = source.read_next(&cancel).unwrap_err();
                assert_eq!(again.downcast_ref::<KiwiKick>(), Some(&kick));
            }
            drop(source);
            assert_eq!(finish(mock), 1);
        }
    }

    #[test]
    fn websdr_rejects_rf_below_converter_range_before_tuning() {
        let mock = serve(|socket| {
            read_text(socket)?;
            read_text(socket)?;
            send_msg(socket, "badp=0")?;
            send_msg(
                socket,
                "freq_offset=116000 audio_rate=12000 sample_rate=12001.188",
            )?;
            if read_text(socket).is_ok() {
                return Err("offset receiver was tuned".into());
            }
            Ok(())
        });
        let Err(error) = KiwiIqSource::connect(config(mock.port), &Cancel::default()) else {
            panic!("offset receiver was accepted");
        };
        assert_eq!(
            error.to_string(),
            "Frequency outside the receiver range. Check the band and receiver offset."
        );
        assert_eq!(finish(mock), 1);
    }

    #[test]
    fn websdr_rejects_password_on_plain_websocket() {
        let mut cfg = config(8073);
        cfg.password = Some(ReceiverPassword::from("fixture-only".to_owned()));
        for address in ["ws://host", "http://host", "host:8073"] {
            cfg.url = address.into();
            let error = cfg.validate().unwrap_err().to_string();
            assert!(error.contains("https://") && !error.contains("fixture-only"));
        }
        for address in ["wss://host", "https://host"] {
            cfg.url = address.into();
            assert!(cfg.validate().is_ok());
        }
    }

    #[test]
    fn websdr_does_not_follow_http_upgrade_redirect() {
        let target = TcpListener::bind("127.0.0.1:0").unwrap();
        target.set_nonblocking(true).unwrap();
        let location = format!("ws://{}/1/SND", target.local_addr().unwrap());
        let (done, stop) = mpsc::channel::<()>();
        let target_hit = thread::spawn(move || {
            loop {
                match target.accept() {
                    Ok(_) => return true,
                    Err(error) if error.kind() == ErrorKind::WouldBlock => {}
                    Err(error) => panic!("{error}"),
                }
                if stop.try_recv() == Err(mpsc::TryRecvError::Disconnected) {
                    return false;
                }
                thread::sleep(POLL_WAIT);
            }
        });
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let redirect = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            let mut request = Vec::new();
            while !request.ends_with(b"\r\n\r\n") {
                let mut byte = [0];
                stream.read_exact(&mut byte).unwrap();
                request.push(byte[0]);
            }
            write!(
                stream,
                "HTTP/1.1 302 Found\r\nLocation: {location}\r\nContent-Length: 0\r\n\r\n"
            )
            .unwrap();
        });
        let result = KiwiIqSource::connect(config(port), &Cancel::default());
        drop(done);
        redirect.join().unwrap();
        assert!(
            !target_hit.join().unwrap(),
            "redirect target received a TCP connection"
        );
        let Err(error) = result else {
            panic!("HTTP redirect was accepted");
        };
        assert_eq!(
            error.to_string(),
            "Receiver redirected the connection. Enter the final address directly."
        );
    }

    #[test]
    fn websdr_cancel_interrupts_stalled_upgrade() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let cancel = Cancel::default();
        let client_cancel = cancel.clone();
        let (tx, result) = mpsc::channel();
        let client = thread::spawn(move || {
            let result = KiwiIqSource::connect(config(port), &client_cancel);
            tx.send(matches!(result, Err(error) if error.is::<Cancelled>()))
                .ok();
        });
        let (mut stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        stream.read_exact(&mut [0]).unwrap();
        cancel.cancel();
        let cancelled = result.recv_timeout(Duration::from_millis(750));
        drop(stream);
        client.join().unwrap();
        assert_eq!(cancelled, Ok(true));
    }

    #[test]
    fn websdr_rate_negotiation_has_a_deadline() {
        let mock = serve(|socket| {
            read_text(socket)?;
            read_text(socket)?;
            send_msg(socket, "badp=0")
        });
        let Err(error) = KiwiIqSource::connect_until(
            config(mock.port),
            &Cancel::default(),
            Duration::from_secs(5),
            Instant::now() + Duration::from_millis(500),
        ) else {
            panic!("unconfigured stream was accepted");
        };
        assert_eq!(
            error.to_string(),
            "Receiver timed out. Check the address and try again."
        );
        assert_eq!(finish(mock), 1);
    }

    fn tls_configs() -> (Arc<rustls::ClientConfig>, Arc<rustls::ServerConfig>) {
        use rustls::pki_types::{CertificateDer, PrivatePkcs8KeyDer};

        // Self-signed loopback certificate with a public, deterministic Ed25519 test key.
        let cert = CertificateDer::from(
            concat!(
                "3081ff3081b2a003020102020101300506032b6570301e311c301a0603550403",
                "0c135444494749206c6f6f706261636b20746573743020170d32303031303130",
                "30303030305a180f32303939303130313030303030305a301e311c301a060355",
                "04030c135444494749206c6f6f706261636b2074657374302a300506032b6570",
                "032100ea4a6c63e29c520abef5507b132ec5f9954776aebebe7b92421eea6914",
                "46d22ca3133011300f0603551d110408300687047f000001300506032b657003",
                "4100f5236f4f5266422a799e6da8c51af29ae1df038f35799b512c977e544d99",
                "580594fef7d127824c1bd68bac042c89220f43d8c007bf2d3dc6f2e5025a1163",
                "5d0a",
            )
            .as_bytes()
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
            .collect::<Vec<_>>(),
        );
        let mut roots = rustls::RootCertStore::empty();
        roots.add(cert.clone()).unwrap();
        let client_config = Arc::new(client_tls_config(roots));
        let mut key = vec![
            0x30, 0x2e, 2, 1, 0, 0x30, 5, 6, 3, 0x2b, 0x65, 0x70, 4, 0x22, 4, 0x20,
        ];
        key.extend([7; 32]);
        let server = Arc::new(
            rustls::ServerConfig::builder()
                .with_no_client_auth()
                .with_single_cert(vec![cert], PrivatePkcs8KeyDer::from(key).into())
                .unwrap(),
        );
        (client_config, server)
    }

    #[test]
    fn websdr_tls_name_mismatch_keeps_peer_addresses_private() {
        let (client, server) = tls_configs();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        // The trusted certificate identifies the loopback IP, not this DNS name.
        let url = format!(
            "wss://localhost:{}/1/SND",
            listener.local_addr().unwrap().port()
        );
        let peer = thread::spawn(move || {
            let (tcp, _) = listener.accept().unwrap();
            tcp.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
            let tls = rustls::StreamOwned::new(rustls::ServerConnection::new(server).unwrap(), tcp);
            assert!(accept(tls).is_err());
        });
        let deadline = Instant::now() + Duration::from_secs(3);
        let Err(error) = dial(&url, &Cancel::default(), deadline, Some(client)) else {
            panic!("accepted a certificate for a different address");
        };
        let message = error.to_string();
        assert!(
            !message.contains("localhost") && !message.contains("127.0.0.1"),
            "{message}"
        );
        assert!(message.contains("certificate"), "{message}");
        peer.join().unwrap();
    }

    #[test]
    fn websdr_performs_a_trusted_tls_websocket_upgrade() {
        let (client_config, server) = tls_configs();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("wss://{}/1/SND", listener.local_addr().unwrap());
        let peer = thread::spawn(move || {
            let (tcp, _) = listener.accept().unwrap();
            tcp.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
            let tls = rustls::StreamOwned::new(rustls::ServerConnection::new(server).unwrap(), tcp);
            let mut socket = accept(tls).unwrap();
            socket.send(Message::text("badp=0")).unwrap();
        });
        let cancel = Cancel::default();
        let deadline = Instant::now() + Duration::from_secs(2);
        let mut socket = dial(&url, &cancel, deadline, Some(client_config)).unwrap();
        assert!(matches!(socket.get_ref(), MaybeTlsStream::Rustls(_)));
        loop {
            check_budget(&cancel, deadline).unwrap();
            match socket.read() {
                Ok(message) => {
                    assert_eq!(message.to_text().unwrap(), "badp=0");
                    break;
                }
                Err(error) if waiting(&error) => thread::sleep(POLL_WAIT),
                Err(error) => panic!("{error}"),
            }
        }
        peer.join().unwrap();
    }

    #[test]
    fn kiwi_diagnostics_keep_reflected_data_out_of_kick_messages() {
        for (key, reason) in [
            ("redirect", "Receiver redirected"),
            ("too_busy", "Receiver full"),
            ("down", "Receiver offline"),
            ("badp", "Access denied"),
            ("backoff", "Receiver requested a pause"),
            ("inactivity", "inactivity"),
            ("inactivity_timeout", "inactivity"),
            ("ip_limit", "listening limit"),
            ("kiwi_kick", "operator"),
        ] {
            let message = format!("{key}=ws://127.0.0.1/private?x=\x1b[31m");
            let error = kick_from(&message).unwrap().to_string();
            assert!(error.contains(reason), "{key}: {error:?}");
            assert!(
                !error.contains("private") && !error.contains("127.0.0.1"),
                "{error:?}"
            );
            assert!(!error.chars().any(char::is_control), "{error:?}");
        }
    }

    #[test]
    fn websdr_kicks_during_setup_stop_before_iq() {
        for (body, reason) in [
            ("ip_limit=60,192.0.2.1", KiwiKick::IpLimit),
            ("exclusive_use", KiwiKick::TooBusy("exclusive_use".into())),
            ("wb_only", KiwiKick::Down("wb_only".into())),
            (
                "password_timeout",
                KiwiKick::Badp("password_timeout".into()),
            ),
        ] {
            let mock = serve(move |socket| {
                assert_eq!(read_text(socket)?, "SET auth t=kiwi p=");
                assert_eq!(read_text(socket)?, "SET ident_user=N0CALL");
                send_msg(socket, body)
            });
            let Err(error) = KiwiIqSource::connect(config(mock.port), &Cancel::default()) else {
                panic!("accepted {body}");
            };
            assert_eq!(finish(mock), 1);
            assert_eq!(
                error.downcast_ref::<KiwiKick>(),
                Some(&reason),
                "{body}: {error}"
            );
        }
    }

    #[test]
    fn websdr_kicks_match_only_terminal_messages() {
        assert_eq!(
            kick_from("MSG exclusive_use"),
            Some(KiwiKick::TooBusy("exclusive_use".into()))
        );
        assert_eq!(
            kick_from("MSG too_busy=4 badp=0 ip_limit=60,2001%3adb8%3a%3a1"),
            Some(KiwiKick::IpLimit)
        );
        assert_eq!(
            kick_from("MSG badp=1 kiwi_kick=0,private%20note"),
            Some(KiwiKick::OperatorKick)
        );
        for text in [
            "MSG keepalive",
            "MSG cfg_loaded",
            "MSG badp=0 request_dx_update is_multi_core",
            "MSG ip_limit_mins=60 inactivity_timeout_mins=5 kiwi_kick_count=1",
            "MSG notify_msg=ip_limit=60,192.0.2.1 status_msg_html=kiwi_kick=1",
            "MSG reason_disabled=exclusive_use notify_msg=password_timeout wb_only_hint",
            "MSG notify_msg=about exclusive_use",
            "MSG password_timeout=0 exclusive_use=0 wb_only=0",
        ] {
            assert_eq!(kick_from(text), None, "{text}");
        }
    }

    #[test]
    fn websdr_kicks_stop_without_reconnect() {
        let side = TcpListener::bind("127.0.0.1:0").unwrap();
        side.set_nonblocking(true).unwrap();
        let target = format!("ws://{}/nope", side.local_addr().unwrap());
        for (body, reason) in [
            ("too_busy=4".to_owned(), KiwiKick::TooBusy("4".into())),
            ("down=1".into(), KiwiKick::Down("1".into())),
            (
                format!("redirect={target}"),
                KiwiKick::Redirect(target.clone()),
            ),
            ("badp=1".into(), KiwiKick::Badp("1".into())),
            ("backoff=busy".into(), KiwiKick::Backoff("busy".into())),
            (
                "audio_rate=12000 audio_rate=12000 freq_offset=0 backoff=5".into(),
                KiwiKick::Backoff("5".into()),
            ),
            (
                "inactivity_timeout=5".into(),
                KiwiKick::Inactivity("5".into()),
            ),
            ("ip_limit=60,192.0.2.1".into(), KiwiKick::IpLimit),
            (
                "kiwi_kick=1,You%20were%20kicked%21".into(),
                KiwiKick::OperatorKick,
            ),
            (
                "kiwi_kick=0,User%20connections%20disabled.".into(),
                KiwiKick::OperatorKick,
            ),
            (
                "kiwi_kick=You%20were%20kicked%21".into(),
                KiwiKick::OperatorKick,
            ),
        ] {
            let mock = serve({
                let body = body.to_owned();
                move |socket| {
                    expect_handshake(
                        socket,
                        "SET auth t=kiwi p=",
                        "SET ident_user=N0CALL",
                        "14074.000",
                    )?;
                    push(socket, Message::binary(snd(0x8c, 1, &[(1, -1)])))?;
                    send_msg(socket, &body)?;
                    Ok(())
                }
            });
            let cancel = Cancel::default();
            let mut source = KiwiIqSource::connect(config(mock.port), &cancel).unwrap();
            assert!(source.read_block(&cancel).unwrap().is_some());
            let error = source.read_next(&cancel).expect_err(&body);
            assert_eq!(error.downcast_ref::<KiwiKick>(), Some(&reason), "{body}");
            let again = source.read_next(&cancel).unwrap_err();
            assert_eq!(again.downcast_ref::<KiwiKick>(), Some(&reason), "{body}");
            drop(source);
            assert_eq!(finish(mock), 1, "{body}");
            assert!(side.accept().is_err(), "{body}");
        }
    }
}
