use super::*;
use crate::radio::interfaces::PttControllerId;

pub(super) struct Link {
    socket: UdpSocket,
    pub settings: Settings,
    board: u8,
    pub info: SourceInfo,
    sequence: [u32; 6],
    last: Instant,
    rx_packets: u32,
    pub running: bool,
    pub lease: Option<PttControllerId>,
    pub keyed: bool,
    pub streaming: bool,
    pub last_rx: Instant,
}

impl Link {
    pub fn discover(
        socket: UdpSocket,
        settings: Settings,
        info: SourceInfo,
        cancel: &Cancel,
    ) -> Result<Self> {
        let mut request = [0; 63];
        let metis = settings.protocol == 1;
        let len = if metis {
            request[..3].copy_from_slice(&[0xef, 0xfe, 2]);
            63
        } else {
            request[4] = 2;
            60
        };
        socket.send_to(&request[..len], settings.endpoint)?;
        let mut reply = [0; 1500];
        let n = receive(
            &socket,
            settings.endpoint,
            &mut reply,
            cancel,
            Instant::now() + Duration::from_secs(2),
        )?;
        let invalid = "Invalid OpenHPSDR discovery reply.";
        let (status, board) = if metis && n >= 60 && reply[..2] == [0xef, 0xfe] {
            (reply[2], reply[10])
        } else if !metis && n >= 60 && reply[..4] == [0; 4] {
            (reply[4], reply[11])
        } else {
            return Err(invalid.into());
        };
        if status == 3 {
            return Err("OpenHPSDR is already in use.".into());
        }
        if status != 2
            || !matches!(
                (settings.protocol, board),
                (1, 1 | 4..=6 | 10) | (2, 1..=5 | 10)
            )
        {
            return Err(invalid.into());
        }
        Ok(Self {
            socket,
            settings,
            board,
            info,
            sequence: [0; 6],
            last: Instant::now(),
            rx_packets: 0,
            running: false,
            lease: None,
            keyed: false,
            streaming: false,
            last_rx: Instant::now(),
        })
    }
    pub fn destination(&self, offset: u16) -> SocketAddrV4 {
        SocketAddrV4::new(
            *self.settings.endpoint.ip(),
            self.settings.endpoint.port() + offset,
        )
    }
    fn send(&mut self, port: usize, packet: &mut [u8]) -> Result<()> {
        let start = if self.settings.protocol == 1 { 4 } else { 0 };
        packet[start..start + 4].copy_from_slice(&self.sequence[port].to_be_bytes());
        self.socket.send_to(packet, self.destination(port as u16))?;
        self.sequence[port] = self.sequence[port].wrapping_add(1);
        Ok(())
    }
    fn run_metis(&self) -> Result<()> {
        let mut packet = [0; 64];
        packet[..4].copy_from_slice(&[0xef, 0xfe, 4, self.running as u8]);
        self.socket.send_to(&packet, self.settings.endpoint)?;
        Ok(())
    }
    pub fn start(&mut self) -> Result<()> {
        self.running = true;
        if self.settings.protocol == 1 {
            self.control()?;
            self.run_metis()
        } else {
            let mut general = [0; 60];
            general[37] = 8; // 32-bit phase words
            general[38] = 1; // keep hardware timeout enabled
            general[59] = 1;
            self.send(0, &mut general)?;
            let mut ddc = [0; 1444];
            ddc[4] = if self.board >= 3 { 2 } else { 1 };
            ddc[7] = 1;
            ddc[18..20].copy_from_slice(&((self.info.rate_hz / 1000) as u16).to_be_bytes());
            ddc[22] = 24;
            self.send(1, &mut ddc)?;
            let mut duc = [0; 60];
            duc[4] = 1;
            duc[15] = 192;
            duc[16] = 24;
            duc[58..].fill(31);
            self.send(2, &mut duc)?;
            self.control()
        }
    }
    pub fn stop(&mut self) {
        self.running = false;
        self.lease = None;
        self.keyed = false;
        let _ = self.control();
        if self.settings.protocol == 1 {
            let _ = self.run_metis();
        }
    }
    fn discard_queued(&self, peer: SocketAddrV4, cancel: &Cancel) -> Result<u64> {
        let mut discarded = 0;
        let mut buf = [0; 1500];
        let until = Instant::now() + Duration::from_secs(2);
        loop {
            check_receive(cancel, until)?;
            match self.socket.recv_from(&mut buf) {
                Ok((len, addr)) if addr == peer.into() => {
                    if let Some((_, samples)) = self.decode(&buf[..len])? {
                        discarded += samples.len() as u64;
                    }
                }
                Ok(_) => continue,
                Err(e) if e.kind() == ErrorKind::WouldBlock => return Ok(discarded),
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                Err(e) => return Err(e.into()),
            }
        }
    }
    pub fn retune(&mut self, hz: i64, peer: SocketAddrV4, cancel: &Cancel) -> Result<u64> {
        if !(1..=60_000_000).contains(&hz) || self.lease.is_some() {
            return Err(INVALID_DRIVER.into());
        }
        // Samples already on the socket cannot count toward settling after the command.
        self.socket.set_nonblocking(true)?;
        let queued = self.discard_queued(peer, cancel);
        self.socket.set_nonblocking(false)?;
        let queued = queued?;
        if cancel.is_cancelled() {
            return Err(Cancelled.into());
        }
        self.info.rf_center_hz = hz;
        self.control()?;
        Ok(queued)
    }
    pub fn heartbeat(&mut self) -> Result<()> {
        self.last_rx = Instant::now();
        if self.settings.protocol == 1 {
            // Clock EP2 from EP6 so host scheduling jitter does not starve the FIFO.
            self.rx_packets += 1;
            if self.rx_packets >= self.info.rate_hz / 48000 {
                self.rx_packets = 0;
                if !self.streaming {
                    self.metis(&[])?
                }
            }
        } else if self.last.elapsed() >= Duration::from_millis(100) {
            self.control()?
        }
        Ok(())
    }
    pub fn control(&mut self) -> Result<()> {
        if self.settings.protocol == 1 {
            for _ in 0..3 {
                self.metis(&[])?
            }
            return Ok(());
        }
        let mut packet = [0; 1444];
        packet[4] = self.running as u8 | ((self.keyed as u8) << 1);
        let hz = self.info.rf_center_hz as u64;
        let phase = (((hz << 32) + 61_440_000) / 122_880_000) as u32;
        packet[9..13].copy_from_slice(&phase.to_be_bytes());
        packet[329..333].copy_from_slice(&phase.to_be_bytes());
        if self.keyed {
            packet[345] = self.settings.drive
        }
        // Alex 0, ANT1. Use HF bypass on the RX input.
        let rx = 1 << 12;
        let lpf = match hz {
            ..=2_000_000 => 23,
            2_000_001..=4_000_000 => 22,
            4_000_001..=7_300_000 => 21,
            7_300_001..=14_350_000 => 20,
            14_350_001..=21_450_000 => 31,
            21_450_001..=29_700_000 => 30,
            _ => 29,
        };
        let alex: u32 = rx | (1 << 24) | (1 << lpf) | ((self.keyed as u32) << 27);
        packet[1432..1436].copy_from_slice(&alex.to_be_bytes());
        packet[1443] = self.settings.attenuation_db;
        self.last = Instant::now();
        self.send(3, &mut packet)
    }
    fn metis(&mut self, samples: &[Complex32]) -> Result<()> {
        let mut packet = [0; 1032];
        packet[..4].copy_from_slice(&[0xef, 0xfe, 1, 2]);
        let hz = self.info.rf_center_hz as u32;
        let speed = (self.info.rate_hz / 48000).ilog2();
        let drive = if self.keyed { self.settings.drive } else { 0 };
        let controls = [
            (0, speed << 24),
            (2, hz),
            (4, hz),
            (18, u32::from(drive) << 24),
            (20, 0x20 | u32::from(self.settings.attenuation_db)),
            (0, speed << 24),
        ];
        let mut iq = samples.iter();
        for (i, frame) in packet[8..].as_chunks_mut::<512>().0.iter_mut().enumerate() {
            let (address, value) = controls[(self.sequence[0] % 3) as usize * 2 + i];
            frame[..3].fill(0x7f);
            frame[3] = address | self.keyed as u8;
            frame[4..8].copy_from_slice(&value.to_be_bytes());
            for (row, s) in frame[8..]
                .as_chunks_mut::<8>()
                .0
                .iter_mut()
                .zip(iq.by_ref())
            {
                // USB protocol 1.60 reverses the TX pair relative to RX.
                row[4..6].copy_from_slice(&((s.im * 32768.).round() as i16).to_be_bytes());
                row[6..].copy_from_slice(&((s.re * 32768.).round() as i16).to_be_bytes());
            }
        }
        self.last = Instant::now();
        self.send(0, &mut packet)
    }
    pub fn transmit(&mut self, samples: &[Complex32]) -> Result<()> {
        if self.settings.protocol == 1 {
            return self.metis(samples);
        }
        let mut packet = [0; 1444];
        for (row, s) in packet[4..].as_chunks_mut::<6>().0.iter_mut().zip(samples) {
            for (bytes, v) in row.as_chunks_mut::<3>().0.iter_mut().zip([s.re, s.im]) {
                let n = ((v * 8388608.).round() as i32).clamp(-8388608, 8388607);
                bytes.copy_from_slice(&n.to_be_bytes()[1..]);
            }
        }
        self.send(5, &mut packet)
    }
    pub fn decode(&self, p: &[u8]) -> Result<Option<(u32, Vec<Complex32>)>> {
        let invalid = "Invalid OpenHPSDR IQ packet.";
        if self.settings.protocol == 1 {
            if !p.starts_with(&[0xef, 0xfe, 1, 6]) {
                return Ok(None);
            }
            if p.len() != 1032 {
                return Err(invalid.into());
            }
            let mut data = Vec::with_capacity(126);
            for frame in p[8..].as_chunks::<512>().0 {
                if frame[..3] != [0x7f; 3] {
                    return Err(invalid.into());
                }
                if self.board == 6 && self.streaming && frame[3] >> 3 == 0 && frame[6] & 128 != 0 {
                    return Err("Hermes-Lite transmit FIFO error.".into());
                }
                data.extend(frame[8..].as_chunks::<8>().0.iter().map(sample));
            }
            Ok(Some((u32::from_be_bytes(p[4..8].try_into()?), data)))
        } else {
            if p.len() < 16 || p[12..14] != [0, 24] {
                return Err(invalid.into());
            }
            let count = u16::from_be_bytes([p[14], p[15]]) as usize;
            if !(1..=238).contains(&count) || p.len() != 16 + count * 6 {
                return Err(invalid.into());
            }
            Ok(Some((
                u32::from_be_bytes(p[..4].try_into()?),
                p[16..].as_chunks::<6>().0.iter().map(sample).collect(),
            )))
        }
    }
}
fn sample<const N: usize>(row: &[u8; N]) -> Complex32 {
    let signed = |i| i32::from_be_bytes([row[i], row[i + 1], row[i + 2], 0]) as f32 / 2147483648.;
    Complex32::new(signed(0), signed(3))
}
