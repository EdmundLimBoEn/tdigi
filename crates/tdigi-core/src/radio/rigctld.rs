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
    Cancelled,
    Transport,
    Invalid,
    ModeMismatch,
    Rejected(i32),
}

impl std::fmt::Display for ProtocolError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Cancelled => std::fmt::Display::fmt(&crate::Cancelled, f),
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

#[derive(Clone, Copy)]
struct Deadline<'a> {
    end: Instant,
    cancel: Option<&'a crate::Cancel>,
}

impl Deadline<'_> {
    fn remaining(self) -> std::result::Result<Duration, ProtocolError> {
        if self.cancel.is_some_and(crate::Cancel::is_cancelled) {
            return Err(ProtocolError::Cancelled);
        }
        self.end
            .checked_duration_since(Instant::now())
            .filter(|d| !d.is_zero())
            .ok_or(ProtocolError::Timeout)
    }
}

fn read_line(
    stream: &mut TcpStream,
    deadline: Deadline<'_>,
) -> std::result::Result<String, ProtocolError> {
    let mut bytes = Vec::with_capacity(32);
    while bytes.len() < 128 {
        let mut wait = deadline.remaining()?;
        if deadline.cancel.is_some() {
            wait = wait.min(Duration::from_millis(50));
        }
        stream.set_read_timeout(Some(wait)).map_err(io_error)?;
        let mut byte = [0];
        match stream.read(&mut byte) {
            Ok(0) => return Err(ProtocolError::Transport),
            Ok(_) if byte[0] == b'\n' => {
                deadline.remaining()?;
                if bytes.last() == Some(&b'\r') {
                    bytes.pop();
                }
                return String::from_utf8(bytes).map_err(|_| ProtocolError::Invalid);
            }
            Ok(_) => bytes.push(byte[0]),
            Err(error)
                if deadline.cancel.is_some()
                    && matches!(
                        error.kind(),
                        io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
                    ) =>
            {
                continue;
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(io_error(error)),
        }
    }
    Err(ProtocolError::Invalid)
}

fn reply_error(line: &str) -> std::result::Result<Option<i32>, ProtocolError> {
    match line.strip_prefix("RPRT ") {
        Some("0") => Ok(Some(0)),
        Some(code) if code.starts_with('-') && !code.starts_with("-0") => code
            .parse::<i32>()
            .map(Some)
            .map_err(|_| ProtocolError::Invalid),
        Some(_) => Err(ProtocolError::Invalid),
        None if line == "RPRT" => Err(ProtocolError::Invalid),
        None => Ok(None),
    }
}

/// Operations share a connection and have total deadlines. A timed-out write
/// may still have reached the rig; callers must read back its state.
pub struct Rigctld {
    address: SocketAddr,
    timeout: Duration,
    socket: Option<TcpStream>,
    cancel: Option<crate::Cancel>,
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
            cancel: None,
        })
    }

    #[cfg(feature = "audio-input")]
    pub(super) fn interrupt_on(&mut self, cancel: &crate::Cancel) {
        self.cancel = Some(cancel.clone());
    }

    fn operation(&mut self) -> Operation<'_> {
        Operation {
            address: self.address,
            socket: &mut self.socket,
            deadline: Deadline {
                end: Instant::now() + self.timeout,
                cancel: self.cancel.as_ref(),
            },
        }
    }

    pub fn frequency(&mut self) -> Result<u64> {
        self.operation().frequency()
    }

    pub fn mode(&mut self) -> Result<(String, i32)> {
        self.operation().mode()
    }
}

// State reads and mode or split changes span multiple commands. Only the public
// operation starts a clock, including any reconnect.
struct Operation<'a> {
    address: SocketAddr,
    socket: &'a mut Option<TcpStream>,
    deadline: Deadline<'a>,
}

impl Operation<'_> {
    fn request(
        &mut self,
        command: &str,
        values: usize,
    ) -> std::result::Result<Vec<String>, ProtocolError> {
        let deadline = self.deadline;
        let mut socket = match self.socket.take() {
            Some(socket) => socket,
            None => TcpStream::connect_timeout(&self.address, deadline.remaining()?)
                .map_err(io_error)?,
        };
        let result = request_on(&mut socket, command, values, deadline);
        if result.is_ok() || matches!(result, Err(ProtocolError::Rejected(_))) {
            *self.socket = Some(socket);
        }
        result
    }

    fn parsed<T>(&mut self, result: std::result::Result<T, ProtocolError>) -> Result<T> {
        if result.is_err() {
            *self.socket = None;
        }
        result.map_err(Into::into)
    }

    fn frequency(&mut self) -> Result<u64> {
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

    fn mode(&mut self) -> Result<(String, i32)> {
        let lines = self.request("m\n", 2)?;
        let result = (|| {
            if !valid_mode(&lines[0]) {
                return Err(ProtocolError::Invalid);
            }
            let width = lines[1]
                .parse::<i32>()
                .map_err(|_| ProtocolError::Invalid)?;
            if !(-1..=1_000_000).contains(&width) {
                return Err(ProtocolError::Invalid);
            }
            Ok((lines[0].clone(), width))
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
    deadline: Deadline<'_>,
) -> std::result::Result<Vec<String>, ProtocolError> {
    let mut bytes = command.as_bytes();
    while !bytes.is_empty() {
        socket
            .set_write_timeout(Some(deadline.remaining()?))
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
            // In the simple protocol an error replaces the entire reply. After
            // a partial value list the next line may still belong to this command.
            return match (values, code) {
                (0, 0) => Ok(lines),
                (_, 0) => Err(ProtocolError::Invalid),
                _ if lines.is_empty() => Err(ProtocolError::Rejected(code)),
                _ => Err(ProtocolError::Invalid),
            };
        }
        if values == 0 {
            return Err(ProtocolError::Invalid);
        }
        lines.push(line);
    }
    Ok(lines)
}

const MAX_TOKEN_BYTES: usize = 32;

fn valid_token(token: &str) -> bool {
    !token.is_empty()
        && token.len() <= MAX_TOKEN_BYTES
        && token
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

fn valid_mode(mode: &str) -> bool {
    // Hamlib may return a different spelling than the one sent (PKTFM → FM-D).
    mode.len() <= MAX_TOKEN_BYTES && mode.split('-').all(valid_token)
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
        let mut operation = self.operation();
        let frequency_hz = operation.frequency()?;
        let (mode, _) = operation.mode()?;
        let (split, _) = operation.split()?;
        let power = operation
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
        let power = operation.parsed(power)?;
        let ptt = operation
            .optional("t\n")?
            .map(|value| match value.as_str() {
                "0" => Ok(false),
                "1" | "2" | "3" => Ok(true),
                _ => Err(ProtocolError::Invalid),
            })
            .transpose();
        let ptt = operation.parsed(ptt)?;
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
        self.operation().request(&format!("F {hz}\n"), 0)?;
        Ok(())
    }

    fn set_mode(&mut self, mode: &str) -> Result<()> {
        if !valid_mode(mode) {
            return Err("Unsupported mode or filter. Check the radio settings.".into());
        }
        let mut operation = self.operation();
        operation.request(&format!("M {mode} 0\n"), 0)?;
        let verified = match operation.mode() {
            Ok((reported, _)) if canonical_mode(&reported) == canonical_mode(mode) => Ok(()),
            Ok(_) => Err(ProtocolError::ModeMismatch.into()),
            Err(error) => Err(error),
        };
        verified.inspect_err(|_| *operation.socket = None)
    }

    fn set_split(&mut self, enabled: bool) -> Result<()> {
        let mut operation = self.operation();
        let (_, tx_vfo) = operation.split()?;
        operation.request(&format!("S {} {tx_vfo}\n", u8::from(enabled)), 0)?;
        Ok(())
    }

    fn set_power(&mut self, power: PowerSetting) -> Result<()> {
        let PowerSetting::Native { value, maximum } = power else {
            return Err("Invalid power level. Check the radio settings.".into());
        };
        if maximum == 0 || value > maximum {
            return Err("Invalid power level. Check the radio settings.".into());
        }
        self.operation().request(
            &format!("L RFPOWER {:.6}\n", f64::from(value) / f64::from(maximum)),
            0,
        )?;
        Ok(())
    }
}

impl ReceiverControl for Rigctld {
    fn receiver_state(&mut self, receiver: &ReceiverId) -> Result<ReceiverState> {
        current(receiver)?;
        let mut operation = self.operation();
        let frequency_hz = operation.frequency()?;
        let (mode, _) = operation.mode()?;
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

    const INVALID_MODES: &[&str] = &[
        "",
        "-D",
        "FM-",
        "FM--D",
        "USB-D-012345678901234567890123456",
        "FM-D 0",
        "FM-D\nT 1",
        "FM-D\rT 1",
        "FM-D\0",
        "FM–D",
    ];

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
        const MODES: [&str; 9] = [
            "FM-D", "AM-D", "NXDN-VN", "NXDN-N", "D-STAR", "LSB-D", "USB-D", "CW-R", "RTTY-R",
        ];
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let mut frequency = 14_074_000_u64;
            let mut mode = String::from("USB");
            let mut split = false;
            let mut power = 0.25_f64;
            let mut socket = accept_peer(&listener);
            let reader = BufReader::new(socket.try_clone().unwrap());
            for line in reader.lines() {
                let line = line.unwrap();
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
        for mode in INVALID_MODES {
            assert!(rig.set_mode(mode).is_err(), "{mode:?}");
        }
        for mode in MODES {
            rig.set_mode(mode).unwrap();
            assert_eq!(rig.mode().unwrap(), (mode.to_owned(), 2400));
        }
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
            ("USB-D", "PKTUSB\n2400\n"),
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
            "CW--R\n2400\n99999999\n",
            "RPRT -9\n2400\n",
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
    fn hamlib_data_mode_is_valid_only_in_the_mode_field() {
        let (mut rig, server) = one_reply(b"FM-D\n12000\n".to_vec());
        assert_eq!(rig.mode().unwrap(), ("FM-D".into(), 12000));
        server.join().unwrap();

        let (mut rig, server) = one_reply(b"0\nFM-D\n".to_vec());
        let error = rig.set_split(true).unwrap_err();
        assert!(matches!(
            error.downcast_ref::<ProtocolError>(),
            Some(ProtocolError::Invalid)
        ));
        assert!(rig.socket.is_none());
        server.join().unwrap();
    }

    #[test]
    fn malformed_modes_discard_the_connection() {
        for mode in INVALID_MODES {
            let (mut rig, server) = one_reply(format!("{mode}\n2400\n").into_bytes());
            let error = rig.mode().unwrap_err();
            assert!(
                matches!(
                    error.downcast_ref::<ProtocolError>(),
                    Some(ProtocolError::Invalid)
                ),
                "{mode:?}: {error}"
            );
            assert!(rig.socket.is_none());
            server.join().unwrap();
        }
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
    fn closing_without_a_reply_is_a_transport_error() {
        let (mut rig, server) = one_reply(Vec::new());
        let error = rig.frequency().unwrap_err();
        server.join().unwrap();
        assert!(
            matches!(
                error.downcast_ref::<ProtocolError>(),
                Some(ProtocolError::Transport)
            ),
            "{error:?}"
        );
    }

    #[test]
    fn stalled_peer_obeys_the_total_deadline() {
        assert_frequency_timeout(Duration::from_millis(50), |socket| {
            // Keep the peer silent until the client discards the timed-out connection.
            assert_eq!(socket.read(&mut [0]).unwrap(), 0);
        });
    }

    fn assert_frequency_timeout(timeout: Duration, respond: fn(&mut TcpStream)) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let guard = Duration::from_secs(2);
        let mut rig = Rigctld::new(address, timeout).unwrap();
        // Establish the connection before starting the short command deadline.
        rig.socket = Some(TcpStream::connect_timeout(&address, guard).unwrap());
        let (mut socket, _) = listener.accept().unwrap();
        let server = thread::spawn(move || {
            socket.set_read_timeout(Some(guard)).unwrap();
            socket.set_write_timeout(Some(guard)).unwrap();
            let mut command = [0; 2];
            socket.read_exact(&mut command).unwrap();
            assert_eq!(&command, b"f\n");
            respond(&mut socket);
        });
        let started = Instant::now();
        let error = rig.frequency().unwrap_err();
        assert!(
            matches!(
                error.downcast_ref::<ProtocolError>(),
                Some(ProtocolError::Timeout)
            ),
            "{error:?}"
        );
        assert!(started.elapsed() < Duration::from_secs(2));
        server.join().unwrap();
    }

    fn assert_total_timeout<T: std::fmt::Debug>(
        query: impl FnOnce(&mut Rigctld) -> Result<T>,
        replies: &[&str],
    ) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut rig =
            Rigctld::new(listener.local_addr().unwrap(), Duration::from_millis(400)).unwrap();
        thread::scope(|scope| {
            let peer = scope.spawn(|| {
                let (mut socket, _) = listener.accept().unwrap();
                socket
                    .set_read_timeout(Some(Duration::from_secs(2)))
                    .unwrap();
                let mut input = BufReader::new(socket.try_clone().unwrap());
                for reply in replies {
                    let mut request = String::new();
                    if input.read_line(&mut request).unwrap_or(0) == 0 {
                        break;
                    }
                    // Each response fits one timeout. The pair takes longer.
                    thread::sleep(Duration::from_millis(250));
                    if socket.write_all(reply.as_bytes()).is_err() {
                        break;
                    }
                }
            });
            let error = query(&mut rig).unwrap_err();
            assert!(
                matches!(
                    error.downcast_ref::<ProtocolError>(),
                    Some(ProtocolError::Timeout)
                ),
                "{error}"
            );
            assert!(rig.socket.is_none());
            peer.join().unwrap();
            let recovered = scope.spawn(|| {
                let (mut socket, _) = listener.accept().unwrap();
                let mut request = String::new();
                BufReader::new(&socket).read_line(&mut request).unwrap();
                assert_eq!(request, "f\n");
                socket.write_all(b"7074000\n").unwrap();
            });
            assert_eq!(rig.frequency().unwrap(), 7_074_000);
            recovered.join().unwrap();
        });
    }

    #[test]
    fn multi_command_operations_share_one_timeout_and_discard_late_replies() {
        assert_total_timeout(
            Rigctld::state,
            &["14074000\n", "USB\n2400\n", "0\nVFOB\n", "0.4\n", "0\n"],
        );
        assert_total_timeout(
            |rig| rig.receiver_state(&ReceiverId("current".into())),
            &["14074000\n", "USB\n2400\n"],
        );
        assert_total_timeout(|rig| rig.set_split(true), &["0\nVFOB\n", "RPRT 0\n"]);
        assert_total_timeout(|rig| rig.set_mode("CW"), &["RPRT 0\n", "CW\n500\n"]);
    }

    #[test]
    fn a_trickling_reply_cannot_extend_the_command_deadline() {
        assert_frequency_timeout(Duration::from_millis(65), |socket| {
            for byte in b"14074000\n" {
                if socket.write_all(&[*byte]).is_err() {
                    break;
                }
                thread::sleep(Duration::from_millis(20));
            }
        });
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
    fn mixed_status_cannot_shift_a_value_into_the_next_frequency() {
        for (command, reply) in [
            ("m\n", "FM\r\nRPRT -9\r\n15000\r\n"),
            ("s\n", "0\nRPRT -4\n2400\n"),
            ("s\n", "0\nRPRT\n2400\n"),
            ("m\n", "RPRT\n2400\n"),
        ] {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let address = listener.local_addr().unwrap();
            let server = thread::spawn(move || {
                let (mut first, _) = listener.accept().unwrap();
                let mut line = String::new();
                BufReader::new(&first).read_line(&mut line).unwrap();
                assert_eq!(line, command);
                first.write_all(reply.as_bytes()).unwrap();

                // Discarding the unread number may close or reset the first socket.
                line.clear();
                if matches!(BufReader::new(&first).read_line(&mut line), Ok(n) if n > 0) {
                    assert_eq!(line, "f\n");
                    return;
                }
                let (mut next, _) = listener.accept().unwrap();
                line.clear();
                BufReader::new(&next).read_line(&mut line).unwrap();
                assert_eq!(line, "f\n");
                next.write_all(b"145000000\n").unwrap();
            });
            let mut rig = Rigctld::new(address, Duration::from_secs(2)).unwrap();
            let error = if command == "m\n" {
                rig.mode().unwrap_err()
            } else {
                rig.set_split(true).unwrap_err()
            };
            assert_eq!(rig.frequency().unwrap(), 145_000_000);
            assert!(matches!(
                error.downcast_ref::<ProtocolError>(),
                Some(ProtocolError::Invalid)
            ));
            server.join().unwrap();
        }
    }

    #[test]
    fn malformed_status_is_neither_acknowledgement_nor_radio_rejection() {
        for code in ["+0", "-0", "00", "1", "+1", "-09", "-2147483649", "0 "] {
            let (mut rig, server) = one_reply(format!("RPRT {code}\r\n").into_bytes());
            let error = rig.set_frequency(14_074_000).unwrap_err();
            assert!(
                matches!(
                    error.downcast_ref::<ProtocolError>(),
                    Some(ProtocolError::Invalid)
                ),
                "unexpected error for {code:?}: {error}"
            );
            server.join().unwrap();
        }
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
            let _ = valid_mode(&text);
            let _ = reply_error(&text);
        }
        for token in ["", "USB\nT 1", "A B", "a;T", &"x".repeat(33)] {
            assert!(!valid_token(token));
            assert!(!valid_mode(token));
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
