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
    #[cfg(test)]
    fn idle_clock(start: Instant) -> impl FnMut() -> Instant {
        crate::radio::icom::simulated_idle_clock(start)
    }

    fn buffered_bytes(&self) -> Result<usize> {
        Ok(self.output.len())
    }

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

#[cfg(test)]
mod invalid_replies {
    use super::super::{ADDRESS, Ic7760, MAIN, PttHandle, ReceiverId, SUB, SharedRadio};
    use super::*;
    use crate::radio::interfaces::{MeterControl, PttControl, RigControl};
    use std::time::Duration;

    // Like a slow radio, this scripted peer exposes no bytes during idle
    // checks. The genuine reply can arrive after the next request is sent.
    #[derive(Default)]
    struct Peer {
        sim: Simulator,
        fault: Option<(Vec<u8>, Vec<u8>)>,
        writes: usize,
    }

    impl Peer {
        fn inject(&mut self, query: &[u8], payload: &[u8]) {
            self.fault = Some((query.to_vec(), payload.to_vec()));
        }
    }

    impl Transport for Peer {
        fn idle_clock(start: Instant) -> impl FnMut() -> Instant {
            Simulator::idle_clock(start)
        }

        fn write_frame(&mut self, bytes: &[u8], deadline: Instant) -> Result<()> {
            self.writes += 1;
            let command = &bytes[4..bytes.len() - 1];
            if let Some((query, payload)) = &self.fault
                && command == query.as_slice()
            {
                self.sim.output.extend([0xfe, 0xfe, 0xe0, ADDRESS]);
                self.sim.output.extend(command);
                self.sim.output.extend(payload);
                self.sim.output.push_back(0xfd);
                self.fault = None;
            }
            self.sim.write_frame(bytes, deadline)
        }

        fn read_byte(&mut self, deadline: Instant) -> Result<Option<u8>> {
            self.sim.read_byte(deadline)
        }
    }

    impl PttTransport for Peer {
        fn set_line(&mut self, kind: PttKind, enabled: bool) -> Result<()> {
            self.sim.set_line(kind, enabled)
        }
    }

    fn deadline() -> Instant {
        Instant::now() + Duration::from_secs(1)
    }

    fn transmitting(shared: &SharedRadio<Peer>) -> bool {
        shared
            .with_radio(|rig| Ok(rig.bus.transport.sim.tx()))
            .unwrap()
    }

    #[test]
    fn a_malformed_dial_reply_cannot_shift_the_following_read() {
        for (index, name) in [(0, MAIN), (1, SUB)] {
            for malformed in [
                &[][..],
                &[1, 2, 3, 4],
                &[0, 0x0a, 0, 0, 0],
                &[0; 5],
                &[0x99, 0x99, 2, 0, 0],
                &[1, 0, 0, 0x60, 0],
                &[0, 0, 0, 0x70, 0],
                &[0, 0x40, 7, 0x14, 1],
                &[0; 6],
            ] {
                let mut peer = Peer::default();
                peer.sim.frequencies[index] = 7_074_000;
                peer.inject(&[0x25, index as u8], malformed);
                let mut rig = Ic7760::new(peer, ADDRESS);
                let receiver = ReceiverId(name.into());
                assert!(rig.frequency(&receiver).is_err());
                let queued = rig.bus.transport.sim.output.clone();
                assert!(!queued.is_empty());
                rig.bus.transport.sim.frequencies[index] = 14_074_000;
                let next = rig.frequency(&receiver);
                assert!(next.is_err(), "accepted the old dial {next:?}");
                assert!(rig.poll_broadcast(deadline()).is_err());
                assert!(rig.set_frequency_for(&receiver, 21_074_000).is_err());
                assert_eq!(rig.bus.transport.writes, 1);
                assert_eq!(rig.bus.transport.sim.output, queued);
            }
        }
    }

    #[test]
    fn local_frequency_errors_do_not_disturb_either_receiver() {
        let mut rig = Ic7760::new(Peer::default(), ADDRESS);
        let sub = ReceiverId(SUB.into());
        rig.set_frequency(30_000).unwrap();
        rig.set_frequency_for(&sub, 60_000_000).unwrap();
        for hz in [0, 29_999, 60_000_001, 114_074_000, 9_999_999_999] {
            assert!(rig.set_frequency(hz).is_err());
            assert!(rig.set_frequency_for(&sub, hz).is_err());
        }
        assert_eq!(rig.bus.transport.writes, 2);
        assert_eq!(rig.frequency(&ReceiverId(MAIN.into())).unwrap(), 30_000);
        assert_eq!(rig.frequency(&sub).unwrap(), 60_000_000);
    }

    #[test]
    fn a_bad_mode_stops_before_the_follow_up_frequency_query() {
        for payload in [&[0x7f, 0, 1][..], &[1, 4, 2], &[1, 1, 0], &[1, 1]] {
            let mut peer = Peer::default();
            peer.inject(&[0x26, 0], payload);
            let mut rig = Ic7760::new(peer, ADDRESS);
            assert!(rig.read_mode(&ReceiverId(MAIN.into())).is_err());
            assert!(rig.frequency(&ReceiverId(SUB.into())).is_err());
            assert_eq!(rig.bus.transport.writes, 1);
        }
    }

    #[test]
    fn malformed_indicators_and_levels_do_not_leave_usable_replies() {
        for (command, payload) in [
            (&[0x07, 0xc2][..], &[2][..]),
            (&[0x07, 0xd2], &[2]),
            (&[0x0f], &[0, 1]),
            (&[0x1c, 0], &[2]),
            (&[0x14, 0x0a], &[0x02, 0x56]),
            (&[0x29, 1, 0x15, 2], &[0x00, 0x0a]),
            (&[0x15, 0x11], &[0]),
            (&[0x15, 0x12], &[0x03, 0]),
            (&[0x15, 0x13], &[0, 0x1a]),
        ] {
            let mut peer = Peer::default();
            peer.inject(command, payload);
            let mut rig = Ic7760::new(peer, ADDRESS);
            match command {
                [0x07, 0xc2] => assert!(rig.dual_watch().is_err()),
                [0x1c, 0] => assert!(rig.tx_active().is_err()),
                [0x14, _] => assert!(rig.power().is_err()),
                [0x15 | 0x29, ..] => assert!(rig.meters(&ReceiverId(SUB.into())).is_err()),
                _ => assert!(rig.state().is_err()),
            }
            assert!(rig.bus.transport.fault.is_none());
            assert!(rig.set_power_raw(200).is_err());
            assert_eq!(rig.bus.transport.sim.power, 0);
        }
    }

    #[test]
    fn only_malformed_timeout_readback_requires_reconnection() {
        for payload in [&[0][..], &[2], &[5], &[6], &[], &[1, 0]] {
            let mut peer = Peer::default();
            peer.inject(&[0x1a, 5, 0, 0x56], payload);
            let shared = SharedRadio::new(Ic7760::new(peer, ADDRESS));
            assert!(PttHandle::enable_shared(shared.clone(), PttKind::Cat).is_err());
            let result = shared.with_radio(|rig| rig.tx_active());
            assert_eq!(result.ok(), matches!(payload, [0..=5]).then_some(false));
        }
    }

    #[test]
    fn a_malformed_dial_guard_cannot_authorize_a_later_key() {
        for (command, payload) in [
            (&[0x0f][..], &[2][..]),
            (&[0x03], &[0x0a, 0, 0, 0, 0]),
            (&[0x03], &[0; 5]),
            (&[0x03], &[1, 0, 0, 0x60, 0]),
            (&[0x03], &[0, 0, 0, 0x70, 0]),
            (&[0x03], &[0, 0x40, 7, 0x14, 1]),
        ] {
            let mut peer = Peer::default();
            peer.inject(command, payload);
            let shared = SharedRadio::new(Ic7760::new(peer, ADDRESS));
            let ptt =
                PttHandle::enable_shared_at_dial(shared.clone(), PttKind::Cat, Some(14_074_000))
                    .unwrap();
            let before = shared
                .with_radio(|rig| Ok(rig.bus.transport.writes))
                .unwrap();
            for _ in 0..2 {
                assert!(ptt.key(ptt.prepare_key().unwrap(), deadline()).is_err());
                assert!(!transmitting(&shared));
                let writes = shared
                    .with_radio(|rig| Ok(rig.bus.transport.writes))
                    .unwrap();
                assert_eq!(writes - before, if command == [0x0f] { 1 } else { 2 });
            }
        }
    }

    #[test]
    fn a_bad_release_readback_blocks_the_next_key() {
        let shared = SharedRadio::new(Ic7760::new(Peer::default(), ADDRESS));
        let ptt = PttHandle::enable_shared(shared.clone(), PttKind::SerialRts).unwrap();
        ptt.key(ptt.prepare_key().unwrap(), deadline()).unwrap();
        shared
            .with_radio(|rig| {
                assert!(rig.bus.transport.sim.tx());
                rig.bus.transport.inject(&[0x1c, 0], &[2]);
                Ok(())
            })
            .unwrap();
        assert!(ptt.release(deadline()).is_err());
        assert!(!transmitting(&shared));
        assert!(ptt.key(ptt.prepare_key().unwrap(), deadline()).is_err());
        assert!(!transmitting(&shared));
    }

    #[test]
    fn invalid_data_blocks_another_key_but_still_attempts_release() {
        for kind in [PttKind::Cat, PttKind::SerialRts, PttKind::SerialDtr] {
            let mut peer = Peer::default();
            peer.inject(&[0x25, 0], &[]);
            let shared = SharedRadio::new(Ic7760::new(peer, ADDRESS));
            let ptt = PttHandle::enable_shared(shared.clone(), kind).unwrap();
            ptt.key(ptt.prepare_key().unwrap(), deadline()).unwrap();
            shared
                .with_radio(|rig| {
                    assert!(rig.bus.transport.sim.tx());
                    assert!(rig.frequency(&ReceiverId(MAIN.into())).is_err());
                    Ok(())
                })
                .unwrap();
            assert!(ptt.release(deadline()).is_err());
            assert!(!transmitting(&shared));
            assert!(ptt.key(ptt.prepare_key().unwrap(), deadline()).is_err());
            assert!(!transmitting(&shared));
        }
    }
}
