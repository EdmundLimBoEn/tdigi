use super::{Rpc, valid_address};
use crate::{
    Cancel, Result,
    radio::interfaces::{
        PttControl, PttControllerId, PttKind, PttPermit, allocate_ptt_controller_id,
    },
};
use std::{
    net::SocketAddr,
    sync::{
        Mutex, MutexGuard, TryLockError,
        atomic::{AtomicU64, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

pub struct FlrigPtt {
    address: SocketAddr,
    dial: u64,
    id: PttControllerId,
    generation: AtomicU64,
    operation: Mutex<()>,
}

impl FlrigPtt {
    pub fn for_dial(address: SocketAddr, dial: u64) -> Result<Self> {
        if !valid_address(address) {
            return Err(crate::transmit::text::INVALID_PTT_ADDRESS.into());
        }
        Ok(Self {
            address,
            dial,
            id: allocate_ptt_controller_id()?,
            generation: AtomicU64::new(0),
            operation: Mutex::new(()),
        })
    }
    fn lock(&self, deadline: Instant) -> Result<MutexGuard<'_, ()>> {
        while Instant::now() < deadline {
            match self.operation.try_lock() {
                Ok(guard) => return Ok(guard),
                Err(TryLockError::Poisoned(error)) => return Ok(error.into_inner()),
                Err(TryLockError::WouldBlock) => thread::sleep(Duration::from_millis(2)),
            }
        }
        Err("PTT control timed out".into())
    }
    fn check(&self, permit: PttPermit) -> Result<()> {
        if permit != self.prepare_key()? {
            return Err("PTT key superseded".into());
        }
        Ok(())
    }
    fn switch(&self, rpc: &Rpc, permit: Option<PttPermit>) -> Result<()> {
        let on = permit.is_some();
        // Stop can arrive while the fresh PTT socket is connecting.
        rpc.set_flag("set_ptt", on, || permit.map_or(Ok(()), |p| self.check(p)))?;
        if rpc.flag("get_ptt")? != on {
            return Err("flrig did not confirm PTT.".into());
        }
        Ok(())
    }
}

impl PttControl for FlrigPtt {
    fn kind(&self) -> PttKind {
        PttKind::Cat
    }
    fn prepare_key(&self) -> Result<PttPermit> {
        Ok(PttPermit {
            controller_id: self.id,
            generation: self.generation.load(Ordering::Acquire),
        })
    }
    fn key(&self, permit: PttPermit, deadline: Instant) -> Result<()> {
        self.key_with_cancel(permit, deadline, &Cancel::new())
    }
    fn key_with_cancel(&self, permit: PttPermit, deadline: Instant, cancel: &Cancel) -> Result<()> {
        let _guard = self.lock(deadline)?;
        self.check(permit)?;
        let rpc = Rpc {
            address: self.address,
            deadline,
            cancel: Some(cancel),
        };
        rpc.probe()?;
        if rpc.flag("get_split")? || rpc.frequency()? != self.dial {
            return Err(crate::transmit::text::BAND_UNAVAILABLE.into());
        }
        self.check(permit)?;
        self.switch(&rpc, Some(permit))?;
        self.check(permit)
    }
    fn release(&self, deadline: Instant) -> Result<()> {
        self.generation.fetch_add(1, Ordering::AcqRel);
        let _guard = self.lock(deadline)?;
        let rpc = Rpc {
            address: self.address,
            deadline,
            cancel: None,
        };
        self.switch(&rpc, None)?;
        rpc.probe().map(drop)
    }
}
