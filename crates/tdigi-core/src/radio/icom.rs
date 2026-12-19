//! CI-V stream transports and one outstanding transaction per connection.
use crate::{
    Result,
    civ::{self, Event, ExpectedReply, Frame, Parsed, Parser, Session},
};
use std::{
    collections::VecDeque,
    io::{Read, Write},
    net::TcpStream,
    time::{Duration, Instant},
};

/// A transport must bound every read and write to the provided deadline.
pub trait Transport: Send {
    fn write_frame(&mut self, bytes: &[u8], deadline: Instant) -> Result<()>;
    fn read_byte(&mut self, deadline: Instant) -> Result<Option<u8>>;
}

// A short write or EINTR must not restart the original timeout.
fn write_before(
    mut bytes: &[u8],
    deadline: Instant,
    expired: &'static str,
    mut write: impl FnMut(&[u8], Duration) -> std::io::Result<usize>,
) -> Result<()> {
    while !bytes.is_empty() {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(expired.into());
        }
        match write(bytes, remaining) {
            Ok(0) => {
                return Err(
                    "CI-V could not send the complete command. Reconnect and try again.".into(),
                );
            }
            Ok(n) => bytes = &bytes[n..],
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error.into()),
        }
    }
    if Instant::now() >= deadline {
        return Err(expired.into());
    }
    Ok(())
}

pub struct SerialTransport {
    port: Box<dyn serialport::SerialPort>,
}

/// CI-V stream transport for a local simulator or a serial-to-TCP bridge.
pub struct TcpTransport(TcpStream);

impl TcpTransport {
    pub fn connect(address: std::net::SocketAddr, timeout: Duration) -> Result<Self> {
        let stream = TcpStream::connect_timeout(&address, timeout)?;
        stream.set_nodelay(true)?;
        Ok(Self(stream))
    }
}

impl Transport for TcpTransport {
    fn write_frame(&mut self, bytes: &[u8], deadline: Instant) -> Result<()> {
        write_before(
            bytes,
            deadline,
            "TCP write deadline elapsed",
            |buf, remaining| {
                self.0.set_write_timeout(Some(remaining))?;
                self.0.write(buf)
            },
        )
    }

    fn read_byte(&mut self, deadline: Instant) -> Result<Option<u8>> {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Ok(None);
        }
        self.0
            .set_read_timeout(Some(remaining.min(Duration::from_millis(50))))?;
        let mut byte = [0];
        match self.0.read(&mut byte) {
            Ok(0) => Err("TCP transport disconnected".into()),
            Ok(_) => Ok(Some(byte[0])),
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock
                ) =>
            {
                Ok(None)
            }
            Err(error) => Err(error.into()),
        }
    }
}

#[cfg(unix)]
fn is_pty(path: &str) -> bool {
    #[cfg(target_os = "macos")]
    let prefix = "/dev/ttys";
    #[cfg(not(target_os = "macos"))]
    let prefix = "/dev/pts/";
    path.strip_prefix(prefix)
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

impl SerialTransport {
    /// Open the OS serial port configured for CI-V on the radio.
    pub fn open(path: &str, baud: u32) -> Result<Self> {
        #[cfg(unix)]
        if is_pty(path) {
            return Self::open_pty(path, baud);
        }
        let mut port = serialport::new(path, baud)
            .timeout(Duration::from_millis(50))
            .flow_control(serialport::FlowControl::None)
            .dtr_on_open(false)
            .open()?;
        port.write_request_to_send(false)?;
        port.write_data_terminal_ready(false)?;
        Ok(Self { port })
    }

    /// Open a Unix pseudo-terminal for simulator tests without modem ioctls.
    #[cfg(unix)]
    pub fn open_pty(path: &str, baud: u32) -> Result<Self> {
        if !is_pty(path) {
            return Err("expected a pseudo-terminal".into());
        }
        // Darwin PTYs reject IOSSIOSPEED. Zero tells serialport to skip that ioctl.
        let pty_baud = if cfg!(target_os = "macos") { 0 } else { baud };
        let port = serialport::new(path, pty_baud)
            .timeout(Duration::from_millis(50))
            .exclusive(false)
            .preserve_dtr_on_open()
            .open()?;
        Ok(Self { port })
    }

    pub fn set_rts(&mut self, enabled: bool) -> Result<()> {
        self.port.write_request_to_send(enabled)?;
        Ok(())
    }

    pub fn set_dtr(&mut self, enabled: bool) -> Result<()> {
        self.port.write_data_terminal_ready(enabled)?;
        Ok(())
    }
}

impl Transport for SerialTransport {
    fn write_frame(&mut self, bytes: &[u8], deadline: Instant) -> Result<()> {
        write_before(
            bytes,
            deadline,
            "serial write deadline elapsed",
            |buf, remaining| {
                // serialport truncates to milliseconds. A zero COMMTIMEOUTS
                // constant and multiplier would disable Windows write timeouts.
                if cfg!(windows) && remaining < Duration::from_millis(1) {
                    return Err(std::io::ErrorKind::TimedOut.into());
                }
                self.port.set_timeout(remaining)?;
                self.port.write(buf)
            },
        )
    }

    fn read_byte(&mut self, deadline: Instant) -> Result<Option<u8>> {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Ok(None);
        }
        self.port
            .set_timeout(remaining.min(Duration::from_millis(50)))?;
        let mut byte = [0];
        match self.port.read(&mut byte) {
            Ok(0) => Err("serial transport disconnected".into()),
            Ok(_) => Ok(Some(byte[0])),
            Err(error) if error.kind() == std::io::ErrorKind::TimedOut => Ok(None),
            Err(error) => Err(error.into()),
        }
    }
}

/// Owns the CI-V bus. No second command may be in flight on this session.
pub(super) struct Bus<T: Transport> {
    pub(super) transport: T,
    pub(super) address: u8,
    parser: Parser,
    session: Session,
    broadcasts: VecDeque<Frame>,
}

impl<T: Transport> Bus<T> {
    pub fn new(transport: T, address: u8) -> Self {
        Self {
            transport,
            address,
            parser: Parser::default(),
            session: Session::new(civ::DEFAULT_CONTROLLER, address),
            broadcasts: VecDeque::new(),
        }
    }

    pub fn next_broadcast(&mut self) -> Option<Frame> {
        self.broadcasts.pop_front()
    }

    /// Read unsolicited CI-V traffic while no command is in flight.
    pub fn poll_broadcast(&mut self, deadline: Instant) -> Result<Option<Frame>> {
        self.session.ensure_ready()?;
        if let Some(frame) = self.broadcasts.pop_front() {
            return Ok(Some(frame));
        }
        while Instant::now() < deadline {
            let Some(byte) = self
                .transport
                .read_byte(deadline)
                .inspect_err(|_| self.session.invalidate())?
            else {
                continue;
            };
            match self.parser.push(byte) {
                Some(Parsed::Frame(frame)) => return Ok(Some(frame)),
                Some(Parsed::Collision) => {
                    self.session.collision();
                    return Err("CI-V collision; reconnect before another command".into());
                }
                None => {}
            }
        }
        Ok(None)
    }

    pub(super) fn exchange(
        &mut self,
        command: &[u8],
        expected: ExpectedReply,
        deadline: Instant,
    ) -> Result<Frame> {
        let now = Instant::now();
        let remaining = deadline
            .checked_duration_since(now)
            .ok_or("CI-V deadline elapsed")?;
        let Event::Send(frame) =
            self.session
                .begin(command.to_vec(), expected, remaining, 0, now)?
        else {
            unreachable!()
        };
        // A poll may have stopped partway through a frame. Finish it for
        // the unsolicited queue, but never match it to this command.
        let mut from_poll = self.parser.in_progress();
        self.transport.write_frame(&frame.encode()?, deadline)?;
        while Instant::now() < deadline {
            let Some(byte) = self.transport.read_byte(deadline)? else {
                continue;
            };
            if Instant::now() >= deadline {
                break;
            }
            let parsed = self.parser.push(byte);
            let idle_frame = from_poll;
            from_poll &= self.parser.in_progress();
            let event = match parsed {
                None => continue,
                Some(Parsed::Collision) => self.session.collision(),
                Some(Parsed::Frame(frame)) if idle_frame => Some(Event::Other(frame)),
                Some(Parsed::Frame(frame)) => self.session.receive(frame),
            };
            match event {
                Some(Event::Reply(reply)) => return Ok(reply),
                Some(Event::Rejected) => return Err("CI-V command rejected".into()),
                Some(Event::Collision) => {
                    return Err("CI-V collision; reconnect before another command".into());
                }
                Some(Event::Broadcast(frame)) | Some(Event::Other(frame)) => {
                    if self.broadcasts.len() == 256 {
                        self.broadcasts.pop_front();
                    }
                    self.broadcasts.push_back(frame);
                }
                _ => {}
            }
        }
        self.session.tick(Instant::now());
        Err("CI-V response timeout; reconnect before another command".into())
    }

    pub(super) fn read(&mut self, command: &[u8]) -> Result<Vec<u8>> {
        let frame = self.exchange(
            command,
            ExpectedReply::Data(command.to_vec()),
            Instant::now() + Duration::from_secs(2),
        )?;
        Ok(frame.body[command.len()..].to_vec())
    }

    pub(super) fn read_checked<V>(
        &mut self,
        command: &[u8],
        decode: impl FnOnce(&[u8]) -> Result<V>,
    ) -> Result<V> {
        let payload = self.read(command)?;
        // CI-V has no transaction ID. After a malformed matching frame,
        // the actual answer could otherwise satisfy the next request.
        decode(&payload).inspect_err(|_| self.session.invalidate())
    }

    pub(super) fn set(&mut self, command: &[u8]) -> Result<()> {
        self.set_before(command, Instant::now() + Duration::from_secs(2))
    }

    pub(super) fn set_before(&mut self, command: &[u8], deadline: Instant) -> Result<()> {
        self.exchange(command, ExpectedReply::Ack, deadline)?;
        Ok(())
    }
}

pub(super) fn encode_level(value: u8) -> [u8; 2] {
    [value / 100, (((value / 10) % 10) << 4) | (value % 10)]
}

pub(super) fn decode_level(bytes: &[u8]) -> Result<u16> {
    if bytes.len() != 2 || bytes[0] > 2 || bytes[1] >> 4 > 9 || bytes[1] & 15 > 9 {
        return Err("Invalid CI-V level. Check the radio response.".into());
    }
    let value =
        u16::from(bytes[0]) * 100 + u16::from(bytes[1] >> 4) * 10 + u16::from(bytes[1] & 15);
    if value > 255 {
        return Err("Invalid CI-V level. Check the radio response.".into());
    }
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Peer(std::vec::IntoIter<u8>);

    impl Transport for Peer {
        fn write_frame(&mut self, _: &[u8], _: Instant) -> Result<()> {
            Ok(())
        }

        fn read_byte(&mut self, _: Instant) -> Result<Option<u8>> {
            self.0.next().map(Some).ok_or_else(|| "no reply".into())
        }
    }

    fn interrupted(address: u8, idle: &[u8], at: usize, reply: &[u8]) -> Bus<Peer> {
        let rest = [&idle[at..], reply].concat();
        let mut bus = Bus::new(Peer(rest.into_iter()), address);
        // Stop at an exact byte as if poll_broadcast reached its deadline.
        for &byte in &idle[..at] {
            assert_eq!(bus.parser.push(byte), None);
        }
        bus
    }

    #[test]
    fn late_ack_terminator_cannot_confirm_a_write() {
        struct LateAck {
            reply: std::array::IntoIter<u8, 6>,
            writes: usize,
        }

        impl Transport for LateAck {
            fn write_frame(&mut self, _: &[u8], _: Instant) -> Result<()> {
                self.writes += 1;
                Ok(())
            }

            fn read_byte(&mut self, deadline: Instant) -> Result<Option<u8>> {
                let byte = self.reply.next();
                if byte == Some(0xfd) {
                    // A blocking read may return data just as its timeout expires.
                    std::thread::sleep(deadline.saturating_duration_since(Instant::now()));
                }
                Ok(byte)
            }
        }

        let mut bus = Bus::new(
            LateAck {
                reply: [0xfe, 0xfe, 0xe0, 0xa4, 0xfb, 0xfd].into_iter(),
                writes: 0,
            },
            0xa4,
        );
        let deadline = Instant::now() + Duration::from_millis(100);
        let error = bus
            .set_before(&[0x05, 0, 0x40, 7, 0x14, 0], deadline)
            .unwrap_err();
        assert!(error.to_string().contains("timeout"));
        assert!(bus.set(&[0x06, 0x01]).is_err());
        assert_eq!(bus.transport.writes, 1);
    }

    #[test]
    fn interrupted_and_partial_writes_respect_one_deadline() {
        let frame = [0xfe, 0xfe, 0xa4, 0xe0, 0x03, 0xfd];
        let mut sent = Vec::new();
        let mut interrupt = true;
        let deadline = Instant::now() + Duration::from_secs(1);
        write_before(&frame, deadline, "expired", |buf, _| {
            if std::mem::take(&mut interrupt) {
                return Err(std::io::ErrorKind::Interrupted.into());
            }
            sent.extend_from_slice(&buf[..2]);
            Ok(2)
        })
        .unwrap();
        assert_eq!(sent, frame);

        for count in [1, frame.len()] {
            let mut sent = Vec::new();
            let deadline = Instant::now() + Duration::from_millis(50);
            let error = write_before(&frame, deadline, "expired", |buf, _| {
                sent.extend_from_slice(&buf[..count]);
                std::thread::sleep(deadline.saturating_duration_since(Instant::now()));
                Ok(count)
            })
            .unwrap_err();
            assert_eq!(error.to_string(), "expired");
            assert_eq!(sent, frame[..count]);
        }

        let deadline = Instant::now() + Duration::from_secs(1);
        assert!(write_before(&frame, deadline, "expired", |_, _| Ok(0)).is_err());
    }

    #[test]
    fn partial_idle_ack_or_rejection_cannot_settle_a_new_write() {
        for address in [0xa4, 0xb2] {
            for (old, actual) in [(0xfb, 0xfa), (0xfa, 0xfb)] {
                let idle = [0xfe, 0xfe, 0xe0, address, old, 0xfd];
                let reply = [0xfe, 0xfe, 0xe0, address, actual, 0xfd];
                for at in 1..idle.len() {
                    let mut bus = interrupted(address, &idle, at, &reply);
                    let result = bus.set(&[0x05, 0, 0x40, 7, 0x14, 0]);
                    if actual == 0xfa {
                        assert_eq!(result.unwrap_err().to_string(), "CI-V command rejected");
                    } else {
                        result.unwrap();
                    }
                    assert_eq!(bus.next_broadcast().unwrap().body, [old]);
                }
            }
        }
    }

    #[test]
    fn partial_idle_frequency_cannot_replace_the_requested_reading() {
        for address in [0xa4, 0xb2] {
            let idle = [0xfe, 0xfe, 0xe0, address, 3, 0, 0x40, 7, 7, 0, 0xfd];
            let reply = [0xfe, 0xfe, 0xe0, address, 3, 0, 0x40, 7, 0x14, 0, 0xfd];
            for at in 1..idle.len() {
                let mut bus = interrupted(address, &idle, at, &reply);
                assert_eq!(
                    civ::decode_frequency(&bus.read(&[3]).unwrap()).unwrap(),
                    14_074_000
                );
                let queued = bus.next_broadcast().unwrap();
                assert_eq!(civ::decode_frequency(&queued.body[1..]).unwrap(), 7_074_000);
            }
            for noise in [&[0xfe, 0u8][..], &[0xfe, 0xfe, 0xe0, 0xfd]] {
                let mut bus = interrupted(address, noise, noise.len() - 1, &reply);
                assert_eq!(
                    civ::decode_frequency(&bus.read(&[3]).unwrap()).unwrap(),
                    14_074_000
                );
                assert!(bus.next_broadcast().is_none());
            }
        }
    }
}
