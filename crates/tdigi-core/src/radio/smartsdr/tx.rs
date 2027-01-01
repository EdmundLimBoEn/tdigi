use super::*;
use crate::radio::interfaces::{
    PttControl, PttControllerId, PttKind, PttPermit, RadioTx, TxAudioSink, TxAudioStop,
    allocate_ptt_controller_id,
};
use std::{
    sync::{
        Mutex, MutexGuard, TryLockError,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    thread,
};

const INHIBIT: &str = "SmartSDR transmit unavailable. Check the TX slice, dial, DAX and interlock.";
const STOP: &str = "SmartSDR audio stopped or late. Check the radio.";
pub(super) struct Provider(pub Settings, pub u64);

impl PttProvider for Provider {
    fn acquire(&self) -> Result<Arc<dyn PttControl>> {
        Err(INHIBIT.into())
    }
    fn acquire_audio(&self, dial: u64, samples: &[f32]) -> Result<RadioTx> {
        self.acquire_audio_with_clock(dial, samples, Instant::now)
    }
}

impl Provider {
    pub(super) fn acquire_audio_with_clock(
        &self,
        dial: u64,
        samples: &[f32],
        now: impl Fn() -> Instant + Send + 'static,
    ) -> Result<RadioTx> {
        if dial != self.1 {
            return Err(INHIBIT.into());
        }
        let converted = crate::transmit::resample::for_device(samples, 48000)?;
        let settings = &self.0;
        let udp = settings.udp()?;
        udp.connect((settings.address.ip(), 4991))?;
        udp.set_nonblocking(true)?;
        let mut c = Control::connect(
            settings.address,
            settings.slice,
            settings.client_id.as_deref(),
        )?;
        c.setup(&udp, "dax_tx", settings.channel)?;
        c.subscribe_radio()?;
        c.command("sub tx all")?;
        let id = c.create()?;
        c.command(&format!("stream set 0x{id:08X} tx=1"))?;
        let ptt = Arc::new(Key {
            control: Mutex::new(c),
            dial,
            channel: settings.channel,
            id: allocate_ptt_controller_id()?,
            generation: AtomicU64::new(0),
            attempted: AtomicBool::new(false),
            keyed: AtomicBool::new(false),
            stopped: AtomicBool::new(false),
        });
        let audio = Box::new(Audio {
            now,
            udp,
            id,
            ptt: ptt.clone(),
            original: samples.to_vec(),
            converted,
            finish: None,
        });
        Ok(RadioTx { ptt, audio })
    }
}

struct Key {
    control: Mutex<Control>,
    dial: u64,
    channel: u8,
    id: PttControllerId,
    generation: AtomicU64,
    attempted: AtomicBool,
    keyed: AtomicBool,
    stopped: AtomicBool,
}
impl Key {
    fn lock(&self, deadline: Instant) -> Result<MutexGuard<'_, Control>> {
        while Instant::now() < deadline {
            match self.control.try_lock() {
                Ok(guard) => return Ok(guard),
                Err(TryLockError::Poisoned(err)) => return Ok(err.into_inner()),
                Err(TryLockError::WouldBlock) => thread::sleep(Duration::from_millis(1)),
            }
        }
        Err(control::TIMEOUT.into())
    }
    fn check(&self, c: &Control) -> Result<()> {
        let s = &c.status;
        if self.stopped.load(Ordering::Acquire)
            || !s.tx
            || !s.xit_off
            || s.frequency != Some(self.dial)
            || s.tx_freq != Some(self.dial)
            || s.dax != Some(self.channel)
            || !s.tx_dax
            || !s.stream_tx
            || !matches!(s.mode.as_deref(), Some("DIGU" | "USB"))
        {
            return Err(INHIBIT.into());
        }
        Ok(())
    }
    fn wait(c: &mut Control, on: bool, deadline: Instant) -> Result<()> {
        loop {
            let state = c.status.interlock.as_str();
            let reached = if on {
                state == "TRANSMITTING"
            } else {
                c.status.receiving()
            };
            if reached {
                return Ok(());
            }
            if on && matches!(state, "TIMEOUT" | "TX_FAULT" | "NOT_READY") {
                return Err(INHIBIT.into());
            }
            thread::sleep(Duration::from_millis(3));
            c.until("ping", deadline)?;
        }
    }
}
impl PttControl for Key {
    fn kind(&self) -> PttKind {
        PttKind::Cat
    }
    fn prepare_key(&self) -> Result<PttPermit> {
        if self.stopped.load(Ordering::Acquire) {
            return Err(STOP.into());
        }
        Ok(PttPermit {
            controller_id: self.id,
            generation: self.generation.load(Ordering::Acquire),
        })
    }
    fn key(&self, permit: PttPermit, deadline: Instant) -> Result<()> {
        self.key_with_cancel(permit, deadline, &Cancel::new())
    }
    fn key_with_cancel(&self, permit: PttPermit, deadline: Instant, cancel: &Cancel) -> Result<()> {
        let mut c = self.lock(deadline)?;
        if cancel.is_cancelled() {
            return Err(STOP.into());
        }
        c.until("ping", deadline)?;
        self.check(&c)?;
        if cancel.is_cancelled()
            || c.status.interlock != "READY"
            || permit.controller_id != self.id
            || self.generation.load(Ordering::Acquire) != permit.generation
            || self.attempted.swap(true, Ordering::AcqRel)
        {
            return Err(INHIBIT.into());
        }
        c.status.interlock.clear();
        c.until("xmit 1", deadline)?;
        Self::wait(&mut c, true, deadline)?;
        self.check(&c)?;
        self.keyed.store(true, Ordering::Release);
        Ok(())
    }
    fn release(&self, deadline: Instant) -> Result<()> {
        self.generation.fetch_add(1, Ordering::AcqRel);
        if self.attempted.load(Ordering::Acquire) {
            self.mute();
        }
        let mut c = self.lock(deadline)?;
        // Controller initialization also releases PTT, before the first permit.
        if self.attempted.load(Ordering::Acquire) {
            self.mute();
            c.status.interlock.clear();
            c.until("xmit 0", deadline)?;
            Self::wait(&mut c, false, deadline)?;
            self.attempted.store(false, Ordering::Release);
        }
        Ok(())
    }
}
impl Drop for Key {
    fn drop(&mut self) {
        if self.attempted.load(Ordering::Acquire) {
            let _ = self.release(Instant::now() + Duration::from_millis(300));
        }
    }
}
impl TxAudioStop for Key {
    fn mute(&self) {
        self.stopped.store(true, Ordering::Release);
        self.keyed.store(false, Ordering::Release);
    }
    fn stop(&self, deadline: Instant) -> Result<()> {
        self.mute();
        self.release(deadline)
    }
}
struct Audio<C> {
    now: C,
    udp: UdpSocket,
    id: u32,
    ptt: Arc<Key>,
    original: Vec<f32>,
    converted: Vec<f32>,
    finish: Option<Instant>,
}
impl<C: Fn() -> Instant> Audio<C> {
    fn wait(&self, when: Instant, cancel: &Cancel, deadline: Instant) -> Result<()> {
        loop {
            let now = (self.now)();
            if cancel.is_cancelled()
                || self.ptt.stopped.load(Ordering::Acquire)
                || now >= deadline
                || now > when + Duration::from_millis(25)
            {
                return Err(STOP.into());
            }
            if now >= when {
                return Ok(());
            }
            thread::sleep((when - now).min(Duration::from_millis(2)));
        }
    }
}
impl<C: Fn() -> Instant + Send> TxAudioSink for Audio<C> {
    fn rate_hz(&self) -> u32 {
        12000
    }
    fn stop_handle(&self) -> Arc<dyn TxAudioStop> {
        self.ptt.clone()
    }
    fn write_audio(&mut self, samples: &[f32], cancel: &Cancel, deadline: Instant) -> Result<()> {
        if !self.ptt.keyed.load(Ordering::Acquire)
            || samples != self.original
            || self.finish.is_some()
        {
            return Err(STOP.into());
        }
        let start = (self.now)();
        for (i, chunk) in self.converted.chunks(128).enumerate() {
            self.wait(
                start + Duration::from_secs_f64((i * 128) as f64 / 48000.0),
                cancel,
                deadline,
            )?;
            let data = vita::encode(self.id, i as u8, chunk)?;
            let mut c = self.ptt.lock(deadline)?;
            c.poll()?;
            self.ptt.check(&c)?;
            if c.status.interlock != "TRANSMITTING" || self.udp.send(&data)? != data.len() {
                return Err(STOP.into());
            }
        }
        self.finish = Some(start + Duration::from_secs_f64(self.converted.len() as f64 / 48000.0));
        Ok(())
    }
    fn finish(&mut self, cancel: &Cancel, deadline: Instant) -> Result<()> {
        self.wait(self.finish.ok_or(STOP)?, cancel, deadline)?;
        let mut c = self.ptt.lock(deadline)?;
        c.poll()?;
        self.ptt.check(&c)?;
        if c.status.interlock != "TRANSMITTING" {
            return Err(STOP.into());
        }
        Ok(())
    }
    fn abort(&mut self, deadline: Instant) -> Result<()> {
        self.ptt.stop(deadline)
    }
}
