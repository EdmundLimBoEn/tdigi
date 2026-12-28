//! Expert Electronics TCI 2.1, sections 3.4 and 4. One receiver per connection.
use super::interfaces::{PowerSetting, RigControl, RigState};
use crate::{
    Cancel, Result,
    config::{DriverSettings, Source},
    source::tcp::{self, POLL_WAIT, check_budget},
};
use serde::{Deserialize, Serialize};
use std::{
    io::ErrorKind,
    net::{SocketAddr, TcpStream},
    thread,
    time::{Duration, Instant},
};
use tungstenite::{
    HandshakeError, Message, WebSocket, client::client_with_config, protocol::WebSocketConfig,
};

mod stream;
pub use stream::Input;
mod tx;
pub use tx::Transmitter;
#[cfg(test)]
mod tests;

const TIMEOUT: Duration = Duration::from_secs(5);
const INVALID: &str = "Invalid TCI response. Check the server and receiver number.";
const FRAME: &str = "Invalid TCI stream. Check the sample rate and format.";
const SETTINGS: &str = "Check the TCI IP address, port, stream and sample rate.";
const DISCONNECTED: &str = "TCI disconnected. Check the radio and reconnect.";

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Stream {
    #[default]
    Iq,
    Audio,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    pub endpoint: SocketAddr,
    #[serde(default)]
    pub receiver: u32,
    #[serde(default)]
    pub stream: Stream,
}

impl Settings {
    pub fn source(self, rate: u32, center: i64) -> Source {
        Source::Driver {
            driver: "tci".into(),
            rate,
            freq_hz: center,
            settings: DriverSettings(serde_json::to_value(self).unwrap()),
        }
    }
    pub fn from_source(source: &Source) -> Result<Self> {
        let Source::Driver {
            driver,
            settings,
            rate,
            freq_hz,
        } = source
        else {
            return Err(SETTINGS.into());
        };
        let s: Self = serde_json::from_value(settings.0.clone()).map_err(|_| SETTINGS)?;
        if driver != "tci"
            || *freq_hz <= 0
            || !match s.stream {
                Stream::Iq => matches!(rate, 48000 | 96000 | 192000 | 384000),
                Stream::Audio => matches!(rate, 12000 | 24000 | 48000),
            }
        {
            return Err(SETTINGS.into());
        }
        s.validate()?;
        Ok(s)
    }
    fn validate(self) -> Result<()> {
        if self.endpoint.port() == 0 || self.endpoint.ip().is_unspecified() {
            return Err(SETTINGS.into());
        }
        Ok(())
    }
}
pub fn is_audio(source: &Source) -> bool {
    matches!(source,Source::Driver{driver,..} if driver=="tci")
        && Settings::from_source(source).is_ok_and(|s| s.stream == Stream::Audio)
}

#[derive(Default, Debug)]
pub struct State {
    pub protocol: Option<String>,
    pub device: Option<String>,
    pub receivers: Option<u32>,
    pub receive_only: Option<bool>,
    pub dds: Option<u64>,
    pub vfo: Option<u64>,
    pub mode: Option<String>,
    pub split: Option<bool>,
    pub xit: Option<bool>,
    pub tx_enabled: Option<bool>,
    pub ptt: Option<bool>,
    ready: bool,
}

fn frequency(s: &str) -> Result<u64> {
    s.parse()
        .ok()
        .filter(|hz| (1..=i64::MAX as u64 - 3_200_000).contains(hz))
        .ok_or_else(|| INVALID.into())
}

impl State {
    fn update(&mut self, rx: u32, text: &str) -> Result<()> {
        if !text.trim_end().ends_with(';') {
            return Err(INVALID.into());
        }
        for command in text.split_terminator(';') {
            let (name, args) = command
                .trim()
                .split_once(':')
                .unwrap_or((command.trim(), ""));
            let mut fields = args.split(',').map(str::trim);
            let first = fields.next().unwrap_or_default();
            match name.to_ascii_uppercase().as_str() {
                "READY" => self.ready = true,
                "STOP" => return Err(DISCONNECTED.into()),
                "PROTOCOL" => self.protocol = Some(args.into()),
                "DEVICE" => self.device = Some(args.into()),
                "TRX_COUNT" => self.receivers = Some(first.parse()?),
                "RECEIVE_ONLY" => self.receive_only = Some(first.to_ascii_lowercase().parse()?),
                _ if first.parse::<u32>().ok() != Some(rx) => (),
                key => {
                    let Some(value) = fields.next() else { continue };
                    let flag = || value.to_ascii_lowercase().parse::<bool>();
                    match key {
                        "DDS" => self.dds = Some(frequency(value)?),
                        "VFO" if value == "0" => {
                            self.vfo = Some(frequency(fields.next().ok_or(INVALID)?)?)
                        }
                        "MODULATION" => self.mode = Some(value.to_ascii_uppercase()),
                        "SPLIT_ENABLE" => self.split = Some(flag()?),
                        "XIT_ENABLE" => self.xit = Some(flag()?),
                        "TX_ENABLE" => self.tx_enabled = Some(flag()?),
                        "TRX" => self.ptt = Some(flag()?),
                        _ => (),
                    }
                }
            }
        }
        if self.receivers.is_some_and(|n| rx >= n) {
            return Err(INVALID.into());
        }
        Ok(())
    }
}

pub struct Client {
    socket: WebSocket<TcpStream>,
    rx: u32,
    state: State,
    active: Option<Stream>,
    cancel: Cancel,
}
impl Client {
    pub fn connect(settings: Settings, cancel: &Cancel) -> Result<Self> {
        Self::dial(settings, cancel, Instant::now() + TIMEOUT)
    }
    fn dial(settings: Settings, cancel: &Cancel, end: Instant) -> Result<Self> {
        settings.validate()?;
        let tcp = tcp::connect(settings.endpoint, cancel, end)?;
        tcp.set_nonblocking(true)?;
        tcp.set_nodelay(true)?;
        let limits = WebSocketConfig::default()
            .max_message_size(Some(65536))
            .max_frame_size(Some(65536));
        let mut handshake =
            client_with_config(format!("ws://{}/", settings.endpoint), tcp, Some(limits));
        let socket = loop {
            check_budget(cancel, end)?;
            match handshake {
                Ok((ws, _)) => break ws,
                Err(HandshakeError::Interrupted(h)) => {
                    thread::sleep(POLL_WAIT);
                    handshake = h.handshake()
                }
                Err(_) => return Err(DISCONNECTED.into()),
            }
        };
        let mut client = Self {
            socket,
            rx: settings.receiver,
            state: State::default(),
            active: None,
            cancel: cancel.clone(),
        };
        client.wait(cancel, end, |s| s.ready)?;
        Ok(client)
    }
    /// Last announcements read from this socket. Use RigControl::state for a fresh query.
    pub fn snapshot(&self) -> &State {
        &self.state
    }
    fn send(&mut self, msg: Message) -> Result<()> {
        // A partial nonblocking write is a transport fault, never replay a key command.
        self.socket.send(msg).map_err(|_| DISCONNECTED.into())
    }
    fn command(&mut self, command: String) -> Result<()> {
        self.send(Message::text(command))
    }
    fn event(&mut self, cancel: &Cancel, end: Instant) -> Result<Option<tungstenite::Bytes>> {
        check_budget(cancel, end)?;
        match self.socket.read() {
            Ok(Message::Binary(bytes)) => return Ok(Some(bytes)),
            Ok(Message::Text(text)) => self.state.update(self.rx, &text)?,
            Ok(Message::Ping(_) | Message::Pong(_)) => (),
            Err(tungstenite::Error::Io(e)) if e.kind() == ErrorKind::WouldBlock => {
                thread::sleep(POLL_WAIT)
            }
            _ => return Err(DISCONNECTED.into()),
        }
        Ok(None)
    }
    fn wait(&mut self, cancel: &Cancel, end: Instant, done: impl Fn(&State) -> bool) -> Result<()> {
        while !done(&self.state) {
            self.event(cancel, end)?;
        }
        Ok(())
    }
    fn require_receive(&mut self) -> Result<()> {
        let end = Instant::now() + TIMEOUT;
        let cancel = self.cancel.clone();
        check_budget(&cancel, end)?;
        self.state.ptt = None;
        self.command(format!("TRX:{};", self.rx))?;
        self.wait(&cancel, end, |s| s.ptt.is_some())?;
        check_budget(&cancel, end)?;
        if self.state.ptt != Some(false) {
            return Err(
                "TCI reports PTT is active. Return to receive before changing radio settings."
                    .into(),
            );
        }
        Ok(())
    }
    fn start(&mut self, stream: Stream, rate: u32) -> Result<()> {
        let name = match stream {
            Stream::Iq => "IQ",
            Stream::Audio => "AUDIO",
        };
        self.command(format!("{name}_SAMPLERATE:{rate};"))?;
        if stream == Stream::Audio {
            self.command("AUDIO_STREAM_CHANNELS:1;".into())?;
            self.command("AUDIO_STREAM_SAMPLE_TYPE:float32;".into())?;
        }
        self.command(format!("{name}_START:{};", self.rx))?;
        self.active = Some(stream);
        Ok(())
    }
}
impl Drop for Client {
    fn drop(&mut self) {
        if let Some(stream) = self.active {
            let name = if stream == Stream::Audio {
                "AUDIO"
            } else {
                "IQ"
            };
            let _ = self.command(format!("{name}_STOP:{};", self.rx));
        }
        let _ = self.socket.close(None);
    }
}

impl RigControl for Client {
    fn state(&mut self) -> Result<RigState> {
        let end = Instant::now() + TIMEOUT;
        self.state.vfo = None;
        self.state.mode = None;
        self.state.split = None;
        self.state.ptt = None;
        self.command(format!("VFO:{},0;", self.rx))?;
        for name in ["MODULATION", "SPLIT_ENABLE", "TRX"] {
            self.command(format!("{name}:{};", self.rx))?;
        }
        self.wait(&Cancel::new(), end, |s| {
            s.vfo.is_some() && s.mode.is_some() && s.split.is_some() && s.ptt.is_some()
        })?;
        Ok(RigState {
            frequency_hz: self.state.vfo.unwrap(),
            mode: self.state.mode.clone().unwrap(),
            split: self.state.split.unwrap(),
            ptt: self.state.ptt,
            power: None,
        })
    }
    fn set_frequency(&mut self, hz: u64) -> Result<()> {
        frequency(&hz.to_string())?;
        self.require_receive()?;
        self.state.vfo = None;
        self.command(format!("VFO:{},0,{hz};", self.rx))?;
        self.command(format!("VFO:{},0;", self.rx))?;
        self.wait(&Cancel::new(), Instant::now() + TIMEOUT, |s| {
            s.vfo == Some(hz)
        })
    }
    fn set_mode(&mut self, mode: &str) -> Result<()> {
        let mode = mode.to_ascii_uppercase();
        if !matches!(
            mode.as_str(),
            "USB"
                | "LSB"
                | "DIGU"
                | "DIGL"
                | "CW"
                | "AM"
                | "SAM"
                | "NFM"
                | "WFM"
                | "DSB"
                | "FM"
                | "DRM"
                | "SPEC"
        ) {
            return Err("Unsupported TCI mode.".into());
        }
        self.require_receive()?;
        self.state.mode = None;
        self.command(format!("MODULATION:{},{mode};", self.rx))?;
        self.command(format!("MODULATION:{};", self.rx))?;
        self.wait(&Cancel::new(), Instant::now() + TIMEOUT, |s| {
            s.mode.as_ref() == Some(&mode)
        })
    }
    fn set_split(&mut self, enabled: bool) -> Result<()> {
        self.require_receive()?;
        self.state.split = None;
        self.command(format!("SPLIT_ENABLE:{},{enabled};", self.rx))?;
        self.command(format!("SPLIT_ENABLE:{};", self.rx))?;
        self.wait(&Cancel::new(), Instant::now() + TIMEOUT, |s| {
            s.split == Some(enabled)
        })
    }
    fn set_power(&mut self, _: PowerSetting) -> Result<()> {
        Err("TCI power control is unavailable.".into())
    }
}
