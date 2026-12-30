//! Single-receiver CAT presets for the audio driver. Protocol references and
//! required front-panel settings are listed in docs/RADIOS.md.
use crate::{Result, civ};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Model {
    Ic705,
    #[serde(rename = "xiegu-g90")]
    XieguG90,
    Ic7300,
    Ic7610,
    Ic9700,
    Ic905,
    Ftdx10,
    Ftdx101,
    Ft710,
    Ts890s,
    Ts990s,
    K4,
    Kx3,
}

impl std::str::FromStr for Model {
    type Err = &'static str;
    fn from_str(id: &str) -> std::result::Result<Self, Self::Err> {
        serde_json::from_value(id.into()).map_err(|_| "Unknown radio preset.")
    }
}

impl Model {
    pub fn label(self) -> &'static str {
        match self {
            Self::Ic705 => "IC-705",
            Self::XieguG90 => "Xiegu G90",
            Self::Ic7300 => "IC-7300",
            Self::Ic7610 => "IC-7610",
            Self::Ic9700 => "IC-9700",
            Self::Ic905 => "IC-905",
            Self::Ft710 => "FT-710",
            Self::Ftdx10 => "FTDX10",
            Self::Ftdx101 => "FTDX101D / MP",
            Self::Ts890s => "TS-890S",
            Self::Ts990s => "TS-990S",
            Self::K4 => "K4",
            Self::Kx3 => "KX3",
        }
    }

    pub fn address(self) -> Option<u8> {
        civ::MODELS
            .iter()
            .find(|m| m.name == self.label())?
            .default_address
    }

    pub fn default_baud(self) -> u32 {
        match self {
            Self::Ftdx10 | Self::Ftdx101 | Self::Ft710 => 38400,
            Self::K4 | Self::Kx3 => 38400,
            Self::Ts890s | Self::Ts990s => 115200,
            _ => 19200,
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    pub model: Model,
    pub port: String,
    pub baud: Option<u32>,
    pub address: Option<u8>,
}

impl Settings {
    pub fn validate(&self, iq: bool, rate: u32) -> Result<()> {
        if self.port.trim().is_empty()
            || self.port.chars().any(char::is_control)
            || self.baud == Some(0)
            || (self.model == Model::XieguG90
                && self
                    .baud
                    .is_some_and(|baud| baud != self.model.default_baud()))
            || (self.address.is_some() && self.model.address().is_none())
        {
            return Err("Check the CAT port, baud rate and radio preset.".into());
        }
        if let Some(address) = self.address
            && !(2..=0xdf).contains(&address)
        {
            return Err("Choose a CI-V address from 02 to DF.".into());
        }
        if iq && (self.model != Model::Kx3 || rate != 48000) {
            return Err("Native stereo IQ requires a KX3 and a 48000 Hz stereo input.".into());
        }
        Ok(())
    }
}

#[cfg(feature = "audio-input")]
pub(crate) mod control {
    use super::*;
    use crate::radio::{
        g90::G90,
        ic705::{Ic705, SELECTED},
        ic7760::PttTransport,
        icom::{Bus, SerialTransport, Transport},
        interfaces::PttKind,
        interfaces::{PttProvider, ReceiverControl, ReceiverId},
    };
    use crate::{Cancel, Cancelled};
    use std::{
        sync::{Arc, Weak},
        time::{Duration, Instant},
    };
    mod ptt;
    #[cfg(test)]
    mod tests;

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub(crate) struct Dial {
        pub hz: i64,
        pub lower: bool,
    }

    enum Portable<T: Transport> {
        Icom(Ic705<T>),
        Xiegu(G90<T>),
    }

    impl<T: Transport> Portable<T> {
        fn bus(&mut self) -> &mut Bus<T> {
            match self {
                Self::Icom(rig) => &mut rig.bus,
                Self::Xiegu(rig) => &mut rig.bus,
            }
        }
    }

    pub(in crate::radio) enum Cat<T: PttTransport> {
        Portable(Arc<ptt::Shared<T>>),
        Icom(Model, Box<Bus<T>>),
        Text(Model, T),
    }

    pub(in crate::radio) struct NativePort {
        serial: SerialTransport,
        opening: Weak<Cancel>,
    }

    impl NativePort {
        fn check_stop(&self) -> Result<()> {
            if self
                .opening
                .upgrade()
                .is_some_and(|stop| stop.is_cancelled())
            {
                return Err(Cancelled.into());
            }
            Ok(())
        }
    }

    impl PttTransport for NativePort {
        fn set_line(&mut self, kind: PttKind, enabled: bool) -> Result<()> {
            self.serial.set_line(kind, enabled)
        }
    }

    impl Transport for NativePort {
        fn buffered_bytes(&self) -> Result<usize> {
            self.serial.buffered_bytes()
        }

        fn write_frame(&mut self, frame: &[u8], deadline: Instant) -> Result<()> {
            self.check_stop()?;
            self.serial.write_frame(frame, deadline)
        }

        fn read_byte(&mut self, deadline: Instant) -> Result<Option<u8>> {
            self.check_stop()?;
            self.serial.read_byte(deadline)
        }
    }

    impl Settings {
        pub(in crate::radio) fn connect(&self, opening: &Arc<Cancel>) -> Result<Cat<NativePort>> {
            let serial =
                SerialTransport::open(&self.port, self.baud.unwrap_or(self.model.default_baud()))?;
            Cat::new(
                self,
                NativePort {
                    serial,
                    opening: Arc::downgrade(opening),
                },
            )
        }
    }

    impl<T: PttTransport + 'static> Cat<T> {
        fn new(settings: &Settings, transport: T) -> Result<Self> {
            let model = settings.model;
            let Some(id) = model.address() else {
                return Ok(Self::Text(model, transport));
            };
            let address = settings.address.unwrap_or(id);
            if let Some(profile) = ptt::profile(model) {
                let rig = match profile.receiver {
                    ptt::Receiver::Icom => Portable::Icom(Ic705::new_verified(transport, address)?),
                    ptt::Receiver::Xiegu => Portable::Xiegu(G90::new_verified(transport, address)?),
                };
                return Ok(Self::Portable(Arc::new(ptt::Shared::new(rig, profile))));
            }
            let mut bus = Bus::new(transport, address);
            bus.read_checked(&[0x19, 0], |data| {
                if data == [id] {
                    Ok(())
                } else {
                    Err("CI-V model mismatch. Check the radio preset.".into())
                }
            })?;
            Ok(Self::Icom(model, Box::new(bus)))
        }

        pub(crate) fn provider(&self) -> Option<Arc<dyn PttProvider>> {
            if let Self::Portable(shared) = self {
                Some(Arc::new(ptt::Provider(shared.clone())))
            } else {
                None
            }
        }

        pub(crate) fn poll(&mut self) -> Result<Option<Dial>> {
            let dial = match self {
                Self::Portable(shared) => {
                    let Some(mut rig) = shared.receiver()? else {
                        return Ok(None);
                    };
                    let selected = &ReceiverId(SELECTED.into());
                    let state = match &mut *rig {
                        Portable::Icom(rig) => rig.receiver_state(selected)?,
                        Portable::Xiegu(rig) => rig.ensure_usb_data()?,
                    };
                    Dial {
                        hz: state.frequency_hz as i64,
                        lower: match state.mode.as_str() {
                            "USB" => false,
                            "LSB" => true,
                            _ => return Err(MODE.into()),
                        },
                    }
                }
                Self::Icom(model, bus) => {
                    let hz = bus.read_checked(&[3], |bytes| {
                        let hz = match bytes {
                            [low @ .., 1] if *model == Model::Ic905 && low.len() == 5 => {
                                civ::decode_frequency(low)? + 10_000_000_000
                            }
                            _ => civ::decode_frequency(bytes)?,
                        };
                        Ok(hz as i64)
                    })?;
                    let lower = bus.read_checked(&[4], |data| match data {
                        [mode @ 0..=1, 1..=3] => Ok(*mode == 0),
                        _ => Err(MODE.into()),
                    })?;
                    Dial { hz, lower }
                }
                Self::Text(model, serial) => ascii(*model, serial)?,
            };
            if dial.hz <= 0 {
                return Err(BAD.into());
            }
            Ok(Some(dial))
        }
    }

    const BAD: &str = "Invalid CAT reply. Check the port, baud rate and radio preset.";
    const MODE: &str = "Select USB, LSB or a supported data sideband on the radio.";

    fn query(serial: &mut impl Transport, command: &str) -> Result<String> {
        let deadline = Instant::now() + Duration::from_millis(500);
        if serial.buffered_bytes()? != 0 {
            return Err("Unexpected CAT traffic. Disable automatic updates on the radio.".into());
        }
        serial.write_frame(command.as_bytes(), deadline)?;
        let mut reply = String::new();
        while reply.len() < 24 && Instant::now() < deadline {
            match serial.read_byte(deadline)? {
                Some(b';') => {
                    return reply
                        .strip_prefix(&command[..command.len() - 1])
                        .map(str::to_owned)
                        .ok_or_else(|| BAD.into());
                }
                Some(b) if b.is_ascii_alphanumeric() => reply.push(char::from(b)),
                None => continue,
                _ => return Err(BAD.into()),
            }
        }
        if reply.len() >= 24 {
            return Err(BAD.into());
        }
        Err("CAT response timed out.".into())
    }

    fn ascii(model: Model, serial: &mut impl Transport) -> Result<Dial> {
        use Model::*;
        let (width, cmd) = match model {
            Ftdx10 | Ftdx101 | Ft710 => (9, "MD0;"),
            Ts890s | Ts990s => (11, "OM0;"),
            K4 | Kx3 => (11, "MD;"),
            _ => return Err(BAD.into()),
        };
        let freq = query(serial, "FA;")?;
        if freq.len() != width || !freq.bytes().all(|b| b.is_ascii_digit()) {
            return Err(BAD.into());
        }
        let mode = query(serial, cmd)?;
        let lower = match (model, mode.as_str()) {
            (_, "1") => true,
            (_, "2") => false,
            (Ftdx10 | Ftdx101 | Ft710, "8") => true,
            (Ftdx10 | Ftdx101 | Ft710, "C") => false,
            (Ts890s | Ts990s, "C") | (Ts990s, "G" | "K") => true,
            (Ts890s | Ts990s, "D") | (Ts990s, "H" | "L") => false,
            (K4 | Kx3, "6" | "9") if query(serial, "DT;")? == "0" => mode == "9",
            _ => return Err(MODE.into()),
        };
        Ok(Dial {
            hz: freq.parse()?,
            lower,
        })
    }
}
