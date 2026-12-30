//! Xiegu G90 selected VFO. See docs/radios/Xiegu-G90.md for firmware constraints.
use super::{
    ic705::SELECTED,
    icom::{Bus, Transport},
    interfaces::{DataMode, ReceiverControl, ReceiverId, ReceiverState},
    registry::Manifest,
};
use crate::{Result, civ};
#[cfg(feature = "audio-input")]
pub mod de19;

pub const MANIFEST: Manifest = Manifest {
    id: "xiegu-g90",
    label: "Xiegu G90",
    ptt_kinds: &["cat", "rts"],
    ..super::ic705::MANIFEST
};

struct Commands {
    frequency: u8,
    tune: u8,
    mode_data: [u8; 2],
    modes: &'static [(u8, &'static str)],
}

// 04/06 cannot reliably distinguish U-D from voice USB. Avoid 25 and the
// unselected VFO (Hamlib #1547 and G90 manual table 2-3).
const COMMANDS: Commands = Commands {
    frequency: 0x03,
    tune: 0x05,
    mode_data: [0x26, 0],
    modes: &[
        (0, "LSB"),
        (1, "USB"),
        (2, "AM"),
        (3, "CW"),
        (5, "FM"),
        (7, "CW-R"),
    ],
};
const MODE_ERROR: &str =
    "Cannot verify G90 USB-D. Check U-D support and firmware before restarting.";
const BAD_ID: &str = "The radio did not identify as a Xiegu G90. Check the CAT port and address.";

pub struct G90<T: Transport> {
    pub(super) bus: Bus<T>,
}

fn selected(receiver: &ReceiverId) -> Result<()> {
    if receiver.0 != SELECTED {
        return Err("Use the selected G90 VFO.".into());
    }
    Ok(())
}

fn frequency(hz: u64) -> Result<u64> {
    if !(500_000..=30_000_000).contains(&hz) {
        return Err("G90 frequency must be between 500 kHz and 30 MHz.".into());
    }
    Ok(hz)
}

impl<T: Transport> G90<T> {
    pub fn new_verified(transport: T, address: u8) -> Result<Self> {
        if !super::icom::valid_address(address) {
            return Err(BAD_ID.into());
        }
        let mut bus = Bus::new(transport, address);
        // Hamlib xiegu_read_radio_id. Only a clean rejection leaves a
        // synchronized session for the alternative identification command.
        match bus.read_checked(&[0x1d, 0x19], |id| Ok(id == [0, 0x90])) {
            Ok(true) => (),
            Err(_) if bus.is_ready() => {
                if !bus.read_checked(&[0x19, 0], |id| Ok(id == [0x70]))? {
                    return Err(BAD_ID.into());
                }
            }
            Ok(false) => return Err(BAD_ID.into()),
            Err(error) => return Err(error),
        }
        Ok(Self { bus })
    }

    #[cfg(feature = "audio-input")]
    pub(super) fn ensure_usb_data(&mut self) -> Result<ReceiverState> {
        let selected = ReceiverId(SELECTED.into());
        let mut state = self.receiver_state(&selected)?;
        let ready = |s: &ReceiverState| s.mode == "USB" && s.data_mode == Some(DataMode::Data1);
        if !ready(&state) {
            state.mode = "USB".into();
            state.data_mode = Some(DataMode::Data1);
            self.set_receiver_mode(&selected, &state)?;
            state = self.receiver_state(&selected)?;
            if !ready(&state) {
                return Err(MODE_ERROR.into());
            }
        }
        Ok(state)
    }
}

impl<T: Transport> ReceiverControl for G90<T> {
    fn receiver_state(&mut self, receiver: &ReceiverId) -> Result<ReceiverState> {
        selected(receiver)?;
        let frequency_hz = self.bus.read_checked(&[COMMANDS.frequency], |data| {
            frequency(civ::decode_frequency(data)?)
        })?;
        self.bus
            .read_checked(&COMMANDS.mode_data, |bytes| {
                let &[code, data @ 0..=1, filter @ 1] = bytes else {
                    return Err("Invalid mode reply.".into());
                };
                if data == 1 && code > 1 {
                    return Err("Invalid mode reply.".into());
                }
                let &(_, mode) = COMMANDS
                    .modes
                    .iter()
                    .find(|(id, _)| *id == code)
                    .ok_or("Invalid mode reply.")?;
                Ok(ReceiverState {
                    frequency_hz,
                    mode: mode.into(),
                    data_mode: Some(if data == 1 {
                        DataMode::Data1
                    } else {
                        DataMode::Off
                    }),
                    filter: Some(filter),
                })
            })
            .map_err(|error| format!("{MODE_ERROR} {error}").into())
    }

    fn set_receiver_frequency(&mut self, receiver: &ReceiverId, hz: u64) -> Result<()> {
        selected(receiver)?;
        let mut command = vec![COMMANDS.tune];
        command.extend(civ::encode_frequency(frequency(hz)?)?);
        self.bus.set(&command)
    }

    fn set_receiver_mode(&mut self, receiver: &ReceiverId, state: &ReceiverState) -> Result<()> {
        selected(receiver)?;
        let &(mode, _) = COMMANDS
            .modes
            .iter()
            .find(|(_, name)| *name == state.mode)
            .ok_or(MODE_ERROR)?;
        let data = match state.data_mode {
            Some(DataMode::Data1) if mode <= 1 => 1,
            Some(DataMode::Off) => 0,
            _ => return Err(MODE_ERROR.into()),
        };
        let filter = state.filter.filter(|&f| f == 1).ok_or(MODE_ERROR)?;
        if !self.bus.read_checked(&[0x1c, 0], |data| Ok(data == [0]))? {
            return Err("Return the G90 to receive before changing mode.".into());
        }
        let mut command = COMMANDS.mode_data.to_vec();
        command.extend([mode, data, filter]);
        self.bus
            .set(&command)
            .map_err(|error| format!("{MODE_ERROR} {error}").into())
    }
}
