//! Native IC-705 CAT. See Icom's CI-V Reference Guide, pp. 2–5, 13, 15–16 and 26.
//! <https://www.icomeurope.com/wp-content/uploads/2020/08/IC-705_ENG_CI-V_1_20200721.pdf>
use super::{
    icom::{Bus, Transport, decode_level, encode_level},
    interfaces::{
        DataMode, MeterControl, Meters, PowerSetting, ReceiverControl, ReceiverId, ReceiverState,
        RigControl, RigState,
    },
    registry::{Manifest, SampleRates, VendorDriver},
};
use crate::{
    Result,
    civ::{self, Frame},
};
use std::time::Instant;

pub const ADDRESS: u8 = civ::IC_705_ADDRESS;
pub const SELECTED: &str = "selected";
pub const UNSELECTED: &str = "unselected";

pub const MANIFEST: Manifest = Manifest {
    id: "ic705",
    label: "Icom IC-705",
    enabled: true,
    visible: false,
    live: true,
    generic_settings: false,
    rx_iq: false,
    rx_audio: false,
    cat: true,
    ptt_kinds: &[],
    tx_audio: false,
    tx_iq: false,
    sample_rates: SampleRates::NotApplicable,
    vendor_driver: VendorDriver::DeviceDependent,
};

const MODES: &[(u8, &str)] = &[
    (0x00, "LSB"),
    (0x01, "USB"),
    (0x02, "AM"),
    (0x03, "CW"),
    (0x04, "RTTY"),
    (0x05, "FM"),
    (0x06, "WFM"),
    (0x07, "CW-R"),
    (0x08, "RTTY-R"),
    (0x17, "DV"),
];
const INVALID_MODE: &str = "Check the IC-705 mode, data setting and filter.";
const BAD_REPLY: &str = "Invalid IC-705 response. Check the radio settings.";
const BAD_VFO: &str = "Choose the selected or unselected IC-705 VFO.";

fn vfo(receiver: &ReceiverId) -> Result<u8> {
    match receiver.0.as_str() {
        SELECTED => Ok(0),
        UNSELECTED => Ok(1),
        _ => Err(BAD_VFO.into()),
    }
}

fn mode_code(mode: &str) -> Result<u8> {
    MODES
        .iter()
        .find(|(_, name)| *name == mode)
        .map(|(code, _)| *code)
        .ok_or_else(|| INVALID_MODE.into())
}

fn frequency_command(prefix: &[u8], hz: u64) -> Result<Vec<u8>> {
    if hz == 0 {
        return Err("Choose a positive IC-705 frequency.".into());
    }
    let mut command = prefix.to_vec();
    command.extend(civ::encode_frequency(hz)?);
    Ok(command)
}

/// One CI-V connection. VFO IDs are relative to the operator's current
/// selection. They do not represent two independent receive streams.
pub struct Ic705<T: Transport> {
    bus: Bus<T>,
}

impl<T: Transport> Ic705<T> {
    pub fn new(transport: T, address: u8) -> Result<Self> {
        if address == civ::BROADCAST || address == civ::DEFAULT_CONTROLLER || address >= 0xfc {
            return Err("Choose a valid IC-705 CI-V address.".into());
        }
        Ok(Self {
            bus: Bus::new(transport, address),
        })
    }

    pub fn next_broadcast(&mut self) -> Option<Frame> {
        self.bus.next_broadcast()
    }

    pub fn poll_broadcast(&mut self, deadline: Instant) -> Result<Option<Frame>> {
        self.bus.poll_broadcast(deadline)
    }

    pub fn frequency(&mut self) -> Result<u64> {
        Ok(civ::decode_frequency(&self.bus.read(&[0x03])?)?)
    }

    fn flag(&mut self, command: &[u8]) -> Result<bool> {
        match self.bus.read(command)?.as_slice() {
            [0] => Ok(false),
            [1] => Ok(true),
            _ => Err(BAD_REPLY.into()),
        }
    }

    /// Read transmit status without keying the radio.
    pub fn tx_active(&mut self) -> Result<bool> {
        self.flag(&[0x1c, 0x00])
    }
}

impl<T: Transport> ReceiverControl for Ic705<T> {
    fn receiver_state(&mut self, receiver: &ReceiverId) -> Result<ReceiverState> {
        let index = vfo(receiver)?;
        let response = self.bus.read(&[0x26, index])?;
        let &[code, data @ 0..=1, filter @ 1..=3] = response.as_slice() else {
            return Err(BAD_REPLY.into());
        };
        let (_, mode) = MODES
            .iter()
            .find(|(value, _)| *value == code)
            .ok_or(BAD_REPLY)?;
        let frequency_hz = civ::decode_frequency(&self.bus.read(&[0x25, index])?)?;
        Ok(ReceiverState {
            frequency_hz,
            mode: (*mode).into(),
            data_mode: Some(if data == 0 {
                DataMode::Off
            } else {
                DataMode::Data1
            }),
            filter: Some(filter),
        })
    }

    fn set_receiver_frequency(&mut self, receiver: &ReceiverId, hz: u64) -> Result<()> {
        self.bus
            .set(&frequency_command(&[0x25, vfo(receiver)?], hz)?)
    }

    fn set_receiver_mode(&mut self, receiver: &ReceiverId, state: &ReceiverState) -> Result<()> {
        let data = match state.data_mode {
            Some(DataMode::Off) => 0,
            Some(DataMode::Data1) => 1,
            _ => return Err(INVALID_MODE.into()),
        };
        let Some(filter @ 1..=3) = state.filter else {
            return Err(INVALID_MODE.into());
        };
        self.bus
            .set(&[0x26, vfo(receiver)?, mode_code(&state.mode)?, data, filter])
    }
}

impl<T: Transport> RigControl for Ic705<T> {
    fn state(&mut self) -> Result<RigState> {
        let state = self.receiver_state(&ReceiverId(SELECTED.into()))?;
        // 0F can also report duplex +/- (11/12), which a split flag cannot express.
        let split = self.flag(&[0x0f])?;
        let value = decode_level(&self.bus.read(&[0x14, 0x0a])?)?;
        Ok(RigState {
            frequency_hz: state.frequency_hz,
            mode: state.mode,
            split,
            power: Some(PowerSetting::Native {
                value: value.into(),
                maximum: 255,
            }),
            ptt: Some(self.tx_active()?),
        })
    }

    fn set_frequency(&mut self, hz: u64) -> Result<()> {
        self.bus.set(&frequency_command(&[0x05], hz)?)
    }

    fn set_mode(&mut self, mode: &str) -> Result<()> {
        self.bus.set(&[0x06, mode_code(mode)?])
    }

    fn set_split(&mut self, enabled: bool) -> Result<()> {
        self.bus.set(&[0x0f, u8::from(enabled)])
    }

    fn set_power(&mut self, power: PowerSetting) -> Result<()> {
        let PowerSetting::Native {
            value: value @ 0..=255,
            maximum: 255,
        } = power
        else {
            return Err("Choose an IC-705 power setting from 0 to 255.".into());
        };
        let [high, low] = encode_level(value as u8);
        self.bus.set(&[0x14, 0x0a, high, low])
    }
}

impl<T: Transport> MeterControl for Ic705<T> {
    fn meters(&mut self, receiver: &ReceiverId) -> Result<Meters> {
        if receiver.0 != SELECTED {
            return Err("IC-705 meters are available only for the selected VFO.".into());
        }
        let mut level = |code| -> Result<Option<u32>> {
            Ok(Some(decode_level(&self.bus.read(&[0x15, code])?)?.into()))
        };
        Ok(Meters {
            signal: level(0x02)?,
            power: level(0x11)?,
            swr: level(0x12)?,
            alc: level(0x13)?,
        })
    }
}

#[cfg(test)]
mod tests;
