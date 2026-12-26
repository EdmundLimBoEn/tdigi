//! CAT control through Hamlib's separately running rigctld TCP daemon.
use crate::{
    Result,
    radio::{
        interfaces::{
            PowerSetting, ReceiverControl, ReceiverId, ReceiverState, RigControl, RigState,
        },
        registry::{Manifest, SampleRates, VendorDriver},
    },
};
use std::{
    io::{self, Read, Write},
    net::{SocketAddr, TcpStream},
    time::{Duration, Instant},
};

pub const MANIFEST: Manifest = Manifest {
    id: "rigctld",
    label: "Hamlib rigctld",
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
    vendor_driver: VendorDriver::No,
};

#[derive(Debug)]
enum ProtocolError {
    Timeout,
    Transport,
    Invalid,
    ModeMismatch,
    Rejected(i32),
}

impl std::fmt::Display for ProtocolError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Timeout => f.write_str("Radio timed out. Check the rigctld connection."),
            Self::Transport => {
                f.write_str("Connection failed. Check the rigctld address and port.")
            }
            Self::Invalid => f.write_str("Invalid rigctld response. Check the daemon version."),
            Self::ModeMismatch => {
                f.write_str("rigctld reported a different mode. Check the radio settings.")
            }
            Self::Rejected(code) => {
                write!(f, "Radio rejected the command. Check Hamlib error {code}")
            }
        }
    }
}
impl std::error::Error for ProtocolError {}

fn io_error(error: io::Error) -> ProtocolError {
    if matches!(
        error.kind(),
        io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
    ) {
        ProtocolError::Timeout
    } else {
        ProtocolError::Transport
    }
}

fn remaining(deadline: Instant) -> std::result::Result<Duration, ProtocolError> {
    deadline
        .checked_duration_since(Instant::now())
        .filter(|d| !d.is_zero())
        .ok_or(ProtocolError::Timeout)
}

fn read_line(
    stream: &mut TcpStream,
    deadline: Instant,
) -> std::result::Result<String, ProtocolError> {
    let mut bytes = Vec::with_capacity(32);
    while bytes.len() < 128 {
        stream
            .set_read_timeout(Some(remaining(deadline)?))
            .map_err(io_error)?;
        let mut byte = [0];
        match stream.read(&mut byte) {
            Ok(0) => return Err(ProtocolError::Transport),
            Ok(_) if byte[0] == b'\n' => {
                if bytes.last() == Some(&b'\r') {
                    bytes.pop();
                }
                return String::from_utf8(bytes).map_err(|_| ProtocolError::Invalid);
            }
            Ok(_) => bytes.push(byte[0]),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(io_error(error)),
        }
    }
    Err(ProtocolError::Invalid)
}

fn reply_error(line: &str) -> std::result::Result<Option<i32>, ProtocolError> {
    match line.strip_prefix("RPRT ") {
        Some(code) => code
            .parse::<i32>()
            .map(Some)
            .map_err(|_| ProtocolError::Invalid),
        None => Ok(None),
    }
}

/// Operations share a connection and have total deadlines. A timed-out write
/// may still have reached the rig; callers must read back its state.
pub struct Rigctld {
    address: SocketAddr,
    timeout: Duration,
    socket: Option<TcpStream>,
}

impl Rigctld {
    pub fn new(address: SocketAddr, timeout: Duration) -> Result<Self> {
        if address.port() == 0 || timeout.is_zero() || timeout > Duration::from_secs(30) {
            return Err("Invalid rigctld settings. Check the endpoint and timeout.".into());
        }
        Ok(Self {
            address,
            timeout,
            socket: None,
        })
    }

    fn request(
        &mut self,
        command: &str,
        values: usize,
    ) -> std::result::Result<Vec<String>, ProtocolError> {
        self.request_until(command, values, Instant::now() + self.timeout)
    }

    fn request_until(
        &mut self,
        command: &str,
        values: usize,
        deadline: Instant,
    ) -> std::result::Result<Vec<String>, ProtocolError> {
        let mut socket = match self.socket.take() {
            Some(socket) => socket,
            None => {
                TcpStream::connect_timeout(&self.address, remaining(deadline)?).map_err(io_error)?
            }
        };
        let result = request_on(&mut socket, command, values, deadline);
        if result.is_ok() || matches!(result, Err(ProtocolError::Rejected(_))) {
            self.socket = Some(socket);
        }
        result
    }

    fn parsed<T>(&mut self, result: std::result::Result<T, ProtocolError>) -> Result<T> {
        if result.is_err() {
            self.socket = None;
        }
        result.map_err(Into::into)
    }

    pub fn frequency(&mut self) -> Result<u64> {
        let lines = self.request("f\n", 1)?;
        let parsed = lines[0]
            .parse::<u64>()
            .map_err(|_| ProtocolError::Invalid)
            .and_then(|hz| {
                if hz == 0 || hz > i64::MAX as u64 {
                    Err(ProtocolError::Invalid)
                } else {
                    Ok(hz)
                }
            });
        self.parsed(parsed)
    }

    pub fn mode(&mut self) -> Result<(String, i32)> {
        let lines = self.request("m\n", 2)?;
        let result = (|| {
            if !valid_token(&lines[0]) {
                return Err(ProtocolError::Invalid);
            }
            Ok((lines[0].clone(), parse_width(&lines[1])?))
        })();
        self.parsed(result)
    }

    fn split(&mut self) -> Result<(bool, String)> {
        let lines = self.request("s\n", 2)?;
        let result = (|| {
            let enabled = match lines[0].as_str() {
                "0" => false,
                "1" => true,
                _ => return Err(ProtocolError::Invalid),
            };
            if !valid_token(&lines[1]) {
                return Err(ProtocolError::Invalid);
            }
            Ok((enabled, lines[1].clone()))
        })();
        self.parsed(result)
    }

    fn optional(&mut self, command: &str) -> Result<Option<String>> {
        match self.request(command, 1) {
            Ok(lines) => Ok(Some(lines[0].clone())),
            Err(ProtocolError::Rejected(-4 | -11)) => Ok(None),
            Err(error) => Err(error.into()),
        }
    }
}

fn request_on(
    socket: &mut TcpStream,
    command: &str,
    values: usize,
    deadline: Instant,
) -> std::result::Result<Vec<String>, ProtocolError> {
    let mut bytes = command.as_bytes();
    while !bytes.is_empty() {
        socket
            .set_write_timeout(Some(remaining(deadline)?))
            .map_err(io_error)?;
        match socket.write(bytes) {
            Ok(0) => return Err(ProtocolError::Transport),
            Ok(n) => bytes = &bytes[n..],
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(io_error(error)),
        }
    }
    let mut lines = Vec::with_capacity(values);
    for _ in 0..values.max(1) {
        let line = read_line(socket, deadline)?;
        if let Some(code) = reply_error(&line)? {
            return if code == 0 {
                if values == 0 {
                    Ok(lines)
                } else {
                    Err(ProtocolError::Invalid)
                }
            } else {
                Err(ProtocolError::Rejected(code))
            };
        }
        if values == 0 {
            return Err(ProtocolError::Invalid);
        }
        lines.push(line);
    }
    Ok(lines)
}

fn valid_token(token: &str) -> bool {
    !token.is_empty()
        && token.len() <= 32
        && token
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

fn parse_width(value: &str) -> std::result::Result<i32, ProtocolError> {
    value
        .parse::<i32>()
        .ok()
        .filter(|width| (-1..=1_000_000).contains(width))
        .ok_or(ProtocolError::Invalid)
}

fn canonical_mode(mode: &str) -> &str {
    // Hamlib 4.5.5 pairs these spellings in the mode table in src/misc.c.
    match mode {
        "CW-R" => "CWR",
        "RTTY-R" => "RTTYR",
        "USB-D" => "PKTUSB",
        "LSB-D" => "PKTLSB",
        "FM-D" => "PKTFM",
        "AM-D" => "PKTAM",
        _ => mode,
    }
}

fn current(receiver: &ReceiverId) -> Result<()> {
    if receiver.0 == "current" {
        Ok(())
    } else {
        Err("Wrong receiver. Select the active VFO.".into())
    }
}

impl RigControl for Rigctld {
    fn state(&mut self) -> Result<RigState> {
        let frequency_hz = self.frequency()?;
        let (mode, _) = self.mode()?;
        let (split, _) = self.split()?;
        let power = self
            .optional("l RFPOWER\n")?
            .map(|value| {
                let value = value.parse::<f64>().map_err(|_| ProtocolError::Invalid)?;
                if !value.is_finite() || !(0.0..=1.0).contains(&value) {
                    return Err(ProtocolError::Invalid);
                }
                Ok(PowerSetting::Native {
                    value: (value * 1_000_000.0).round() as u32,
                    maximum: 1_000_000,
                })
            })
            .transpose();
        let power = self.parsed(power)?;
        let ptt = self
            .optional("t\n")?
            .map(|value| match value.as_str() {
                "0" => Ok(false),
                "1" | "2" | "3" => Ok(true),
                _ => Err(ProtocolError::Invalid),
            })
            .transpose();
        let ptt = self.parsed(ptt)?;
        Ok(RigState {
            frequency_hz,
            mode,
            split,
            power,
            ptt,
        })
    }

    fn set_frequency(&mut self, hz: u64) -> Result<()> {
        if hz == 0 || hz > i64::MAX as u64 {
            return Err("Invalid frequency. Check the radio range.".into());
        }
        self.request(&format!("F {hz}\n"), 0)?;
        Ok(())
    }

    fn set_mode(&mut self, mode: &str) -> Result<()> {
        if !valid_token(mode) {
            return Err("Unsupported mode or filter. Check the radio settings.".into());
        }
        let deadline = Instant::now() + self.timeout;
        self.request_until(&format!("M {mode} 0\n"), 0, deadline)?;
        let readback = self.request_until("m\n", 2, deadline).and_then(|lines| {
            remaining(deadline)?;
            parse_width(&lines[1])?;
            if canonical_mode(&lines[0]) != canonical_mode(mode) {
                return Err(ProtocolError::ModeMismatch);
            }
            Ok(())
        });
        // Even a rejection can follow a partial mode reply and leave its width queued.
        self.parsed(readback)
    }

    fn set_split(&mut self, enabled: bool) -> Result<()> {
        let (_, tx_vfo) = self.split()?;
        self.request(&format!("S {} {tx_vfo}\n", u8::from(enabled)), 0)?;
        Ok(())
    }

    fn set_power(&mut self, power: PowerSetting) -> Result<()> {
        let PowerSetting::Native { value, maximum } = power else {
            return Err("Invalid power level. Check the radio settings.".into());
        };
        if maximum == 0 || value > maximum {
            return Err("Invalid power level. Check the radio settings.".into());
        }
        self.request(
            &format!("L RFPOWER {:.6}\n", f64::from(value) / f64::from(maximum)),
            0,
        )?;
        Ok(())
    }
}

impl ReceiverControl for Rigctld {
    fn receiver_state(&mut self, receiver: &ReceiverId) -> Result<ReceiverState> {
        current(receiver)?;
        let frequency_hz = self.frequency()?;
        let (mode, _) = self.mode()?;
        Ok(ReceiverState {
            frequency_hz,
            mode,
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
            return Err("Unsupported mode or filter. Check the radio settings.".into());
        }
        self.set_mode(&state.mode)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{BufRead, BufReader},
        net::TcpListener,
        thread,
    };

    const PEER_TIMEOUT: Duration = Duration::from_secs(3);

    fn accept_peer(listener: &TcpListener) -> TcpStream {
        listener.set_nonblocking(true).unwrap();
        let deadline = Instant::now() + PEER_TIMEOUT;
        loop {
            match listener.accept() {
                Ok((socket, _)) => {
                    socket.set_nonblocking(false).unwrap();
                    socket.set_read_timeout(Some(PEER_TIMEOUT)).unwrap();
                    socket.set_write_timeout(Some(PEER_TIMEOUT)).unwrap();
                    return socket;
                }
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                    assert!(Instant::now() < deadline, "missing rigctld connection");
                    thread::yield_now();
                }
                Err(error) => panic!("{error}"),
            }
        }
    }

    fn scripted_rig(connections: &[&[(&str, &str)]], check: impl FnOnce(&mut Rigctld)) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut rig = Rigctld::new(listener.local_addr().unwrap(), PEER_TIMEOUT).unwrap();
        thread::scope(|scope| {
            scope.spawn(|| {
                for &commands in connections {
                    let mut socket = accept_peer(&listener);
                    for &(expected, reply) in commands {
                        let mut command = vec![0; expected.len()];
                        socket.read_exact(&mut command).unwrap();
                        assert_eq!(command, expected.as_bytes());
                        socket.write_all(reply.as_bytes()).unwrap();
                    }
                }
            });
            check(&mut rig);
        });
    }

    #[test]
    fn cat_operations_round_trip_against_a_stateful_server() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let mut frequency = 14_074_000_u64;
            let mut mode = String::from("USB");
            let mut split = false;
            let mut power = 0.25_f64;
            let mut socket = accept_peer(&listener);
            let deadline = Instant::now() + Duration::from_secs(10);
            while let Ok(line) = read_line(&mut socket, deadline) {
                let parts: Vec<_> = line.split_whitespace().collect();
                let reply = match parts.as_slice() {
                    ["f"] => format!("{frequency}\n"),
                    ["m"] => format!("{mode}\n2400\n"),
                    ["s"] => format!("{}\nVFOB\n", u8::from(split)),
                    ["t"] => "0\n".into(),
                    ["l", "RFPOWER"] => format!("{power:.6}\n"),
                    ["F", value] => {
                        frequency = value.parse().unwrap();
                        "RPRT 0\n".into()
                    }
                    ["M", value, "0"] => {
                        mode = (*value).into();
                        "RPRT 0\n".into()
                    }
                    ["S", value, "VFOB"] => {
                        split = *value == "1";
                        "RPRT 0\n".into()
                    }
                    ["L", "RFPOWER", value] => {
                        power = value.parse().unwrap();
                        "RPRT 0\n".into()
                    }
                    _ => panic!("unexpected command"),
                };
                for part in reply.as_bytes().chunks(2) {
                    socket.write_all(part).unwrap();
                }
            }
        });
        let mut rig = Rigctld::new(address, Duration::from_secs(2)).unwrap();
        let before = rig.state().unwrap();
        assert_eq!(
            (before.frequency_hz, before.mode.as_str(), before.split),
            (14_074_000, "USB", false)
        );
        assert_eq!(
            before.power,
            Some(PowerSetting::Native {
                value: 250_000,
                maximum: 1_000_000
            })
        );
        assert_eq!(before.ptt, Some(false));
        rig.set_frequency(7_074_000).unwrap();
        rig.set_mode("CW").unwrap();
        rig.set_split(true).unwrap();
        rig.set_power(PowerSetting::Native {
            value: 1,
            maximum: 2,
        })
        .unwrap();
        let after = rig.state().unwrap();
        assert_eq!(
            (after.frequency_hz, after.mode.as_str(), after.split),
            (7_074_000, "CW", true)
        );
        assert_eq!(
            after.power,
            Some(PowerSetting::Native {
                value: 500_000,
                maximum: 1_000_000
            })
        );
        let rx = rig.receiver_state(&ReceiverId("current".into())).unwrap();
        assert_eq!((rx.frequency_hz, rx.mode.as_str()), (7_074_000, "CW"));
        assert!(rig.receiver_state(&ReceiverId("sub".into())).is_err());
        drop(rig);
        server.join().unwrap();
    }

    #[test]
    fn acknowledged_mode_changes_must_match_the_readback() {
        for (mode, reply) in [
            ("CW", "USB\n2400\n"),
            ("UNKNOWN", "CW\n500\n"),
            ("USB", "usb\n2400\n"),
            ("usb", "USB\n2400\n"),
            ("USB", "USB-D\n2400\n"),
        ] {
            let command = format!("M {mode} 0\n");
            scripted_rig(&[&[(&command, "RPRT 0\n"), ("m\n", reply)]], |rig| {
                let error = rig.set_mode(mode).unwrap_err();
                assert!(
                    matches!(
                        error.downcast_ref::<ProtocolError>(),
                        Some(ProtocolError::ModeMismatch)
                    ),
                    "{mode} with {reply:?}: {error}"
                );
            });
        }
    }

    #[test]
    fn mode_readback_accepts_hamlib_aliases_and_consumes_the_width() {
        for (mode, reply) in [
            ("USB", "USB\r\n2400\r\n"),
            ("CWR", "CW-R\n-1\n"),
            ("RTTYR", "RTTY-R\n0\n"),
            ("PKTUSB", "USB-D\n1000000\n"),
            ("PKTLSB", "LSB-D\n2400\n"),
            ("PKTFM", "FM-D\n12000\n"),
            ("PKTAM", "AM-D\n6000\n"),
        ] {
            let command = format!("M {mode} 0\n");
            scripted_rig(
                &[&[(&command, "RPRT 0\n"), ("m\n", reply), ("f\n", "7074000\n")]],
                |rig| {
                    rig.set_mode(mode).unwrap();
                    assert_eq!(rig.frequency().unwrap(), 7_074_000);
                },
            );
        }
    }

    #[test]
    fn invalid_or_rejected_mode_requests_skip_verification() {
        scripted_rig(
            &[&[("M CW 0\n", "RPRT -9\n"), ("f\n", "7074000\n")]],
            |rig| {
                assert!(rig.set_mode("CW--R").is_err());
                let error = rig.set_mode("CW").unwrap_err();
                assert!(matches!(
                    error.downcast_ref::<ProtocolError>(),
                    Some(ProtocolError::Rejected(-9))
                ));
                assert_eq!(rig.frequency().unwrap(), 7_074_000);
            },
        );
    }

    #[test]
    fn bad_mode_readbacks_cannot_supply_the_next_frequency() {
        for reply in [
            "C-W\n2400\n99999999\n",
            "CW\ninvalid\n99999999\n",
            "CW\n-2\n99999999\n",
            "CW\n1000001\n99999999\n",
            "CW\nRPRT -9\n2400\n",
            "CW\n240",
            "CW\n",
        ] {
            scripted_rig(
                &[
                    &[("M CW 0\n", "RPRT 0\n"), ("m\n", reply)],
                    &[("f\n", "7074000\n")],
                ],
                |rig| {
                    assert!(rig.set_mode("CW").is_err(), "{reply:?}");
                    assert!(rig.socket.is_none(), "{reply:?}");
                    assert_eq!(rig.frequency().unwrap(), 7_074_000);
                },
            );
        }
    }

    #[test]
    fn control_registry_does_not_advertise_samples_or_transmit() {
        let manifest = crate::radio::registry::control_manifests()
            .find(|manifest| manifest.id == "rigctld")
            .unwrap();
        assert!(manifest.cat && manifest.enabled);
        assert!(!manifest.rx_iq && !manifest.rx_audio);
        assert!(!manifest.tx_audio && !manifest.tx_iq && manifest.ptt_kinds.is_empty());
        assert!(!crate::radio::registry::enabled_source_types().contains(&"rigctld"));
    }

    fn one_reply(reply: Vec<u8>) -> (Rigctld, thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let rig = Rigctld::new(listener.local_addr().unwrap(), Duration::from_secs(2)).unwrap();
        let server = thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            let mut line = String::new();
            BufReader::new(&socket).read_line(&mut line).unwrap();
            socket.write_all(&reply).unwrap();
        });
        (rig, server)
    }

    #[test]
    fn malformed_rejected_and_truncated_replies_fail_closed() {
        for bytes in [
            b"RPRT -9\n".to_vec(),
            b"RPRT 0\n".to_vec(),
            b"-1\n".to_vec(),
            b"123".to_vec(),
            b"\xff\n".to_vec(),
            [vec![b'9'; 129], vec![b'\n']].concat(),
        ] {
            let (mut rig, server) = one_reply(bytes);
            assert!(rig.frequency().is_err());
            server.join().unwrap();
        }
        let (mut rig, server) = one_reply(b"RPRT -4\n".to_vec());
        assert!(rig.set_frequency(14_074_000).is_err());
        server.join().unwrap();
        assert!(rig.set_frequency(0).is_err());
        assert!(rig.set_mode("USB\nT 1").is_err());
        assert!(
            rig.set_power(PowerSetting::Native {
                value: 2,
                maximum: 1
            })
            .is_err()
        );
    }

    #[test]
    fn unsupported_optional_state_is_not_reported_as_rx_or_zero_power() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(socket.try_clone().unwrap());
            for reply in [
                "14074000\n",
                "USB\n2400\n",
                "0\nVFOB\n",
                "RPRT -4\n",
                "RPRT -11\n",
            ] {
                let mut request = String::new();
                reader.read_line(&mut request).unwrap();
                socket.write_all(reply.as_bytes()).unwrap();
            }
        });
        let state = Rigctld::new(address, Duration::from_secs(2))
            .unwrap()
            .state()
            .unwrap();
        assert_eq!(state.ptt, None);
        assert_eq!(state.power, None);
        server.join().unwrap();
    }

    #[test]
    fn stalled_peer_obeys_the_total_deadline() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (socket, _) = listener.accept().unwrap();
            let mut line = String::new();
            BufReader::new(&socket).read_line(&mut line).unwrap();
            thread::sleep(Duration::from_millis(150));
        });
        let mut rig = Rigctld::new(address, Duration::from_millis(50)).unwrap();
        let started = Instant::now();
        assert!(matches!(
            rig.frequency().unwrap_err().downcast_ref::<ProtocolError>(),
            Some(ProtocolError::Timeout)
        ));
        assert!(started.elapsed() < Duration::from_secs(2));
        server.join().unwrap();
    }

    #[test]
    fn a_trickling_reply_cannot_extend_the_command_deadline() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            let mut request = String::new();
            BufReader::new(&socket).read_line(&mut request).unwrap();
            for byte in b"14074000\n" {
                if socket.write_all(&[*byte]).is_err() {
                    break;
                }
                thread::sleep(Duration::from_millis(20));
            }
        });
        let mut rig = Rigctld::new(address, Duration::from_millis(65)).unwrap();
        let started = Instant::now();
        assert!(matches!(
            rig.frequency().unwrap_err().downcast_ref::<ProtocolError>(),
            Some(ProtocolError::Timeout)
        ));
        assert!(started.elapsed() < Duration::from_secs(2));
        server.join().unwrap();
    }

    #[test]
    fn malformed_response_discards_the_connection_before_retry() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (mut first, _) = listener.accept().unwrap();
            let mut line = String::new();
            BufReader::new(&first).read_line(&mut line).unwrap();
            first.write_all(b"0\n99999999\n").unwrap();
            let (mut second, _) = listener.accept().unwrap();
            line.clear();
            BufReader::new(&second).read_line(&mut line).unwrap();
            second.write_all(b"14074000\n").unwrap();
        });
        let mut rig = Rigctld::new(address, Duration::from_secs(2)).unwrap();
        assert!(rig.frequency().is_err());
        assert_eq!(rig.frequency().unwrap(), 14_074_000);
        server.join().unwrap();
    }

    #[test]
    fn token_and_reply_parsers_handle_adversarial_input() {
        let mut state = 11_u64;
        for length in 0..256 {
            let bytes: Vec<_> = (0..length)
                .map(|_| {
                    state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
                    (state >> 32) as u8
                })
                .collect();
            let text = String::from_utf8_lossy(&bytes);
            let _ = valid_token(&text);
            let _ = reply_error(&text);
        }
        for token in ["", "USB\nT 1", "A B", "a;T", &"x".repeat(33)] {
            assert!(!valid_token(token));
        }
        assert!(reply_error("RPRT nope").is_err());
        assert_eq!(reply_error("RPRT -9").unwrap(), Some(-9));
    }

    #[test]
    #[ignore = "requires the Hamlib rigctld executable"]
    fn hamlib_dummy_supports_frequency_and_mode_round_trip() {
        use std::process::{Child, Command, Stdio};
        struct Daemon(Child);
        impl Drop for Daemon {
            fn drop(&mut self) {
                let _ = self.0.kill();
                let _ = self.0.wait();
            }
        }
        let reserved = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = reserved.local_addr().unwrap();
        drop(reserved);
        let mut daemon = Daemon(
            Command::new("rigctld")
                .args([
                    "-m",
                    "1",
                    "-T",
                    "127.0.0.1",
                    "-t",
                    &address.port().to_string(),
                    "-P",
                    "RIG",
                ])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .unwrap(),
        );
        let deadline = Instant::now() + Duration::from_secs(5);
        while TcpStream::connect_timeout(&address, Duration::from_millis(50)).is_err() {
            assert!(Instant::now() < deadline, "rigctld did not start");
            assert!(daemon.0.try_wait().unwrap().is_none(), "rigctld exited");
            thread::sleep(Duration::from_millis(10));
        }
        let mut rig = Rigctld::new(address, Duration::from_secs(2)).unwrap();
        rig.set_frequency(14_074_000).unwrap();
        rig.set_mode("USB").unwrap();
        let state = rig.receiver_state(&ReceiverId("current".into())).unwrap();
        assert_eq!(
            (state.frequency_hz, state.mode.as_str()),
            (14_074_000, "USB")
        );
        assert!(state.filter.is_none() && state.data_mode.is_none());
        let mut second = Rigctld::new(address, Duration::from_secs(2)).unwrap();
        assert_eq!(second.frequency().unwrap(), 14_074_000);
        for _ in 0..1000 {
            let complete = rig.state().unwrap();
            assert_eq!(
                (complete.frequency_hz, complete.mode.as_str()),
                (14_074_000, "USB")
            );
        }
    }
}
