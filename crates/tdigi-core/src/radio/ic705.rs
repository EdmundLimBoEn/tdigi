//! Native IC-705 CAT. See Icom's CI-V Reference Guide, pp. 2–5, 13, 15–16 and 26.
//! <https://www.icomeurope.com/wp-content/uploads/2020/08/IC-705_ENG_CI-V_1_20200721.pdf>
use super::{
    icom::{BroadcastMark, Bus, Transport, decode_level, encode_level},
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
    rx_audio: cfg!(feature = "audio-input"),
    cat: true,
    ptt_kinds: &["cat"],
    tx_audio: cfg!(feature = "audio-input"),
    tx_iq: false,
    sample_rates: SampleRates::DeviceDependent,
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
const BAD_REPLY: &str = "Invalid IC-705 response. Reconnect before sending another command.";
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

fn supports_data(mode: &str) -> bool {
    matches!(mode, "LSB" | "USB" | "AM" | "FM")
}

fn supports_filter(mode: &str, filter: u8) -> bool {
    filter == 1 || (mode != "WFM" && matches!(filter, 2 | 3))
}

fn level_from_reply(bytes: &[u8]) -> Result<u16> {
    decode_level(bytes).map_err(|_| BAD_REPLY.into())
}

// IC-705 Basic Manual §11-1 gives these receive limits.
fn receive_frequency(hz: u64) -> bool {
    matches!(hz, 30_000..=199_999_999 | 400_000_000..=470_000_000)
}

fn decode_frequency(bytes: &[u8]) -> Result<u64> {
    civ::decode_frequency(bytes)
        .ok()
        .filter(|&hz| receive_frequency(hz))
        .ok_or_else(|| BAD_REPLY.into())
}

fn frequency_command(prefix: &[u8], hz: u64) -> Result<Vec<u8>> {
    if !receive_frequency(hz) {
        return Err("Choose a frequency within the IC-705 receive bands.".into());
    }
    let mut command = prefix.to_vec();
    command.extend(civ::encode_frequency(hz)?);
    Ok(command)
}

/// Check the configured CI-V address before opening a serial port or network connection.
pub fn validate_address(address: u8) -> Result<()> {
    if address == civ::BROADCAST || address == civ::DEFAULT_CONTROLLER || address >= 0xfc {
        return Err("Choose a valid IC-705 CI-V address.".into());
    }
    Ok(())
}

/// One CI-V connection. VFO IDs are relative to the operator's current
/// selection. They do not represent two independent receive streams.
///
/// In [`ReceiverControl::set_receiver_mode`], omitting both `data_mode` and
/// `filter` turns DATA off and selects the mode's default filter. To keep
/// explicit settings, supply both fields.
pub struct Ic705<T: Transport> {
    pub(super) bus: Bus<T>,
}

impl<T: Transport> Ic705<T> {
    /// Validate the address without sending a command. Use [`Self::new_verified`]
    /// to check the model reported by the radio as well.
    pub fn new(transport: T, address: u8) -> Result<Self> {
        validate_address(address)?;
        Ok(Self {
            bus: Bus::new(transport, address),
        })
    }

    /// Query the transceiver ID before returning a usable connection.
    pub fn new_verified(transport: T, address: u8) -> Result<Self> {
        let mut radio = Self::new(transport, address)?;
        // 19 00 reports the model's original ID even on a custom bus address.
        radio.bus.read_checked(&[0x19, 0x00], |bytes| match bytes {
            [ADDRESS] => Ok(()),
            [_] => Err(
                "The radio did not identify itself as an IC-705. Check the CI-V address.".into(),
            ),
            _ => Err(BAD_REPLY.into()),
        })?;
        Ok(radio)
    }

    pub fn next_broadcast(&mut self) -> Option<Frame> {
        self.bus.next_broadcast()
    }

    /// Return queued traffic immediately. If a new frame finishes at or after
    /// the deadline, keep it for the next poll and return `None`.
    pub fn poll_broadcast(&mut self, deadline: Instant) -> Result<Option<Frame>> {
        self.bus.poll_broadcast(deadline)
    }

    pub fn frequency(&mut self) -> Result<u64> {
        self.bus.read_checked(&[0x03], decode_frequency)
    }

    fn check_updates(
        &self,
        mark: BroadcastMark,
        mode: &str,
        filter: Option<u8>,
        dial: Option<u64>,
    ) -> Result<()> {
        const CHANGED: &str = "The IC-705 settings may have changed. Read the radio again.";
        for frame in self.bus.broadcasts_since(mark).ok_or(CHANGED)? {
            if frame.from != self.bus.address
                || !matches!(frame.to, civ::BROADCAST | civ::DEFAULT_CONTROLLER)
            {
                continue;
            }
            let consistent = match frame.body.as_slice() {
                // Command 01 without a filter selects FIL1 (CI-V guide, p. 16).
                [1, code] => MODES.contains(&(*code, mode)) && filter == Some(1),
                [1, code, fil] => MODES.contains(&(*code, mode)) && filter == Some(*fil),
                [1, ..] => false,
                [0, bytes @ ..] => dial.is_none_or(|hz| decode_frequency(bytes).ok() == Some(hz)),
                _ => true,
            };
            if !consistent {
                return Err(CHANGED.into());
            }
        }
        Ok(())
    }

    /// Read transmit status without keying the radio.
    pub fn tx_active(&mut self) -> Result<bool> {
        self.bus.read_checked(&[0x1c, 0x00], |bytes| match bytes {
            [0] => Ok(false),
            [1] => Ok(true),
            _ => Err(BAD_REPLY.into()),
        })
    }
}

impl<T: Transport> ReceiverControl for Ic705<T> {
    fn receiver_state(&mut self, receiver: &ReceiverId) -> Result<ReceiverState> {
        let index = vfo(receiver)?;
        let (mode, data, filter) = self.bus.read_checked(&[0x26, index], |bytes| {
            let &[code, data @ 0..=1, filter] = bytes else {
                return Err(BAD_REPLY.into());
            };
            let &(_, mode) = MODES
                .iter()
                .find(|(value, _)| *value == code)
                .ok_or(BAD_REPLY)?;
            if !supports_filter(mode, filter) || (data == 1 && !supports_data(mode)) {
                return Err(BAD_REPLY.into());
            }
            Ok((mode, data, filter))
        })?;
        let mark = self.bus.broadcast_mark();
        let frequency_hz = self.bus.read_checked(&[0x25, index], decode_frequency)?;
        if index == 0 {
            // The frequency reply supersedes earlier dial announcements. The mode is older.
            self.check_updates(mark, mode, Some(filter), None)?;
        }
        Ok(ReceiverState {
            frequency_hz,
            mode: mode.into(),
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
        let index = vfo(receiver)?;
        let mode = mode_code(&state.mode)?;
        if state.data_mode.is_none() && state.filter.is_none() {
            return self.bus.set(&[0x26, index, mode]);
        }
        let data = match state.data_mode {
            Some(DataMode::Off) => 0,
            Some(DataMode::Data1) if supports_data(&state.mode) => 1,
            _ => return Err(INVALID_MODE.into()),
        };
        let filter = state
            .filter
            .filter(|&filter| supports_filter(&state.mode, filter))
            .ok_or(INVALID_MODE)?;
        self.bus.set(&[0x26, index, mode, data, filter])
    }
}

impl<T: Transport> RigControl for Ic705<T> {
    fn state(&mut self) -> Result<RigState> {
        let state = self.receiver_state(&ReceiverId(SELECTED.into()))?;
        let mark = self.bus.broadcast_mark();
        let split = self
            .bus
            .read_checked(&[0x0f], |bytes| match bytes {
                [0] => Ok(Some(false)),
                [1] => Ok(Some(true)),
                [0x11 | 0x12] => Ok(None),
                _ => Err(BAD_REPLY.into()),
            })?
            .ok_or("The IC-705 is in duplex mode. Split status is unavailable.")?;
        let value = self.bus.read_checked(&[0x14, 0x0a], level_from_reply)?;
        let ptt = self.tx_active()?;
        self.check_updates(mark, &state.mode, state.filter, Some(state.frequency_hz))?;
        Ok(RigState {
            frequency_hz: state.frequency_hz,
            mode: state.mode,
            split,
            power: Some(PowerSetting::Native {
                value: value.into(),
                maximum: 255,
            }),
            ptt: Some(ptt),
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
            Ok(Some(
                self.bus
                    .read_checked(&[0x15, code], level_from_reply)?
                    .into(),
            ))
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
