//! Single-DDC Metis/HL2 and OpenHPSDR v4.4. All ports share the discovery socket.
use super::{Driver, INVALID_DRIVER, Manifest, SampleRates, VendorDriver};
use crate::{
    Cancel, Cancelled, Result,
    config::{DriverSettings, Source},
    radio::{
        CentreProvenance, RetuneOutcome, TuningCapability, TuningRange, interfaces::PttProvider,
    },
    source::{GapKind, IqBlock, IqSource, ReadOutcome, SourceInfo},
};
use num_complex::Complex32;
use serde::{Deserialize, Serialize};
use std::{
    io::ErrorKind,
    net::{SocketAddrV4, UdpSocket},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use time::OffsetDateTime;
mod tx;
mod wire;
pub use tx::Waveform;
#[cfg(test)]
mod tests;

const DDC0_PORT_OFFSET: u16 = 11;

pub(super) const DRIVER: Driver = Driver {
    manifest: Manifest {
        id: "openhpsdr",
        label: "OpenHPSDR / Hermes-Lite 2 / ANAN",
        enabled: true,
        visible: true,
        live: true,
        generic_settings: true,
        rx_iq: true,
        rx_audio: false,
        cat: false,
        ptt_kinds: &["network"],
        tx_audio: false,
        tx_iq: true,
        sample_rates: SampleRates::DeviceDependent,
        vendor_driver: VendorDriver::No,
    },
    validate: Some(|s| settings(s).map(|_| ())),
    open,
};

#[derive(Serialize, Deserialize, Clone, Copy)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    pub endpoint: SocketAddrV4,
    pub protocol: u8,
    #[serde(default)]
    pub attenuation_db: u8,
    #[serde(default)]
    pub drive: u8,
}
impl Settings {
    pub fn source(self, rate: u32, freq_hz: i64) -> Source {
        Source::Driver {
            driver: DRIVER.manifest.id.into(),
            rate,
            freq_hz,
            settings: DriverSettings(serde_json::json!(self)),
        }
    }
}
fn settings(source: &Source) -> Result<(Settings, SourceInfo)> {
    let Source::Driver {
        driver,
        settings,
        rate,
        freq_hz,
    } = source
    else {
        return Err(INVALID_DRIVER.into());
    };
    let s: Settings = serde_json::from_value(settings.0.clone()).map_err(|_| INVALID_DRIVER)?;
    let ip = s.endpoint.ip();
    if driver != DRIVER.manifest.id
        || !matches!(s.protocol, 1 | 2)
        || ip.is_unspecified()
        || ip.is_multicast()
        || ip.is_broadcast()
        || s.endpoint.port() == 0
        || (s.protocol == 2 && s.endpoint.port() > u16::MAX - DDC0_PORT_OFFSET)
        || s.attenuation_db > 31
        || !matches!(rate, 48000 | 96000 | 192000 | 384000)
        || !(1..=60_000_000).contains(freq_hz)
    {
        return Err(INVALID_DRIVER.into());
    }
    Ok((
        s,
        SourceInfo {
            rate_hz: *rate,
            rf_center_hz: *freq_hz,
            start_utc: OffsetDateTime::now_utc(),
        },
    ))
}

fn check_receive(cancel: &Cancel, until: Instant) -> Result<()> {
    if cancel.is_cancelled() {
        return Err(Cancelled.into());
    }
    if Instant::now() >= until {
        return Err("OpenHPSDR timed out. Check the address and protocol.".into());
    }
    Ok(())
}

fn receive(
    socket: &UdpSocket,
    peer: SocketAddrV4,
    buf: &mut [u8],
    cancel: &Cancel,
    until: Instant,
) -> Result<usize> {
    loop {
        check_receive(cancel, until)?;
        match socket.recv_from(buf) {
            Ok((len, addr)) if addr == peer.into() => return Ok(len),
            Ok(_) => continue,
            Err(e)
                if matches!(
                    e.kind(),
                    ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted
                ) =>
            {
                continue;
            }
            Err(e) => return Err(e.into()),
        }
    }
}

struct Receiver {
    socket: UdpSocket,
    peer: SocketAddrV4,
    info: SourceInfo,
    link: Arc<Mutex<wire::Link>>,
    expected: Option<u32>,
    pending: Option<Vec<Complex32>>,
    index: u64,
}
fn open(source: Source, cancel: &Cancel) -> Result<Box<dyn IqSource>> {
    let (settings, info) = settings(&source)?;
    if cancel.is_cancelled() {
        return Err(Cancelled.into());
    }
    let socket = UdpSocket::bind("0.0.0.0:0")?;
    socket.set_read_timeout(Some(Duration::from_millis(40)))?;
    socket.set_write_timeout(Some(Duration::from_millis(10)))?;
    let mut link = wire::Link::discover(socket.try_clone()?, settings, info, cancel)?;
    let peer = link.destination(if settings.protocol == 1 {
        0
    } else {
        DDC0_PORT_OFFSET
    });
    link.start()?;
    let mut rx = Receiver {
        socket,
        peer,
        info,
        link: Arc::new(Mutex::new(link)),
        expected: None,
        pending: None,
        index: 0,
    };
    rx.prime(cancel)?;
    Ok(Box::new(rx))
}
impl Receiver {
    fn prime(&mut self, cancel: &Cancel) -> Result<()> {
        let (_, data) = self.packet(cancel)?;
        self.pending = Some(data);
        self.info.start_utc = OffsetDateTime::now_utc();
        Ok(())
    }
    fn packet(&mut self, cancel: &Cancel) -> Result<(Option<u32>, Vec<Complex32>)> {
        let mut buf = [0; 1500];
        let until = Instant::now() + Duration::from_secs(2);
        loop {
            let len = receive(&self.socket, self.peer, &mut buf, cancel, until)?;
            let mut link = self.link.lock().unwrap();
            let Some((seq, data)) = link.decode(&buf[..len])? else {
                continue;
            };
            let lost = seq.wrapping_sub(self.expected.unwrap_or(seq));
            if lost > i32::MAX as u32 {
                continue;
            }
            self.expected = Some(seq.wrapping_add(1));
            link.heartbeat()?;
            return Ok(((lost != 0).then_some(lost), data));
        }
    }
}
impl IqSource for Receiver {
    fn info(&self) -> SourceInfo {
        self.info
    }
    fn is_live(&self) -> bool {
        true
    }
    fn centre_provenance(&self) -> CentreProvenance {
        CentreProvenance::Requested
    }
    fn tuning_capability(&self) -> TuningCapability {
        TuningCapability::RequestedOnly(vec![TuningRange {
            minimum_hz: 1,
            maximum_hz: 60_000_000,
            step_hz: 1,
        }])
    }
    fn set_rx_center(&mut self, hz: i64, cancel: &Cancel) -> Result<RetuneOutcome> {
        if cancel.is_cancelled() {
            return Err(Cancelled.into());
        }
        let queued = self.link.lock().unwrap().retune(hz, self.peer, cancel)?;
        let pending = self
            .pending
            .take()
            .map_or(0, |samples| samples.len() as u64);
        self.index = 0;
        self.info.rf_center_hz = hz;
        let mut discarded = 0;
        while discarded < self.info.rate_hz / 10 {
            discarded += self.packet(cancel)?.1.len() as u32;
        }
        self.prime(cancel)?;
        Ok(RetuneOutcome {
            info: self.info,
            provenance: CentreProvenance::Requested,
            discarded_samples: queued + pending + u64::from(discarded),
        })
    }
    fn ptt_provider(&self) -> Option<Arc<dyn PttProvider>> {
        Some(Arc::new(tx::Provider(self.link.clone())))
    }
    fn read_next(&mut self, cancel: &Cancel) -> Result<ReadOutcome> {
        if cancel.is_cancelled() {
            return Ok(ReadOutcome::End);
        }
        let samples = if let Some(data) = self.pending.take() {
            data
        } else {
            let (lost, data) = match self.packet(cancel) {
                Err(e) if e.is::<Cancelled>() => return Ok(ReadOutcome::End),
                result => result?,
            };
            if let Some(n) = lost {
                self.index = 0;
                let missing_samples = (self.peer == self.link.lock().unwrap().settings.endpoint)
                    .then_some(u64::from(n) * 126);
                self.pending = Some(data);
                self.info.start_utc = OffsetDateTime::now_utc();
                return Ok(ReadOutcome::Gap {
                    kind: GapKind::Discontinuity,
                    missing_samples,
                });
            }
            data
        };
        let first_index = self.index;
        self.index += samples.len() as u64;
        Ok(ReadOutcome::Block(IqBlock {
            first_index,
            samples,
        }))
    }
    fn read_block(&mut self, cancel: &Cancel) -> Result<Option<IqBlock>> {
        match self.read_next(cancel)? {
            ReadOutcome::Block(b) => Ok(Some(b)),
            ReadOutcome::End => Ok(None),
            ReadOutcome::Gap { .. } => Err("OpenHPSDR lost IQ samples.".into()),
        }
    }
}
impl Drop for Receiver {
    fn drop(&mut self) {
        self.link.lock().unwrap().stop()
    }
}
