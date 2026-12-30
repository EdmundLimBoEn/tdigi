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

pub(super) enum Receiver {
    Icom,
    Xiegu,
}

pub(super) struct Profile {
    pub receiver: Receiver,
    checks: &'static [(&'static [u8], &'static [u8])],
    ack: ExpectedReply,
    rts: bool,
    filters: &'static [u8],
    warning: &'static str,
}

const PROFILES: &[(Model, Profile)] = &[
    (
        Model::Ic705,
        Profile {
            receiver: Receiver::Icom,
            // IC-705 CI-V guide pp. 7–9. Verify timeout and modulation.
            checks: &[(&[0x1a, 5, 0, 0x43], &[1]), (&[0x1a, 5, 1, 0x19], &[1])],
            ack: ExpectedReply::Ack,
            rts: false,
            filters: &[1, 2, 3],
            warning: "Check IC-705 dial, simplex, USB-D, USB modulation and 3-minute timeout.",
        },
    ),
    (
        Model::XieguG90,
        Profile {
            receiver: Receiver::Xiegu,
            checks: &[],
            ack: ExpectedReply::AckOrEcho,
            rts: true,
            filters: &[1],
            warning: "Check G90 dial, simplex and USB-D.",
        },
    ),
];

pub(super) fn profile(model: Model) -> Option<&'static Profile> {
    PROFILES
        .iter()
        .find(|(id, _)| *id == model)
        .map(|(_, profile)| profile)
}

pub(crate) struct Shared<T: Transport> {
    profile: &'static Profile,
    radio: Mutex<Portable<T>>,
    claimed: AtomicBool,
}

impl<T: Transport> Shared<T> {
    pub(super) fn new(radio: Portable<T>, profile: &'static Profile) -> Self {
        Self {
            profile,
            radio: Mutex::new(radio),
            claimed: AtomicBool::new(false),
        }
    }
    pub(super) fn receiver(&self) -> Result<Option<MutexGuard<'_, Portable<T>>>> {
        if self.claimed.load(SeqCst) {
            return Ok(None);
        }
        let radio = self.radio.lock().map_err(|_| "CI-V control unavailable")?;
        Ok((!self.claimed.load(SeqCst)).then_some(radio))
    }
}

pub(super) struct Provider<T: Transport>(pub(super) Arc<Shared<T>>);
struct Lease<T: PttTransport> {
    kind: PttKind,
    shared: Arc<Shared<T>>,
    dial: u64,
    id: PttControllerId,
    generation: AtomicU64,
    released: AtomicBool,
}

impl<T: PttTransport + 'static> PttProvider for Provider<T> {
    fn acquire(&self) -> Result<Arc<dyn PttControl>> {
        Err(crate::transmit::text::BAND_UNAVAILABLE.into())
    }
    fn acquire_for_dial(&self, dial: u64) -> Result<Arc<dyn PttControl>> {
        self.lease(dial, PttKind::Cat)
    }
    fn acquire_rts_for_dial(&self, dial: u64) -> Result<Arc<dyn PttControl>> {
        if !self.0.profile.rts {
            return Err(crate::transmit::text::PTT_UNAVAILABLE.into());
        }
        self.lease(dial, PttKind::SerialRts)
    }
}

impl<T: PttTransport + 'static> Provider<T> {
    fn lease(&self, dial: u64, kind: PttKind) -> Result<Arc<dyn PttControl>> {
        let id = allocate_ptt_controller_id()?;
        if self.0.claimed.swap(true, SeqCst) {
            return Err("PTT controller already open".into());
        }
        let lease = Lease {
            kind,
            shared: self.0.clone(),
            dial,
            id,
            generation: AtomicU64::new(0),
            released: AtomicBool::new(true),
        };
        let deadline = Instant::now() + Duration::from_secs(2);
        if read(lease.lock(deadline)?.bus(), &[0x1c, 0], deadline)? != [0] {
            return Err("radio already reports TX".into());
        }
        Ok(Arc::new(lease))
    }
}

impl<T: PttTransport> Lease<T> {
    fn lock(&self, deadline: Instant) -> Result<MutexGuard<'_, Portable<T>>> {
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

impl<T: PttTransport> Drop for Lease<T> {
    fn drop(&mut self) {
        if self.released.load(SeqCst) {
            self.shared.claimed.store(false, SeqCst)
        } else if let Ok(mut rig) = self.shared.radio.try_lock() {
            if self.kind == PttKind::SerialRts {
                let _ = rig.bus().transport.set_line(self.kind, false);
            } else {
                off(rig.bus(), Instant::now() + Duration::from_millis(100));
            }
        }
    }
}

fn read<T: Transport>(bus: &mut Bus<T>, cmd: &[u8], deadline: Instant) -> Result<Vec<u8>> {
    let frame = bus.exchange(cmd, ExpectedReply::Data(cmd.to_vec()), deadline)?;
    Ok(frame.body[cmd.len()..].to_vec())
}

impl<T: PttTransport> PttControl for Lease<T> {
    fn kind(&self) -> PttKind {
        self.kind
    }
    fn prepare_key(&self) -> Result<PttPermit> {
        Ok(PttPermit {
            controller_id: self.id,
            generation: self.generation.load(SeqCst),
        })
    }
    fn key(&self, permit: PttPermit, deadline: Instant) -> Result<()> {
        self.key_with_cancel(permit, deadline, &Cancel::new())
    }
    fn key_with_cancel(&self, permit: PttPermit, deadline: Instant, cancel: &Cancel) -> Result<()> {
        let mut rig = self.lock(deadline)?;
        let bus = rig.bus();
        let profile = self.shared.profile;
        let check = || -> Result<()> {
            if cancel.is_cancelled()
                || permit.controller_id != self.id
                || permit.generation != self.generation.load(SeqCst)
                || !self.released.load(SeqCst)
            {
                return Err("PTT permit invalidated".into());
            }
            Ok(())
        };
        check()?;
        for &(command, expected) in profile.checks {
            if read(bus, command, deadline)? != expected {
                return Err(profile.warning.into());
            }
        }
        if !matches!(read(bus, &[0x26, 0], deadline)?.as_slice(), [1, 1, filter] if profile.filters.contains(filter))
            || read(bus, &[0x0f], deadline)? != [0]
            || read(bus, &[0x1c, 0], deadline)? != [0]
            || civ::decode_frequency(&read(bus, &[3], deadline)?)? != self.dial
        {
            return Err(profile.warning.into());
        }
        let commit = || {
            check()?;
            if Instant::now() >= deadline {
                return Err("PTT deadline elapsed".into());
            }
            self.released.store(false, SeqCst);
            Ok(())
        };
        if self.kind == PttKind::SerialRts {
            commit()?;
            bus.transport.set_line(self.kind, true)?;
            if Instant::now() >= deadline {
                return Err("PTT deadline elapsed; physical state unknown".into());
            }
        } else {
            bus.exchange_if(&[0x1c, 0, 1], profile.ack.clone(), deadline, commit)?;
        }
        Ok(())
    }
    fn release(&self, deadline: Instant) -> Result<()> {
        self.generation.fetch_add(1, SeqCst);
        let mut rig = self.lock(deadline)?;
        let bus = rig.bus();
        let profile = self.shared.profile;
        // Leave time to send OFF directly if the session loses the ACK.
        let reserve =
            (deadline.saturating_duration_since(Instant::now()) / 2).min(Duration::from_millis(50));
        if self.kind == PttKind::SerialRts {
            bus.transport.set_line(self.kind, false)?;
        } else if bus
            .exchange(&[0x1c, 0, 0], profile.ack.clone(), deadline - reserve)
            .is_err()
        {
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
