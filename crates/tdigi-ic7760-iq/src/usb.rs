use super::*;
use nusb::{DeviceInfo, MaybeFuture};

fn describe(info: &DeviceInfo, out: &mut dyn Write) -> Result<nusb::Device> {
    let device = info
        .open()
        .wait()
        .map_err(|e| format!("USB open failed: {e}"))?;
    writeln!(out, "{:?}", device.device_descriptor())?;
    for config in device.configurations() {
        for iface in config.interface_alt_settings() {
            writeln!(
                out,
                "Interface {} alt {} class {:02x}",
                iface.interface_number(),
                iface.alternate_setting(),
                iface.class()
            )?;
            for ep in iface.endpoints() {
                writeln!(
                    out,
                    "  0x{:02x} {:?} max packet {}",
                    ep.address(),
                    ep.transfer_type(),
                    ep.max_packet_size()
                )?;
            }
        }
    }
    Ok(device)
}

fn find(out: &mut dyn Write) -> Result<Option<DeviceInfo>> {
    let mut found = None;
    for info in nusb::list_devices().wait()? {
        let ids = (info.vendor_id(), info.product_id());
        let name = info.product_string().unwrap_or("");
        writeln!(
            out,
            "USB {:04x}:{:04x} {:?} {name}",
            ids.0,
            ids.1,
            info.speed()
        )?;
        if name.trim() == PRODUCT {
            if !matches!(ids, (0x0403, 0x601e | 0x601f) | (0x0c26, _)) {
                return Err(
                    format!("unrecognized IC-7760 USB IDs {:04x}:{:04x}", ids.0, ids.1).into(),
                );
            }
            if found.replace(info).is_some() {
                return Err("multiple IC-7760 bridges connected. Connect only one.".into());
            }
        }
    }
    Ok(found)
}

#[cfg(windows)]
pub(super) fn open(out: &mut dyn Write) -> Result<Box<dyn Transport>> {
    if let Some(info) = find(out)?
        && let Err(e) = describe(&info, out)
    {
        writeln!(out, "USB descriptors unavailable: {e}")?;
    }
    d3xx::open(out)
}

#[cfg(not(windows))]
pub(super) fn open(out: &mut dyn Write) -> Result<Box<dyn Transport>> {
    let info = find(out)?.ok_or_else(|| {
        format!("{PRODUCT} not found. Connect the RF deck rear USB 3 port, not controller USB B.")
    })?;
    let native = describe(&info, out).and_then(native::claim);
    match native {
        Ok(io) => {
            writeln!(out, "nusb claimed interfaces 0 and 1")?;
            Ok(io)
        }
        #[cfg(target_os = "macos")]
        Err(e) => {
            writeln!(out, "nusb: {e}. Trying FTDI D3XX.")?;
            d3xx::open(out).map_err(|d| format!("nusb: {e}. D3XX: {d}").into())
        }
        #[cfg(not(target_os = "macos"))]
        Err(e) => Err(format!(
            "nusb: {e}. Check usbfs permissions (udev) and close other I/Q applications."
        )
        .into()),
    }
}

#[cfg(not(windows))]
mod native {
    use super::*;
    use nusb::{
        Endpoint,
        transfer::{Buffer, Bulk, In, Out},
    };

    const TIMEOUT: Duration = Duration::from_millis(TIMEOUT_MS as u64);

    struct Bridge {
        sessions: Endpoint<Bulk, Out>,
        command: Endpoint<Bulk, Out>,
        ack: Endpoint<Bulk, In>,
        iq: Endpoint<Bulk, In>,
        sequence: u32,
    }

    pub(super) fn claim(device: nusb::Device) -> Result<Box<dyn Transport>> {
        let claim = |n| {
            device
                .claim_interface(n)
                .wait()
                .map_err(|e| format!("claim interface {n}: {e}"))
        };
        let ctrl = claim(0)?;
        let data = claim(1)?;
        Ok(Box::new(Bridge {
            sessions: ctrl.endpoint(0x01)?,
            command: data.endpoint(CMD)?,
            ack: data.endpoint(ACK)?,
            iq: data.endpoint(IQ)?,
            sequence: 0,
        }))
    }

    fn send(ep: &mut Endpoint<Bulk, Out>, bytes: &[u8]) -> Result<()> {
        let result = ep.transfer_blocking(bytes.into(), TIMEOUT);
        result.status?;
        if result.actual_len != bytes.len() {
            return Err(format!("short write {}/{}", result.actual_len, bytes.len()).into());
        }
        Ok(())
    }

    // FT60x Function Protocol. A finite IN session precedes each bulk read.
    fn session(seq: u32, pipe: u8, length: u32) -> [u8; 20] {
        let mut data = [0; 20];
        data[..4].copy_from_slice(&seq.to_le_bytes());
        data[4] = pipe;
        data[5] = 1;
        data[8..12].copy_from_slice(&length.to_le_bytes());
        data
    }

    impl Transport for Bridge {
        fn write(&mut self, frame: &[u8]) -> Result<()> {
            send(&mut self.command, frame)
        }

        fn read(&mut self, endpoint: u8, length: usize) -> Result<Vec<u8>> {
            self.sequence = self.sequence.wrapping_add(1);
            send(
                &mut self.sessions,
                &session(self.sequence, endpoint, length as u32),
            )
            .map_err(|e| format!("FT60x session OUT 0x01 for 0x{endpoint:02x}: {e}"))?;
            let ep = if endpoint == IQ {
                &mut self.iq
            } else {
                &mut self.ack
            };
            let buf = Buffer::new(length.next_multiple_of(ep.max_packet_size()));
            Ok(ep.transfer_blocking(buf, TIMEOUT).into_result()?.into_vec())
        }
    }

    #[test]
    fn finite_session() {
        assert_eq!(
            session(1, 0x84, 65536),
            [
                1, 0, 0, 0, 0x84, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0
            ]
        );
    }
}
