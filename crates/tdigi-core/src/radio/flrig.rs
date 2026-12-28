//! Active VFO control through a separately running flrig XML-RPC server.
mod ptt;
mod rpc;
#[cfg(test)]
pub(crate) mod tests;

use super::{
    interfaces::{PowerSetting, ReceiverControl, ReceiverId, ReceiverState, RigControl, RigState},
    registry::Manifest,
};
use crate::Result;
pub use ptt::FlrigPtt;
use rpc::Rpc;
use std::{
    net::SocketAddr,
    time::{Duration, Instant},
};

pub const DEFAULT_ADDRESS: &str = "127.0.0.1:12345";
pub const MANIFEST: Manifest = Manifest {
    id: "flrig",
    label: "flrig XML-RPC",
    ptt_kinds: &["cat"],
    ..super::rigctld::MANIFEST
};

const INVALID: &str = "Invalid flrig response. Check the XML-RPC server.";
const MODE_ERROR: &str = "Unsupported mode or filter. Check the radio settings.";
const MAX_HZ: u64 = (1 << 53) - 1;

fn valid_mode(mode: &str) -> bool {
    !mode.is_empty()
        && mode.len() <= 32
        && mode.trim() == mode
        && mode
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_ +/.".contains(&b))
}

impl Rpc<'_> {
    // When offline flrig can return a plausible default dial and USB mode.
    fn probe(&self) -> Result<String> {
        let name = self.call("get_xcvr", None)?;
        if name.is_empty() {
            return Err("No radio connected. Check flrig and enable XML-RPC.".into());
        }
        Ok(name)
    }
    fn frequency(&self) -> Result<u64> {
        let value = self.call("get_vfo", None)?;
        let (hz, fraction) = value.split_once('.').unwrap_or((&value, ""));
        if !hz.bytes().all(|b| b.is_ascii_digit()) || !fraction.bytes().all(|b| b == b'0') {
            return Err(INVALID.into());
        }
        hz.parse()
            .ok()
            .filter(|v| (1..=MAX_HZ).contains(v))
            .ok_or(INVALID.into())
    }
    fn mode(&self) -> Result<String> {
        let mode = self.call("get_mode", None)?;
        if !valid_mode(&mode) {
            return Err(INVALID.into());
        }
        Ok(mode)
    }
    fn flag(&self, method: &str) -> Result<bool> {
        match self.call(method, None)?.as_str() {
            "0" => Ok(false),
            "1" => Ok(true),
            _ => Err(INVALID.into()),
        }
    }
    fn set(&self, method: &str, arg: &str) -> Result<()> {
        Self::acknowledge(&self.call(method, Some(arg))?)
    }
    fn acknowledge(reply: &str) -> Result<()> {
        match reply {
            "" | "0" | "1" => Ok(()),
            _ => Err(INVALID.into()),
        }
    }
    fn set_flag(&self, method: &str, value: bool, check: impl Fn() -> Result<()>) -> Result<()> {
        let arg = if value {
            "<int>1</int>"
        } else {
            "<int>0</int>"
        };
        Self::acknowledge(&self.call_checked(method, Some(arg), check)?)
    }
}

fn valid_address(address: SocketAddr) -> bool {
    address.port() != 0 && !address.ip().is_unspecified()
}

pub struct Flrig {
    address: SocketAddr,
    timeout: Duration,
    cancel: Option<crate::Cancel>,
}

impl Flrig {
    pub fn new(address: SocketAddr, timeout: Duration) -> Result<Self> {
        if !valid_address(address) || timeout.is_zero() || timeout > Duration::from_secs(30) {
            return Err("Invalid flrig settings. Check the address, port and timeout.".into());
        }
        Ok(Self {
            address,
            timeout,
            cancel: None,
        })
    }
    #[cfg(feature = "audio-input")]
    pub(super) fn interrupt_on(&mut self, cancel: &crate::Cancel) {
        self.cancel = Some(cancel.clone());
    }

    fn operation(&self) -> Rpc<'_> {
        Rpc {
            address: self.address,
            deadline: Instant::now() + self.timeout,
            cancel: self.cancel.as_ref(),
        }
    }
    pub fn probe(&self) -> Result<String> {
        self.operation().probe()
    }
    pub fn frequency(&self) -> Result<u64> {
        let rpc = self.operation();
        rpc.probe()?;
        rpc.frequency()
    }
    pub fn mode(&self) -> Result<String> {
        let rpc = self.operation();
        rpc.probe()?;
        rpc.mode()
    }
    pub fn ptt(&self) -> Result<bool> {
        self.operation().flag("get_ptt")
    }
}

impl RigControl for Flrig {
    fn state(&mut self) -> Result<RigState> {
        let rpc = self.operation();
        rpc.probe()?;
        Ok(RigState {
            frequency_hz: rpc.frequency()?,
            mode: rpc.mode()?,
            split: rpc.flag("get_split")?,
            power: None,
            ptt: Some(rpc.flag("get_ptt")?),
        })
    }
    fn set_frequency(&mut self, hz: u64) -> Result<()> {
        if !(1..=MAX_HZ).contains(&hz) {
            return Err("Invalid frequency. Check the radio range.".into());
        }
        let rpc = self.operation();
        rpc.probe()?;
        rpc.set("set_vfo", &format!("<double>{hz}</double>"))?;
        if rpc.frequency()? != hz {
            return Err("flrig did not confirm the requested frequency.".into());
        }
        Ok(())
    }
    fn set_mode(&mut self, mode: &str) -> Result<()> {
        if !valid_mode(mode) {
            return Err(MODE_ERROR.into());
        }
        let rpc = self.operation();
        rpc.probe()?;
        rpc.set("set_mode", &format!("<string>{mode}</string>"))?;
        if rpc.mode()? != mode {
            return Err(MODE_ERROR.into());
        }
        Ok(())
    }
    fn set_split(&mut self, enabled: bool) -> Result<()> {
        let rpc = self.operation();
        rpc.probe()?;
        rpc.set_flag("set_split", enabled, || Ok(()))?;
        if rpc.flag("get_split")? != enabled {
            return Err("flrig did not confirm split mode.".into());
        }
        Ok(())
    }
    fn set_power(&mut self, _: PowerSetting) -> Result<()> {
        Err("Power control is unavailable through flrig.".into())
    }
}

fn current(receiver: &ReceiverId) -> Result<()> {
    if receiver.0 != "current" {
        return Err("Wrong receiver. Select the active VFO.".into());
    }
    Ok(())
}

impl ReceiverControl for Flrig {
    fn receiver_state(&mut self, receiver: &ReceiverId) -> Result<ReceiverState> {
        current(receiver)?;
        let rpc = self.operation();
        rpc.probe()?;
        Ok(ReceiverState {
            frequency_hz: rpc.frequency()?,
            mode: rpc.mode()?,
            filter: None,
            data_mode: None,
        })
    }
    fn set_receiver_frequency(&mut self, receiver: &ReceiverId, hz: u64) -> Result<()> {
        current(receiver)?;
        self.set_frequency(hz)
    }
    fn set_receiver_mode(&mut self, receiver: &ReceiverId, state: &ReceiverState) -> Result<()> {
        current(receiver)?;
        if state.filter.is_some() || state.data_mode.is_some() {
            return Err(MODE_ERROR.into());
        }
        self.set_mode(&state.mode)
    }
}
