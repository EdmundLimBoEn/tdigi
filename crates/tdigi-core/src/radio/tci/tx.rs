use super::{
    stream::{AUDIO, CHRONO, Frame, TX, check_counter},
    *,
};
use crate::radio::interfaces::{
    PttControl, PttControllerId, PttKind, PttPermit, TxAudioSink, TxAudioStop,
    allocate_ptt_controller_id,
};
use std::sync::{
    Arc, Mutex, MutexGuard, TryLockError,
    atomic::{AtomicU64, Ordering},
};

const UNSAFE: &str =
    "TCI transmit unavailable. Check the dial, USB or DIGU mode, split, XIT and TX permission.";
const STOPPED: &str = "TCI transmission stopped.";
const RELEASE: &str = "TCI release not confirmed. Check PTT on the radio.";

struct Session {
    socket: Option<Client>,
    unconfirmed: bool,
}
pub struct Transmitter {
    settings: Settings,
    dial: u64,
    id: PttControllerId,
    generation: AtomicU64,
    stop: Cancel,
    session: Mutex<Session>,
}

impl Transmitter {
    pub fn new(settings: Settings, dial: u64) -> Result<Arc<Self>> {
        settings.validate()?;
        Ok(Arc::new(Self {
            settings,
            dial,
            id: allocate_ptt_controller_id()?,
            generation: AtomicU64::new(0),
            stop: Cancel::new(),
            session: Mutex::new(Session {
                socket: None,
                unconfirmed: false,
            }),
        }))
    }
    fn lock(&self, end: Instant) -> Result<MutexGuard<'_, Session>> {
        loop {
            if Instant::now() >= end {
                return Err(RELEASE.into());
            }
            match self.session.try_lock() {
                Ok(s) => return Ok(s),
                Err(TryLockError::WouldBlock) => thread::sleep(Duration::from_millis(1)),
                Err(TryLockError::Poisoned(e)) => return Ok(e.into_inner()),
            }
        }
    }
    fn verify(&self, state: &State) -> Result<()> {
        if state.vfo != Some(self.dial)
            || !matches!(state.mode.as_deref(), Some("USB" | "DIGU"))
            || state.split != Some(false)
            || state.xit != Some(false)
            || state.receive_only != Some(false)
            || state.tx_enabled != Some(true)
        {
            return Err(UNSAFE.into());
        }
        Ok(())
    }
    fn prepare(&self, end: Instant) -> Result<Client> {
        let mut client = Client::dial(self.settings, &self.stop, end)?;
        let rx = client.rx;
        if client.state.ptt == Some(true) || client.state.receive_only == Some(true) {
            return Err(UNSAFE.into());
        }
        // Require fresh responses before keying. Some hosts only announce
        // TX_ENABLE during initialization and when permission changes.
        client.state.ptt = None;
        client.state.xit = None;
        client.state.split = None;
        client.state.mode = None;
        client.state.vfo = None;
        client.start(Stream::Audio, 12000)?;
        client.command("TX_STREAM_AUDIO_BUFFERING:50;".into())?;
        for name in [
            "SPLIT_ENABLE",
            "XIT_ENABLE",
            "TX_ENABLE",
            "TRX",
            "MODULATION",
        ] {
            client.command(format!("{name}:{rx};"))?;
        }
        client.command(format!("VFO:{rx},0;"))?;
        // Without an active audio stream TRX may select the microphone.
        let mut audio = false;
        loop {
            if let Some(bytes) = client.event(&self.stop, end)? {
                let frame = Frame::parse(&bytes)?;
                if frame.kind == AUDIO && frame.rx == rx {
                    if frame.channels != 1 || frame.format != 3 || frame.rate != 12000 {
                        return Err(FRAME.into());
                    }
                    frame.samples()?;
                    audio = true;
                }
            }
            let s = &client.state;
            if s.ptt == Some(true) || s.receive_only == Some(true) {
                return Err(UNSAFE.into());
            }
            if audio
                && s.ptt.is_some()
                && s.split.is_some()
                && s.xit.is_some()
                && s.tx_enabled.is_some()
                && s.mode.is_some()
                && s.vfo.is_some()
            {
                self.verify(s)?;
                return Ok(client);
            }
        }
    }
    fn valid(&self, permit: PttPermit) -> bool {
        permit.controller_id == self.id
            && permit.generation == self.generation.load(Ordering::SeqCst)
            && !self.stop.is_cancelled()
    }
    fn pump(&self, samples: &[f32], cancel: &Cancel, end: Instant) -> Result<Duration> {
        let mut pos = 0;
        let mut count = None;
        // Discard clocks queued during the controller's PTT lead time.
        {
            let mut session = self.lock(end)?;
            let client = session.socket.as_mut().ok_or(STOPPED)?;
            client.state.ptt = None;
            client.command(format!("TRX:{};", client.rx))?;
        }
        let mut timeout = end.min(Instant::now() + Duration::from_millis(500));
        loop {
            check_budget(cancel, timeout)?;
            check_budget(&self.stop, timeout)?;
            let mut session = self.lock(timeout)?;
            let client = session.socket.as_mut().ok_or(STOPPED)?;
            let data = client.event(cancel, timeout)?;
            self.verify(&client.state)?;
            match client.state.ptt {
                None => continue,
                Some(false) => return Err(STOPPED.into()),
                _ => (),
            }
            let Some(bytes) = data else { continue };
            let frame = Frame::parse(&bytes)?;
            if frame.kind != CHRONO || frame.rx != client.rx {
                continue;
            }
            if frame.rate != 12000 || frame.format != 3 || frame.channels != 1 {
                return Err(FRAME.into());
            }
            check_counter(&mut count, frame.count)?;
            let mut packet = bytes[..64].to_vec();
            packet[24..28].copy_from_slice(&TX.to_le_bytes());
            let n = frame.len.min(samples.len() - pos);
            for value in &samples[pos..pos + n] {
                packet.extend(value.to_le_bytes());
            }
            packet.resize(64 + 4 * frame.len, 0);
            check_budget(cancel, timeout)?;
            check_budget(&self.stop, timeout)?;
            client.send(Message::binary(packet))?;
            pos += n;
            if pos == samples.len() {
                return Ok(Duration::from_secs_f64(n as f64 / 12000.) + Duration::from_millis(50));
            }
            timeout = end.min(Instant::now() + Duration::from_millis(500));
        }
    }
}

impl PttControl for Transmitter {
    fn kind(&self) -> PttKind {
        PttKind::Cat
    }
    fn prepare_key(&self) -> Result<PttPermit> {
        if self.stop.is_cancelled() {
            return Err(STOPPED.into());
        }
        Ok(PttPermit {
            controller_id: self.id,
            generation: self.generation.load(Ordering::SeqCst),
        })
    }
    fn key(&self, permit: PttPermit, end: Instant) -> Result<()> {
        self.key_with_cancel(permit, end, &Cancel::new())
    }
    fn key_with_cancel(&self, permit: PttPermit, end: Instant, cancel: &Cancel) -> Result<()> {
        if cancel.is_cancelled() || !self.valid(permit) {
            return Err(STOPPED.into());
        }
        let client = self.prepare(end)?;
        {
            let mut session = self.lock(end)?;
            if cancel.is_cancelled() || !self.valid(permit) || session.unconfirmed {
                return Err(STOPPED.into());
            }
            session.unconfirmed = true;
            let client = session.socket.insert(client);
            client.state.ptt = None;
            client.command(format!("TRX:{},true,tci;", client.rx))?;
        }
        loop {
            let mut session = self.lock(end)?;
            if cancel.is_cancelled() || !self.valid(permit) {
                return Err(STOPPED.into());
            }
            let client = session.socket.as_mut().ok_or(STOPPED)?;
            client.event(&self.stop, end)?;
            self.verify(&client.state)?;
            if client.state.ptt == Some(true) {
                return Ok(());
            }
        }
    }
    fn release(&self, end: Instant) -> Result<()> {
        self.generation.fetch_add(1, Ordering::SeqCst);
        let mut session = self.lock(end)?;
        if !session.unconfirmed {
            return Ok(());
        }
        let cancel = Cancel::new();
        // A retry after transport loss must use a new WebSocket.
        let mut client = match session.socket.take() {
            Some(c) => c,
            None => Client::dial(self.settings, &cancel, end)?,
        };
        client.state.ptt = None;
        client.command(format!("TRX:{},false;", client.rx))?;
        client.command(format!("TRX:{};", client.rx))?;
        client
            .wait(&cancel, end, |s| s.ptt == Some(false))
            .map_err(|_| RELEASE)?;
        session.unconfirmed = false;
        Ok(())
    }
}
impl TxAudioStop for Transmitter {
    fn stop(&self, end: Instant) -> Result<()> {
        self.stop.cancel();
        self.release(end)
    }
}

pub struct Output {
    tx: Arc<Transmitter>,
    drain: Option<Instant>,
}
impl Transmitter {
    pub fn output(self: &Arc<Self>) -> Output {
        Output {
            tx: self.clone(),
            drain: None,
        }
    }
}
impl TxAudioSink for Output {
    fn rate_hz(&self) -> u32 {
        12000
    }
    fn stop_handle(&self) -> Arc<dyn TxAudioStop> {
        self.tx.clone()
    }
    fn write_audio(&mut self, samples: &[f32], cancel: &Cancel, end: Instant) -> Result<()> {
        if samples.is_empty() || samples.iter().any(|x| !x.is_finite() || x.abs() > 1.) {
            return Err(FRAME.into());
        }
        let delay = self.tx.pump(samples, cancel, end)?;
        self.drain = Some(Instant::now() + delay);
        Ok(())
    }
    fn finish(&mut self, cancel: &Cancel, end: Instant) -> Result<()> {
        let until = self.drain.ok_or(STOPPED)?;
        loop {
            check_budget(cancel, end)?;
            check_budget(&self.tx.stop, end)?;
            if Instant::now() >= until {
                return Ok(());
            }
            let mut session = self.tx.lock(end)?;
            let client = session.socket.as_mut().ok_or(STOPPED)?;
            client.event(cancel, end)?;
            self.tx.verify(&client.state)?;
            if client.state.ptt != Some(true) {
                return Err(STOPPED.into());
            }
        }
    }
    fn abort(&mut self, end: Instant) -> Result<()> {
        self.tx.stop(end)
    }
}
