//! In-memory IC-7760 CI-V peer for exercising the actual wire protocol.
use super::{PttTransport, Transport, decode_level, encode_level};
use crate::{
    Result,
    civ::{self, Frame, Parsed, Parser},
    radio::interfaces::PttKind,
};
use std::{
    collections::VecDeque,
    io::{Read, Write},
    net::TcpStream,
    time::Instant,
};

#[derive(Debug)]
pub struct Simulator {
    parser: Parser,
    output: VecDeque<u8>,
    address: u8,
    frequencies: [u64; 2],
    modes: [[u8; 3]; 2],
    power: u8,
    selected: u8,
    split: bool,
    tx: bool,
    dual: bool,
    timeout: u8,
    echo: bool,
    #[cfg(test)]
    pub(super) read_data: std::collections::HashMap<Vec<u8>, Vec<u8>>,
}

impl PttTransport for Simulator {
    fn set_line(&mut self, kind: PttKind, enabled: bool) -> Result<()> {
        if !matches!(kind, PttKind::SerialDtr | PttKind::SerialRts) {
            return Err("unsupported simulated PTT line".into());
        }
        self.tx = enabled;
        Ok(())
    }
}

impl Default for Simulator {
    fn default() -> Self {
        Self {
            parser: Parser::default(),
            output: VecDeque::new(),
            address: super::ADDRESS,
            frequencies: [14_074_000, 7_074_000],
            modes: [[1, 1, 1], [1, 1, 1]],
            power: 0,
            selected: 0,
            split: false,
            tx: false,
            dual: false,
            timeout: 0,
            echo: true,
            #[cfg(test)]
            read_data: Default::default(),
        }
    }
}

impl Simulator {
    pub fn queue_broadcast(&mut self, body: &[u8]) {
        self.output.extend(
            Frame {
                to: civ::BROADCAST,
                from: self.address,
                body: body.to_vec(),
            }
            .encode()
            .unwrap(),
        );
    }

    pub fn tx(&self) -> bool {
        self.tx
    }

    pub fn timeout_setting(&self) -> u8 {
        self.timeout
    }

    fn execute(&mut self, frame: Frame) {
        if frame.to != self.address {
            return;
        }
        if self.echo {
            self.output.extend(frame.encode().unwrap());
        }
        let data = frame.body.as_slice();
        let result: Option<Vec<u8>> = match data {
            [0x03] => Some(
                [
                    vec![0x03],
                    civ::encode_frequency(self.frequencies[self.selected as usize])
                        .unwrap()
                        .to_vec(),
                ]
                .concat(),
            ),
            [0x05, freq @ ..] if freq.len() == 5 => civ::decode_frequency(freq).ok().map(|hz| {
                self.frequencies[self.selected as usize] = hz;
                vec![civ::OK]
            }),
            [0x25, band] if *band < 2 => Some(
                [
                    vec![0x25, *band],
                    civ::encode_frequency(self.frequencies[*band as usize])
                        .unwrap()
                        .to_vec(),
                ]
                .concat(),
            ),
            [0x25, band, freq @ ..] if *band < 2 && freq.len() == 5 => {
                civ::decode_frequency(freq).ok().map(|hz| {
                    self.frequencies[*band as usize] = hz;
                    vec![civ::OK]
                })
            }
            [0x26, band] if *band < 2 => {
                Some([vec![0x26, *band], self.modes[*band as usize].to_vec()].concat())
            }
            [0x26, band, mode, d, filter]
                if *band < 2
                    && *d <= 3
                    && (1..=3).contains(filter)
                    && super::mode_name(*mode).is_ok() =>
            {
                self.modes[*band as usize] = [*mode, *d, *filter];
                Some(vec![civ::OK])
            }
            [0x06, mode] if super::mode_name(*mode).is_ok() => {
                self.modes[self.selected as usize][0] = *mode;
                Some(vec![civ::OK])
            }
            [0x07, 0xd2] => Some(vec![0x07, 0xd2, self.selected]),
            [0x07, 0xd0] => {
                self.selected = 0;
                Some(vec![civ::OK])
            }
            [0x07, 0xd1] => {
                self.selected = 1;
                Some(vec![civ::OK])
            }
            [0x07, 0xc0] => {
                self.dual = false;
                Some(vec![civ::OK])
            }
            [0x07, 0xc1] => {
                self.dual = true;
                Some(vec![civ::OK])
            }
            [0x07, 0xc2] => Some(vec![0x07, 0xc2, u8::from(self.dual)]),
            [0x0f] => Some(vec![0x0f, u8::from(self.split)]),
            [0x0f, value] if *value < 2 => {
                self.split = *value == 1;
                Some(vec![civ::OK])
            }
            [0x14, 0x0a] => Some([vec![0x14, 0x0a], encode_level(self.power).to_vec()].concat()),
            [0x14, 0x0a, a, b] => decode_level(&[*a, *b]).ok().map(|value| {
                self.power = value as u8;
                vec![civ::OK]
            }),
            [0x1c, 0x00] => Some(vec![0x1c, 0x00, u8::from(self.tx)]),
            [0x1c, 0x00, value] if *value < 2 => {
                self.tx = *value == 1;
                Some(vec![civ::OK])
            }
            [0x21, 0x02] => Some(vec![0x21, 0x02, 0]),
            [0x1a, 0x05, 0x00, 0x56] => Some(vec![0x1a, 0x05, 0x00, 0x56, self.timeout]),
            [0x1a, 0x05, 0x00, 0x56, value] if *value <= 5 => {
                self.timeout = *value;
                Some(vec![civ::OK])
            }
            [0x27, 0x10 | 0x11, value] if *value < 2 => Some(vec![civ::OK]),
            [0x15, meter @ (0x02 | 0x11 | 0x12 | 0x13)] => Some(vec![0x15, *meter, 0x01, 0x20]),
            [0x29, band, 0x15, 0x02] if *band < 2 => {
                Some(vec![0x29, *band, 0x15, 0x02, 0x01, 0x20])
            }
            _ => None,
        };
        #[cfg(test)]
        let result = self
            .read_data
            .get(data)
            .map(|payload| [data, payload.as_slice()].concat())
            .or(result);
        let reply = Frame {
            to: frame.from,
            from: self.address,
            body: result.unwrap_or_else(|| vec![civ::NG]),
        };
        self.output.extend(reply.encode().unwrap());
    }
}

impl Transport for Simulator {
    fn write_frame(&mut self, bytes: &[u8], _: Instant) -> Result<()> {
        for &byte in bytes {
            if let Some(Parsed::Frame(frame)) = self.parser.push(byte) {
                self.execute(frame);
            }
        }
        Ok(())
    }

    fn read_byte(&mut self, _: Instant) -> Result<Option<u8>> {
        Ok(self.output.pop_front())
    }
}

/// Serve one TCP CI-V connection until the peer disconnects.
pub fn serve_tcp(mut stream: TcpStream) -> Result<()> {
    let mut simulator = Simulator::default();
    let mut bytes = [0; 1024];
    loop {
        let count = stream.read(&mut bytes)?;
        if count == 0 {
            return Ok(());
        }
        simulator.write_frame(&bytes[..count], Instant::now())?;
        let output: Vec<_> = simulator.output.drain(..).collect();
        stream.write_all(&output)?;
    }
}

/// Create a Unix pseudo-terminal and serve its master until interrupted.
#[cfg(unix)]
pub fn serve_pty() -> Result<()> {
    use serialport::SerialPort;
    let (mut master, mut slave) = serialport::TTYPort::pair()?;
    slave.set_exclusive(false)?;
    let path = slave.name().ok_or("pseudo-terminal has no device path")?;
    println!("CI-V simulator pseudo-terminal: {path}");
    std::io::stdout().flush()?;
    let mut simulator = Simulator::default();
    let mut bytes = [0; 1024];
    loop {
        match master.read(&mut bytes) {
            Ok(0) => return Ok(()),
            Ok(count) => {
                simulator.write_frame(&bytes[..count], Instant::now())?;
                let output: Vec<_> = simulator.output.drain(..).collect();
                master.write_all(&output)?;
            }
            Err(error) if error.kind() == std::io::ErrorKind::TimedOut => continue,
            Err(error) => return Err(error.into()),
        }
    }
}
