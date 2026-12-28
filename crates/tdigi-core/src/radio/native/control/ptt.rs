//! One exclusive lease keeps RX polling off the bus while Stop might need it.
use super::*;
use crate::{
    civ::{ExpectedReply, Frame},
    radio::interfaces::{
        PttControl, PttControllerId, PttKind, PttPermit, allocate_ptt_controller_id,
    },
};
use std::sync::{
    Mutex, MutexGuard, TryLockError,
    atomic::{AtomicBool, AtomicU64, Ordering::SeqCst},
};

pub(crate) struct Shared<T: Transport> {
    radio: Mutex<Ic705<T>>,
    claimed: AtomicBool,
}

impl<T: Transport> Shared<T> {
    pub(super) fn new(radio: Ic705<T>) -> Self {
        Self {
            radio: Mutex::new(radio),
            claimed: AtomicBool::new(false),
        }
    }
    pub(super) fn receiver(&self) -> Result<Option<MutexGuard<'_, Ic705<T>>>> {
        if self.claimed.load(SeqCst) {
            return Ok(None);
        }
        let radio = self.radio.lock().map_err(|_| "CI-V control unavailable")?;
        Ok((!self.claimed.load(SeqCst)).then_some(radio))
    }
}

pub(super) struct Provider<T: Transport>(pub(super) Arc<Shared<T>>);
struct Lease<T: Transport> {
    shared: Arc<Shared<T>>,
    dial: u64,
    id: PttControllerId,
    generation: AtomicU64,
    released: AtomicBool,
}

impl<T: Transport + 'static> PttProvider for Provider<T> {
    fn acquire(&self) -> Result<Arc<dyn PttControl>> {
        Err(crate::transmit::text::BAND_UNAVAILABLE.into())
    }
    fn acquire_for_dial(&self, dial: u64) -> Result<Arc<dyn PttControl>> {
        let id = allocate_ptt_controller_id()?;
        if self.0.claimed.swap(true, SeqCst) {
            return Err("PTT controller already open".into());
        }
        let lease = Lease {
            shared: self.0.clone(),
            dial,
            id,
            generation: AtomicU64::new(0),
            released: AtomicBool::new(true),
        };
        if lease
            .lock(Instant::now() + Duration::from_secs(2))?
            .tx_active()?
        {
            return Err("radio already reports TX".into());
        }
        Ok(Arc::new(lease))
    }
}

impl<T: Transport> Lease<T> {
    fn lock(&self, deadline: Instant) -> Result<MutexGuard<'_, Ic705<T>>> {
        while Instant::now() < deadline {
            match self.shared.radio.try_lock() {
                Ok(r) => return Ok(r),
                Err(TryLockError::WouldBlock) => std::thread::sleep(Duration::from_millis(1)),
                Err(TryLockError::Poisoned(_)) => break,
            }
        }
        Err("PTT deadline elapsed; physical state unknown".into())
    }
}

fn off<T: Transport>(bus: &mut Bus<T>, deadline: Instant) {
    let frame = Frame {
        to: bus.address,
        from: civ::DEFAULT_CONTROLLER,
        body: vec![0x1c, 0, 0],
    };
    if let Ok(bytes) = frame.encode() {
        let _ = bus.transport.write_frame(&bytes, deadline);
    }
}

impl<T: Transport> Drop for Lease<T> {
    fn drop(&mut self) {
        if self.released.load(SeqCst) {
            self.shared.claimed.store(false, SeqCst)
        } else if let Ok(mut rig) = self.shared.radio.try_lock() {
            off(&mut rig.bus, Instant::now() + Duration::from_millis(100));
        }
    }
}

fn read<T: Transport>(bus: &mut Bus<T>, cmd: &[u8], deadline: Instant) -> Result<Vec<u8>> {
    let frame = bus.exchange(cmd, ExpectedReply::Data(cmd.to_vec()), deadline)?;
    Ok(frame.body[cmd.len()..].to_vec())
}

impl<T: Transport> PttControl for Lease<T> {
    fn kind(&self) -> PttKind {
        PttKind::Cat
    }
    fn prepare_key(&self) -> Result<PttPermit> {
        Ok(PttPermit {
            controller_id: self.id,
            generation: self.generation.load(SeqCst),
        })
    }
    fn key(&self, permit: PttPermit, deadline: Instant) -> Result<()> {
        let mut rig = self.lock(deadline)?;
        let bus = &mut rig.bus;
        let check = || -> Result<()> {
            if permit.controller_id != self.id
                || permit.generation != self.generation.load(SeqCst)
                || !self.released.load(SeqCst)
            {
                return Err("PTT permit invalidated".into());
            }
            Ok(())
        };
        check()?;
        // IC-705 CI-V guide pp. 7–9. Read only: never overwrite operator settings.
        if read(bus, &[0x1a, 5, 0, 0x43], deadline)? != [1]
            || read(bus, &[0x1a, 5, 1, 0x19], deadline)? != [1]
            || !matches!(read(bus, &[0x26, 0], deadline)?.as_slice(), [1, 1, 1..=3])
            || read(bus, &[0x0f], deadline)? != [0]
            || read(bus, &[0x1c, 0], deadline)? != [0]
            || civ::decode_frequency(&read(bus, &[3], deadline)?)? != self.dial
        {
            return Err(
                "Check IC-705 dial, simplex, USB-D, USB modulation and 3-minute timeout.".into(),
            );
        }
        bus.exchange_if(&[0x1c, 0, 1], ExpectedReply::Ack, deadline, || {
            check()?;
            self.released.store(false, SeqCst);
            Ok(())
        })?;
        Ok(())
    }
    fn release(&self, deadline: Instant) -> Result<()> {
        self.generation.fetch_add(1, SeqCst);
        let mut rig = self.lock(deadline)?;
        let bus = &mut rig.bus;
        // Leave time to send OFF directly if the session loses the ACK.
        let reserve =
            (deadline.saturating_duration_since(Instant::now()) / 2).min(Duration::from_millis(50));
        if bus.set_before(&[0x1c, 0, 0], deadline - reserve).is_err() {
            off(bus, deadline);
            return Err("PTT release unverified; physical state unknown".into());
        }
        if read(bus, &[0x1c, 0], deadline)? != [0] {
            return Err("PTT release unverified; physical state unknown".into());
        }
        self.released.store(true, SeqCst);
        Ok(())
    }
}
