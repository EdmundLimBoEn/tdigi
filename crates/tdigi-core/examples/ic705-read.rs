//! Read the selected VFO. Check the USB SEND and keying settings in
//! docs/RADIOS.md before opening the CI-V port.
use std::io::{self, Write};
use tdigi_core::{
    Result,
    radio::{
        ic705::{ADDRESS, Ic705, SELECTED, validate_address},
        icom::SerialTransport,
        interfaces::{DataMode, ReceiverControl, ReceiverId},
    },
};

const USAGE: &str =
    "Usage: ic705-read PORT BAUD [RADIO_HEX]. Check USB SEND and keying in docs/RADIOS.md first.";

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let [port, baud, rest @ ..] = args.as_slice() else {
        return Err(USAGE.into());
    };
    let port = port
        .to_str()
        .filter(|s| !s.is_empty() && !s.starts_with('-'))
        .ok_or(USAGE)?;
    let baud = baud
        .to_str()
        .and_then(|s| s.parse::<std::num::NonZeroU32>().ok())
        .ok_or(USAGE)?;
    let address = match rest {
        [] => ADDRESS,
        [hex] => {
            let s = hex.to_str().ok_or(USAGE)?;
            if s.len() != 2 || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err(USAGE.into());
            }
            u8::from_str_radix(s, 16)?
        }
        _ => return Err(USAGE.into()),
    };
    validate_address(address)?;
    let serial = SerialTransport::open(port, baud.get())?;
    let mut radio = Ic705::new_verified(serial, address)?;
    let state = radio.receiver_state(&ReceiverId(SELECTED.into()))?;
    let (data, filter) = match (state.data_mode, state.filter) {
        (Some(DataMode::Off), Some(filter)) => ("off", filter),
        (Some(DataMode::Data1), Some(filter)) => ("on", filter),
        _ => return Err("Incomplete IC-705 VFO settings.".into()),
    };
    writeln!(
        io::stdout().lock(),
        "IC-705 selected VFO: {} Hz {} DATA {data} FIL{filter}",
        state.frequency_hz,
        state.mode
    )?;
    Ok(())
}
