//! SmartSDR LAN client. See docs/RADIOS.md for channel setup and limits.
mod control;
#[cfg(test)]
mod tests;
mod tx;
mod vita;
use super::{
    interfaces::{AudioBlock, AudioSource, PttProvider, ReceiverControl, ReceiverId},
    registry::{Manifest, SampleRates, VendorDriver},
};
use crate::{
    Cancel, Cancelled, Result,
    config::{DriverSettings, Source},
    source::{GapKind, IqBlock, IqSource, ReadOutcome, SourceInfo},
};
pub use control::Control;
use num_complex::Complex32;
use serde::{Deserialize, Serialize};
use std::{
    net::{SocketAddr, UdpSocket},
    sync::Arc,
    time::{Duration, Instant},
};
use time::OffsetDateTime;

const TIMEOUT_DURATION: Duration = Duration::from_secs(3);
const SETTINGS: &str = "Check the SmartSDR address, slice, DAX channel, mode and rate.";
const DIAL: &str = "SmartSDR tuning or DAX routing changed. Check the radio and restart capture.";
pub const MANIFEST: Manifest = Manifest {
    id: "smartsdr",
    label: "FlexRadio SmartSDR (experimental)",
    enabled: true,
    visible: true,
    live: true,
    generic_settings: true,
    rx_iq: true,
    rx_audio: true,
    cat: true,
    ptt_kinds: &["cat"],
    tx_audio: true,
    tx_iq: false,
    sample_rates: SampleRates::DeviceDependent,
    vendor_driver: VendorDriver::No,
};

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    pub address: SocketAddr,
    #[serde(default)]
    pub slice: u8,
    #[serde(default = "one")]
    pub channel: u8,
    #[serde(default)]
    pub audio: bool,
    pub mode: Option<String>,
    pub client_id: Option<String>,
}
fn one() -> u8 {
    1
}
fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}
impl Settings {
    pub fn source(self, rate: u32, freq_hz: i64) -> Source {
        Source::Driver {
            driver: MANIFEST.id.into(),
            rate,
            freq_hz,
            settings: DriverSettings(serde_json::to_value(self).unwrap()),
        }
    }
    fn udp(&self) -> Result<UdpSocket> {
        let socket = UdpSocket::bind("0.0.0.0:0")?;
        socket.set_read_timeout(Some(Duration::from_millis(50)))?;
        Ok(socket)
    }
}
fn options(source: &Source) -> Result<(Settings, u32, u64)> {
    let Source::Driver {
        settings,
        rate,
        freq_hz,
        ..
    } = source
    else {
        return Err(SETTINGS.into());
    };
    let s: Settings = serde_json::from_value(settings.0.clone()).map_err(|_| SETTINGS)?;
    if !s.address.is_ipv4()
        || s.address.port() == 0
        || s.address.ip().is_unspecified()
        || s.address.ip().is_multicast()
        || s.slice > 7
        || !(1..=if s.audio { 8 } else { 4 }).contains(&s.channel)
        || !(1..=100_000_000_000).contains(freq_hz)
        || s.client_id.as_deref().is_some_and(|id| !valid_id(id))
        || !matches!(rate, 24000 | 48000 | 96000 | 192000)
        || (s.audio && *rate != 48000)
        || (!s.audio && s.mode.is_some())
        || s.mode
            .as_deref()
            .is_some_and(|m| !matches!(m, "USB" | "DIGU"))
    {
        return Err(SETTINGS.into());
    }
    Ok((s, *rate, *freq_hz as u64))
}
pub(super) fn validate(source: &Source) -> Result<()> {
    options(source).map(drop)
}
pub fn is_audio(source: &Source) -> bool {
    matches!(source, Source::Driver { driver, settings, .. }
        if driver == MANIFEST.id && settings.0["audio"] == true)
}

fn advertisement(bytes: &[u8], peer: SocketAddr) -> Option<(String, SocketAddr)> {
    let packet = vita::Packet::parse(bytes).ok()?;
    if packet.class != vita::DISCOVERY || packet.id != 0x800 {
        return None;
    }
    let body = std::str::from_utf8(packet.payload)
        .ok()?
        .trim_end_matches('\0');
    let model = control::field(body, "model")?;
    let port = control::field(body, "port")?.parse().ok()?;
    if port == 0
        || !model
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
    {
        return None;
    }
    Some((model.to_owned(), SocketAddr::new(peer.ip(), port)))
}

/// Listen for LAN broadcasts. Discovery never connects to or keys a radio.
pub fn discover(duration: Duration) -> Result<Vec<(String, SocketAddr)>> {
    let socket = UdpSocket::bind("0.0.0.0:4992")?;
    socket.set_read_timeout(Some(Duration::from_millis(100)))?;
    let deadline = Instant::now() + duration;
    let mut radios = Vec::new();
    let mut buf = [0; 8192];
    while Instant::now() < deadline {
        match socket.recv_from(&mut buf) {
            Ok((n, peer)) => {
                if let Some(r) = advertisement(&buf[..n], peer)
                    && !radios.contains(&r)
                {
                    radios.push(r);
                }
            }
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) => {}
            Err(e) => return Err(e.into()),
        }
    }
    Ok(radios)
}

struct Receiver {
    control: Control,
    udp: UdpSocket,
    settings: Settings,
    id: u32,
    info: SourceInfo,
    pending: Option<IqBlock>,
    count: Option<u8>,
    index: u64,
    buffer: Vec<u8>,
}
pub(super) fn open(source: Source, cancel: &Cancel) -> Result<Box<dyn IqSource>> {
    let (mut settings, rate, hz) = options(&source)?;
    if cancel.is_cancelled() {
        return Err(Cancelled.into());
    }
    let mut c = Control::connect_for_setup(
        settings.address,
        settings.slice,
        settings.client_id.as_deref(),
        Some(cancel),
    )?;
    let udp = settings.udp()?;
    c.setup(
        &udp,
        if settings.audio { "dax_rx" } else { "dax_iq" },
        settings.channel,
    )?;
    if cancel.is_cancelled() {
        return Err(Cancelled.into());
    }
    if settings.audio {
        let id = ReceiverId(settings.slice.to_string());
        let mut state = c.receiver_state(&id)?;
        if let Some(mode) = &settings.mode {
            if state.mode != *mode {
                state.mode.clone_from(mode);
                c.set_receiver_mode(&id, &state)?;
            }
        } else if !matches!(state.mode.as_str(), "DIGU" | "USB") {
            return Err(SETTINGS.into());
        }
        settings.mode = Some(state.mode);
        if c.status.frequency != Some(hz) {
            c.set_receiver_frequency(&id, hz)?;
        }
        if c.status.dax != Some(settings.channel) {
            c.change_slice(&format!(
                "slice set {} dax={}",
                settings.slice, settings.channel
            ))?;
        }
    } else {
        c.command("sub pan all")?;
    }
    let id = c.create()?;
    if !settings.audio {
        c.command(&format!("stream set 0x{id:08X} daxiq_rate={}", rate / 1000))?;
    }
    c.command("ping")?;
    c.setup_cancel = None;
    if cancel.is_cancelled() {
        return Err(Cancelled.into());
    }
    let rx = Receiver {
        control: c,
        udp,
        settings,
        id,
        info: SourceInfo {
            rate_hz: rate,
            rf_center_hz: hz as i64,
            start_utc: OffsetDateTime::now_utc(),
        },
        pending: None,
        count: None,
        index: 0,
        buffer: vec![0; 65536],
    };
    rx.verify()?;
    Ok(Box::new(rx))
}

impl Receiver {
    fn verify(&self) -> Result<()> {
        let s = &self.control.status;
        let hz = Some(self.info.rf_center_hz as u64);
        let valid = if self.settings.audio {
            s.frequency == hz
                && s.mode == self.settings.mode
                && s.dax == Some(self.settings.channel)
        } else {
            s.pan_hz == hz
        };
        if !valid {
            return Err(DIAL.into());
        }
        Ok(())
    }
    fn block(&mut self, samples: Vec<Complex32>) -> IqBlock {
        let first_index = self.index;
        if first_index == 0 {
            self.info.start_utc = OffsetDateTime::now_utc();
        }
        self.index += samples.len() as u64;
        IqBlock {
            first_index,
            samples,
        }
    }
    fn next(&mut self, cancel: &Cancel) -> Result<ReadOutcome> {
        let deadline = Instant::now() + TIMEOUT_DURATION;
        while !cancel.is_cancelled() {
            if let Some(block) = self.pending.take() {
                return Ok(ReadOutcome::Block(block));
            }
            if Instant::now() >= deadline {
                return Err(control::TIMEOUT.into());
            }
            let received = self.udp.recv_from(&mut self.buffer);
            if cancel.is_cancelled() {
                return Ok(ReadOutcome::End);
            }
            // A tuning or routing change can arrive while UDP is blocked.
            self.control.poll()?;
            self.verify()?;
            let (n, peer) = match received {
                Ok(value) => value,
                Err(e)
                    if matches!(
                        e.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                    ) =>
                {
                    continue;
                }
                Err(e) => return Err(e.into()),
            };
            if peer.ip() != self.settings.address.ip()
                || self.buffer[..n].get(4..8) != Some(&self.id.to_be_bytes())
            {
                continue;
            }
            let packet = vita::Packet::parse(&self.buffer[..n])?;
            let samples = packet.samples(self.settings.audio, self.info.rate_hz)?;
            if let Some(prev) = self.count.replace(packet.count)
                && packet.count != (prev + 1) & 15
            {
                self.index = 0;
                // Report the gap before the first packet of the new epoch.
                // A repeated counter could be a duplicate of the previous packet.
                if packet.count != prev {
                    self.pending = Some(self.block(samples));
                }
                return Ok(ReadOutcome::Gap {
                    kind: GapKind::Discontinuity,
                    missing_samples: None,
                });
            }
            return Ok(ReadOutcome::Block(self.block(samples)));
        }
        Ok(ReadOutcome::End)
    }
}
impl IqSource for Receiver {
    fn info(&self) -> SourceInfo {
        self.info
    }
    fn is_live(&self) -> bool {
        true
    }
    fn is_audio(&self) -> bool {
        self.settings.audio
    }
    fn read_next(&mut self, cancel: &Cancel) -> Result<ReadOutcome> {
        self.next(cancel)
    }
    fn read_block(&mut self, cancel: &Cancel) -> Result<Option<IqBlock>> {
        match self.next(cancel)? {
            ReadOutcome::Block(block) => Ok(Some(block)),
            ReadOutcome::End => Ok(None),
            ReadOutcome::Gap { .. } => Err("SmartSDR packet loss. Restart capture.".into()),
        }
    }
    fn ptt_provider(&self) -> Option<Arc<dyn PttProvider>> {
        self.settings.audio.then(|| {
            Arc::new(tx::Provider(
                self.settings.clone(),
                self.info.rf_center_hz as u64,
            )) as Arc<dyn PttProvider>
        })
    }
}
impl AudioSource for Receiver {
    fn rate_hz(&self) -> u32 {
        self.info.rate_hz
    }
    fn read_audio(&mut self, cancel: &Cancel) -> Result<Option<AudioBlock>> {
        if !self.settings.audio {
            return Err(SETTINGS.into());
        }
        Ok(self.read_block(cancel)?.map(|b| AudioBlock {
            first_index: b.first_index,
            samples: b.samples.into_iter().map(|s| s.re).collect(),
        }))
    }
}
