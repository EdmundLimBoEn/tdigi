use super::*;
use crate::radio::interfaces::{ReceiverControl, ReceiverId, ReceiverState};
use crate::source::tcp;
use std::{
    io::{self, Read, Write},
    net::TcpStream,
};

const BAD: &str = "Invalid SmartSDR reply. Reconnect to the radio.";
const LOST: &str = "SmartSDR disconnected. Check the radio and network.";
pub(super) const TIMEOUT: &str = "SmartSDR timed out. Check the radio and network.";

pub(super) fn field<'a>(body: &'a str, key: &str) -> Option<&'a str> {
    body.split_ascii_whitespace()
        .filter_map(|p| p.split_once('='))
        .find(|(k, _)| k.eq_ignore_ascii_case(key))
        .map(|(_, v)| v)
}
fn hex(s: &str) -> Result<u32> {
    u32::from_str_radix(s.trim_start_matches("0x"), 16).map_err(|_| BAD.into())
}
fn hz(s: &str) -> Result<u64> {
    let mhz: f64 = s.parse().map_err(|_| BAD)?;
    if !(0.000001..=100000.0).contains(&mhz) {
        return Err(BAD.into());
    }
    Ok((mhz * 1e6).round() as u64)
}
fn retryable(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut | io::ErrorKind::Interrupted
    )
}

#[derive(Default)]
pub(super) struct Status {
    pub frequency: Option<u64>,
    pub mode: Option<String>,
    pub dax: Option<u8>,
    pub tx: bool,
    pub xit_off: bool,
    pub tx_dax: bool,
    pub tx_freq: Option<u64>,
    pub interlock: String,
    pub stream: Option<u32>,
    pub stream_tx: bool,
    pub pan: Option<u32>,
    pub pan_hz: Option<u64>,
}

impl Status {
    pub(super) fn receiving(&self) -> bool {
        matches!(self.interlock.as_str(), "READY" | "RECEIVE" | "NOT_READY")
    }
}

/// One TCP client owns one selected slice and at most one DAX stream.
pub struct Control {
    tcp: TcpStream,
    pub(super) setup_cancel: Option<Cancel>,
    pending: Vec<u8>,
    seq: u32,
    handle: Option<u32>,
    pub(super) status: Status,
    pub(super) slice: u8,
    channel: u8,
    kind: &'static str,
    radio_subscribed: bool,
}

impl Control {
    pub fn connect(address: SocketAddr, slice: u8, client_id: Option<&str>) -> Result<Self> {
        Self::connect_for_setup(address, slice, client_id, None)
    }

    pub(super) fn connect_for_setup(
        address: SocketAddr,
        slice: u8,
        client_id: Option<&str>,
        cancel: Option<&Cancel>,
    ) -> Result<Self> {
        let tcp = match cancel {
            Some(stop) => tcp::connect(address, stop, Instant::now() + TIMEOUT_DURATION)?,
            None => TcpStream::connect_timeout(&address, TIMEOUT_DURATION)?,
        };
        tcp.set_nodelay(true)?;
        let mut c = Self {
            tcp,
            setup_cancel: cancel.cloned(),
            pending: Vec::new(),
            seq: 0,
            handle: None,
            status: Status::default(),
            slice,
            channel: 0,
            kind: "",
            radio_subscribed: false,
        };
        c.command("client program TDIGI")?;
        if let Some(id) = client_id {
            if !valid_id(id) {
                return Err(SETTINGS.into());
            }
            c.command(&format!("client bind client_id={id}"))?;
        }
        c.command("sub slice all")?;
        Ok(c)
    }

    fn status(&mut self, body: &str) -> Result<()> {
        let mut parts = body.split_ascii_whitespace();
        let s = &mut self.status;
        match parts.next() {
            Some("slice") if parts.next().and_then(|p| p.parse().ok()) == Some(self.slice) => {
                if field(body, "in_use") == Some("0") || body.ends_with(" removed") {
                    return Err(LOST.into());
                }
                if let Some(f) = field(body, "rf_frequency") {
                    s.frequency = Some(hz(f)?);
                }
                if let Some(m) = field(body, "mode") {
                    s.mode = Some(m.to_ascii_uppercase());
                }
                if let Some(d) = field(body, "dax") {
                    s.dax = Some(d.parse().map_err(|_| BAD)?);
                }
                if let Some(v) = field(body, "tx") {
                    s.tx = v == "1";
                }
                if let Some(v) = field(body, "xit_on") {
                    s.xit_off = v == "0";
                }
            }
            Some("display") if parts.next() == Some("pan") && self.kind == "dax_iq" => {
                let id = hex(parts.next().ok_or(BAD)?)?;
                if let Some(ch) = field(body, "daxiq") {
                    if ch.parse().ok() == Some(self.channel) {
                        if s.pan != Some(id) {
                            s.pan_hz = None;
                        }
                        s.pan = Some(id);
                    } else if s.pan == Some(id) {
                        return Err(LOST.into());
                    }
                }
                if s.pan == Some(id) {
                    if body.ends_with(" removed") {
                        return Err(LOST.into());
                    }
                    if let Some(f) = field(body, "center") {
                        s.pan_hz = Some(hz(f)?);
                    }
                }
            }
            Some("stream") if !self.kind.is_empty() => {
                let id = hex(parts.next().ok_or(BAD)?)?;
                if field(body, "type") == Some(self.kind)
                    && self.handle.is_some()
                    && field(body, "client_handle").map(hex).transpose()? == self.handle
                    && (self.kind == "dax_tx"
                        || field(
                            body,
                            if self.kind == "dax_iq" {
                                "daxiq_channel"
                            } else {
                                "dax_channel"
                            },
                        )
                        .and_then(|v| v.parse().ok())
                            == Some(self.channel))
                {
                    s.stream = Some(id);
                }
                if s.stream == Some(id) {
                    if body.ends_with(" removed") {
                        return Err(LOST.into());
                    }
                    if let Some(tx) = field(body, "tx") {
                        s.stream_tx = tx == "1";
                    }
                }
            }
            Some("transmit") => {
                if let Some(d) = field(body, "dax") {
                    s.tx_dax = d == "1";
                }
                if let Some(f) = field(body, "freq") {
                    s.tx_freq = Some(hz(f)?);
                }
            }
            Some("interlock") => {
                if let Some(v) = field(body, "state") {
                    s.interlock = v.into();
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn line(&mut self, line: &str) -> Result<Option<String>> {
        if let Some(h) = line.strip_prefix('H') {
            self.handle = Some(hex(h)?);
        }
        if let Some(status) = line.strip_prefix('S') {
            let (handle, body) = status.split_once('|').ok_or(BAD)?;
            hex(handle)?;
            self.status(body)?;
        }
        if let Some(reply) = line.strip_prefix('R') {
            let mut fields = reply.split('|');
            let seq: u32 = fields.next().ok_or(BAD)?.parse().map_err(|_| BAD)?;
            if seq != self.seq {
                return Ok(None);
            }
            let code = hex(fields.next().ok_or(BAD)?)?;
            if code != 0 && !(seq == 1 && code == 0x10000002) {
                return Err(format!(
                    "SmartSDR rejected the command ({code:08X}). Check radio settings."
                )
                .into());
            }
            return Ok(Some(fields.next().ok_or(BAD)?.to_owned()));
        }
        Ok(None)
    }

    fn remaining(&self, deadline: Instant) -> Result<Duration> {
        if self.setup_cancel.as_ref().is_some_and(Cancel::is_cancelled) {
            return Err(Cancelled.into());
        }
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(TIMEOUT.into());
        }
        Ok(if self.setup_cancel.is_some() {
            left.min(Duration::from_millis(50))
        } else {
            left
        })
    }

    fn read(&mut self, deadline: Option<Instant>) -> Result<Option<String>> {
        let mut buf = [0; 4096];
        let limit = deadline.unwrap_or_else(|| Instant::now() + Duration::from_millis(20));
        loop {
            let wait = self.remaining(limit)?;
            if let Some(end) = self.pending.iter().position(|&b| b == b'\n') {
                let line: Vec<_> = self.pending.drain(..=end).collect();
                let reply = self.line(std::str::from_utf8(&line).map_err(|_| BAD)?.trim_end())?;
                if reply.is_some() && deadline.is_some() {
                    return Ok(reply);
                }
                continue;
            }
            if self.pending.len() >= 65536 {
                return Err(BAD.into());
            }
            if deadline.is_some() {
                self.tcp.set_read_timeout(Some(wait))?;
            }
            match self.tcp.read(&mut buf) {
                Ok(0) => return Err(LOST.into()),
                Ok(n) => self.pending.extend_from_slice(&buf[..n]),
                Err(e) if retryable(&e) => {
                    if deadline.is_none() {
                        return Ok(None);
                    }
                    continue;
                }
                Err(e) => return Err(e.into()),
            }
        }
    }

    pub(super) fn poll(&mut self) -> Result<()> {
        self.tcp.set_nonblocking(true)?;
        let result = self.read(None);
        self.tcp.set_nonblocking(false)?;
        result.map(drop)
    }
    pub(super) fn command(&mut self, cmd: &str) -> Result<String> {
        self.until(cmd, Instant::now() + TIMEOUT_DURATION)
    }
    pub(super) fn until(&mut self, cmd: &str, deadline: Instant) -> Result<String> {
        self.seq = self.seq.checked_add(1).ok_or(BAD)?;
        let line = format!("C{}|{cmd}\n", self.seq);
        let mut bytes = line.as_bytes();
        while !bytes.is_empty() {
            self.tcp
                .set_write_timeout(Some(self.remaining(deadline)?))?;
            let n = match self.tcp.write(bytes) {
                Err(e) if retryable(&e) => {
                    continue;
                }
                result => result?,
            };
            if n == 0 {
                return Err(LOST.into());
            }
            bytes = &bytes[n..];
        }
        self.read(Some(deadline))?.ok_or(BAD.into())
    }
    pub(super) fn setup(&mut self, udp: &UdpSocket, kind: &'static str, channel: u8) -> Result<()> {
        self.channel = channel;
        self.kind = kind;
        self.command(&format!("client udpport {}", udp.local_addr()?.port()))?;
        Ok(())
    }
    pub(super) fn create(&mut self) -> Result<u32> {
        let suffix = match self.kind {
            "dax_iq" => format!(" daxiq_channel={}", self.channel),
            "dax_rx" => format!(" dax_channel={}", self.channel),
            _ => String::new(),
        };
        let response = self.command(&format!("stream create type={}{suffix}", self.kind))?;
        if !response.is_empty() {
            let id = hex(&response)?;
            if self.status.stream.is_some_and(|other| other != id) {
                return Err(BAD.into());
            }
            self.status.stream = Some(id);
        }
        let deadline = Instant::now() + TIMEOUT_DURATION;
        while self.status.stream.is_none() {
            self.until("ping", deadline)?;
            std::thread::sleep(Duration::from_millis(10));
        }
        self.status.stream.filter(|id| *id != 0).ok_or(BAD.into())
    }

    pub(super) fn subscribe_radio(&mut self) -> Result<()> {
        if !self.radio_subscribed {
            self.command("sub radio all")?;
            self.radio_subscribed = true;
        }
        Ok(())
    }

    pub(super) fn change_slice(&mut self, command: &str) -> Result<()> {
        self.subscribe_radio()?;
        // An interlock transition can follow the previous command's reply in the same read.
        self.command("ping")?;
        if !self.status.receiving() {
            return Err("SmartSDR interlock did not confirm receive. Check the radio before changing the slice.".into());
        }
        self.command(command)?;
        Ok(())
    }

    fn check(&self, id: &ReceiverId) -> Result<()> {
        if id.0 != self.slice.to_string() {
            return Err(SETTINGS.into());
        }
        Ok(())
    }
}

impl ReceiverControl for Control {
    fn receiver_state(&mut self, id: &ReceiverId) -> Result<ReceiverState> {
        self.check(id)?;
        self.command("ping")?;
        Ok(ReceiverState {
            frequency_hz: self.status.frequency.ok_or(BAD)?,
            mode: self.status.mode.clone().ok_or(BAD)?,
            filter: None,
            data_mode: None,
        })
    }
    fn set_receiver_frequency(&mut self, id: &ReceiverId, hz: u64) -> Result<()> {
        self.check(id)?;
        if !(1..=100_000_000_000).contains(&hz) {
            return Err(SETTINGS.into());
        }
        self.change_slice(&format!(
            "slice tune {} {}.{:06} autopan=0",
            self.slice,
            hz / 1000000,
            hz % 1000000
        ))
    }
    fn set_receiver_mode(&mut self, id: &ReceiverId, state: &ReceiverState) -> Result<()> {
        self.check(id)?;
        if state.filter.is_some()
            || state.data_mode.is_some()
            || !matches!(
                state.mode.as_str(),
                "DIGU" | "DIGL" | "USB" | "LSB" | "CW" | "AM" | "FM" | "RTTY"
            )
        {
            return Err(SETTINGS.into());
        }
        self.change_slice(&format!("slice set {} mode={}", self.slice, state.mode))
    }
}
impl Drop for Control {
    fn drop(&mut self) {
        if let Some(id) = self.status.stream.take() {
            // A stopped setup still owns its stream until the bounded removal attempt.
            self.setup_cancel = None;
            let _ = self.until(
                &format!("stream remove 0x{id:08X}"),
                Instant::now() + Duration::from_millis(100),
            );
        }
    }
}
