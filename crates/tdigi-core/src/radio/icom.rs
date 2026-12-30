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

#[cfg(any(feature = "audio-input", test))]
pub(super) const CONTROL_ERROR: &str = "Radio control failed. Check the CI-V port and address.";

/// Check a native radio's CI-V address against the controller before opening the port.
pub fn valid_address(address: u8) -> bool {
    civ::valid_endpoints(civ::DEFAULT_CONTROLLER, address)
}

/// A transport must bound every read and write to the provided deadline.
pub trait Transport: Send {
    fn write_frame(&mut self, bytes: &[u8], deadline: Instant) -> Result<()>;
    fn read_byte(&mut self, deadline: Instant) -> Result<Option<u8>>;

    /// Report up to the number of bytes immediately available, without
    /// blocking. Asynchronous links must override this. The default is
    /// for synchronous peers that have no input outside an exchange.
    fn buffered_bytes(&self) -> Result<usize> {
        Ok(0)
    }

    #[cfg(test)]
    fn idle_clock(_start: Instant) -> impl FnMut() -> Instant
    where
        Self: Sized,
    {
        Instant::now
    }
}

// Synchronous peers consume scripted input without waiting on a device.
// Charge each idle check a tick so host preemption cannot exhaust the budget.
#[cfg(test)]
pub(super) fn simulated_idle_clock(mut time: Instant) -> impl FnMut() -> Instant {
    move || {
        time += Duration::from_micros(1);
        time
    }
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

fn read_before(
    deadline: Instant,
    disconnected: &'static str,
    mut read: impl FnMut(&mut [u8], Duration) -> std::io::Result<usize>,
) -> Result<Option<u8>> {
    use std::io::ErrorKind;

    let mut byte = [0];
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Ok(None);
        }
        match read(&mut byte, remaining.min(Duration::from_millis(50))) {
            Ok(0) => return Err(disconnected.into()),
            Ok(_) => return Ok(Some(byte[0])),
            // Returning None here would signal an incomplete idle drain.
            Err(error) if error.kind() == ErrorKind::Interrupted => continue,
            Err(error) if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
                return Ok(None);
            }
            Err(error) => return Err(error.into()),
        }
    }
}

pub struct SerialTransport {
    port: std::io::BufReader<Box<dyn serialport::SerialPort>>,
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
    fn buffered_bytes(&self) -> Result<usize> {
        self.0.set_nonblocking(true)?;
        let result = self.0.peek(&mut [0; 512]);
        self.0.set_nonblocking(false)?;
        match result {
            Ok(0) => Err("TCP transport disconnected".into()),
            Ok(n) => Ok(n),
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => Ok(0),
            Err(error) => Err(error.into()),
        }
    }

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
        read_before(deadline, "TCP transport disconnected", |buf, timeout| {
            self.0.set_read_timeout(Some(timeout))?;
            self.0.read(buf)
        })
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
        #[cfg(feature = "audio-input")]
        let _opening = super::audio_input::Startup::new(&crate::Cancel::new(), None)
            .reserve_serial(path)
            .map_err(|_| CONTROL_ERROR)?;
        Self::open_port(path, baud)
    }

    /// Display-only sessions must not drive the radio's optional SEND lines.
    pub fn open_scope(path: &str, baud: u32) -> Result<Self> {
        #[cfg(feature = "audio-input")]
        let _opening = super::audio_input::Startup::new(&crate::Cancel::new(), None)
            .reserve_serial(path)
            .map_err(|_| CONTROL_ERROR)?;
        Self::open_port_with_lines(path, baud, false)
    }

    pub(super) fn open_port(path: &str, baud: u32) -> Result<Self> {
        Self::open_port_with_lines(path, baud, true)
    }

    pub(super) fn open_port_with_lines(
        path: &str,
        baud: u32,
        initialize_lines: bool,
    ) -> Result<Self> {
        #[cfg(unix)]
        if is_pty(path) {
            return Self::open_pty(path, baud);
        }
        let builder = serialport::new(path, baud)
            .timeout(Duration::from_millis(50))
            .flow_control(serialport::FlowControl::None);
        let port = if initialize_lines {
            let mut port = builder.dtr_on_open(false).open()?;
            port.write_request_to_send(false)?;
            port.write_data_terminal_ready(false)?;
            port
        } else {
            builder.preserve_dtr_on_open().open()?
        };
        Ok(Self {
            port: std::io::BufReader::new(port),
        })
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
        Ok(Self {
            port: std::io::BufReader::new(port),
        })
    }

    pub fn set_rts(&mut self, enabled: bool) -> Result<()> {
        self.port.get_mut().write_request_to_send(enabled)?;
        Ok(())
    }

    pub fn set_dtr(&mut self, enabled: bool) -> Result<()> {
        self.port.get_mut().write_data_terminal_ready(enabled)?;
        Ok(())
    }
}

impl Transport for SerialTransport {
    fn buffered_bytes(&self) -> Result<usize> {
        Ok(self.port.buffer().len()
            + self
                .port
                .get_ref()
                .bytes_to_read()
                .map_err(std::io::Error::from)? as usize)
    }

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
                self.port.get_mut().set_timeout(remaining)?;
                self.port.get_mut().write(buf)
            },
        )
    }

    fn read_byte(&mut self, deadline: Instant) -> Result<Option<u8>> {
        read_before(deadline, "serial transport disconnected", |buf, timeout| {
            if self.port.buffer().is_empty() {
                self.port.get_mut().set_timeout(timeout)?;
            }
            self.port.read(buf)
        })
    }
}

#[derive(Clone, Copy, Default)]
pub(super) struct BroadcastMark {
    queued: usize,
    ambiguous: usize,
}

/// Owns the CI-V bus. No second command may be in flight on this session.
pub(super) struct Bus<T: Transport> {
    pub(super) transport: T,
    pub(super) address: u8,
    parser: Parser,
    session: Session,
    broadcasts: VecDeque<Frame>,
    mark: BroadcastMark,
}

impl<T: Transport> Bus<T> {
    pub fn new(transport: T, address: u8) -> Self {
        Self {
            transport,
            address,
            parser: Parser::default(),
            session: Session::new(civ::DEFAULT_CONTROLLER, address),
            broadcasts: VecDeque::new(),
            mark: BroadcastMark::default(),
        }
    }

    pub(super) fn invalidate(&mut self) {
        self.session.invalidate();
    }

    pub(super) fn is_ready(&self) -> bool {
        self.session.ensure_ready().is_ok()
    }

    pub fn next_broadcast(&mut self) -> Option<Frame> {
        self.broadcasts.pop_front()
    }

    /// Read unsolicited CI-V traffic while no command is in flight.
    pub fn poll_broadcast(&mut self, deadline: Instant) -> Result<Option<Frame>> {
        self.poll_with_clock(deadline, Instant::now)
    }

    fn poll_with_clock(
        &mut self,
        deadline: Instant,
        now: impl Fn() -> Instant,
    ) -> Result<Option<Frame>> {
        self.session.ensure_ready()?;
        if let Some(frame) = self.broadcasts.pop_front() {
            return Ok(Some(frame));
        }
        while now() < deadline {
            let Some(byte) = self
                .transport
                .read_byte(deadline)
                .inspect_err(|_| self.session.invalidate())?
            else {
                continue;
            };
            match self.parse(byte) {
                Some(Parsed::Frame(frame)) if now() >= deadline => {
                    self.queue(frame);
                    return Ok(None);
                }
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

    fn parse(&mut self, byte: u8) -> Option<Parsed> {
        // A lost FD can fold a new dial or mode report into unrelated traffic.
        // FE is legal payload, so distrust the snapshot without inventing a frame.
        if self.parser.nested_update(self.address, byte) {
            self.mark.ambiguous = self.mark.ambiguous.wrapping_add(1);
        }
        self.parser.push(byte)
    }

    fn queue(&mut self, frame: Frame) {
        if self.broadcasts.len() == 256 {
            self.broadcasts.pop_front();
        }
        self.mark.queued = self.mark.queued.wrapping_add(1);
        self.broadcasts.push_back(frame);
    }

    pub(super) fn broadcast_mark(&self) -> BroadcastMark {
        self.mark
    }

    // Look across successive queries without taking events away from the caller.
    // If the queue wrapped past the mark, we cannot vouch for the missing frames.
    pub(super) fn broadcasts_since(
        &self,
        mark: BroadcastMark,
    ) -> Option<impl Iterator<Item = &Frame>> {
        if self.mark.ambiguous != mark.ambiguous {
            return None;
        }
        let count = self.mark.queued.wrapping_sub(mark.queued);
        let start = self.broadcasts.len().checked_sub(count)?;
        Some(self.broadcasts.iter().skip(start))
    }

    // A duplicate acknowledgement already waiting on the link could
    // otherwise confirm an unrelated command. Never wait for an idle tail.
    fn drain_idle(&mut self, deadline: Instant, mut now: impl FnMut() -> Instant) -> Result<()> {
        const BUSY: &str = "CI-V input is still busy. Reconnect and try again.";
        while now() < deadline {
            let buffered = self.transport.buffered_bytes();
            if let Err(error) = &buffered
                && let Some(io) = error.downcast_ref::<std::io::Error>()
                && io.kind() == std::io::ErrorKind::Interrupted
            {
                continue;
            }
            let n = buffered?;
            if now() >= deadline {
                return Err(BUSY.into());
            }
            if n == 0 {
                return Ok(());
            }
            for _ in 0..n {
                if now() >= deadline {
                    return Err(BUSY.into());
                }
                let byte = self.transport.read_byte(deadline)?.ok_or(BUSY)?;
                match self.parse(byte) {
                    Some(Parsed::Frame(frame)) => self.queue(frame),
                    Some(Parsed::Collision) => {
                        return Err("CI-V collision; reconnect before another command".into());
                    }
                    None => {}
                }
            }
        }
        Err(BUSY.into())
    }

    pub(super) fn exchange(
        &mut self,
        command: &[u8],
        expected: ExpectedReply,
        deadline: Instant,
    ) -> Result<Frame> {
        self.exchange_if(command, expected, deadline, || Ok(()))
    }

    pub(super) fn exchange_if(
        &mut self,
        command: &[u8],
        expected: ExpectedReply,
        deadline: Instant,
        before_send: impl FnOnce() -> Result<()>,
    ) -> Result<Frame> {
        const AMBIGUOUS: &str =
            "Ambiguous CI-V response. Reconnect before sending another command.";
        let now = Instant::now();
        let remaining = deadline
            .checked_duration_since(now)
            .ok_or("CI-V deadline elapsed")?;
        self.session.ensure_ready()?;
        // Preserve time for a best-effort PTT OFF even under continuous input.
        let idle_deadline = now + (remaining / 2).min(Duration::from_millis(50));
        #[cfg(test)]
        let clock = T::idle_clock(now);
        #[cfg(not(test))]
        let clock = Instant::now;
        self.drain_idle(idle_deadline, clock)
            .inspect_err(|_| self.session.invalidate())?;
        if Instant::now() >= deadline {
            return Err("CI-V deadline elapsed".into());
        }
        before_send()?;
        let Event::Send(frame) =
            self.session
                .begin(command.to_vec(), expected, remaining, 0, now)?
        else {
            unreachable!()
        };
        let mut after_write = self.parser.in_progress().then(Parser::default);
        self.transport.write_frame(&frame.encode()?, deadline)?;
        while Instant::now() < deadline {
            let Some(byte) = self.transport.read_byte(deadline)? else {
                continue;
            };
            if Instant::now() >= deadline {
                break;
            }
            if self
                .session
                .invalid_reply_tail(after_write.as_ref().unwrap_or(&self.parser), byte)
            {
                self.session.invalidate();
                return Err(AMBIGUOUS.into());
            }
            // A partial idle frame still belongs in the queue. But a
            // complete reply starting after the write can also fit inside
            // that frame, e.g. after a stray FE. Its ownership is ambiguous.
            if let Some(fresh) = &mut after_write
                && let Some(Parsed::Frame(reply)) = fresh.push(byte)
                && matches!(
                    self.session.receive(reply),
                    Some(Event::Reply(_) | Event::Rejected)
                )
            {
                self.session.invalidate();
                return Err(AMBIGUOUS.into());
            }
            let parsed = self.parse(byte);
            let idle_frame = after_write.is_some();
            if !self.parser.in_progress() {
                after_write = None;
            }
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
                Some(Event::Broadcast(frame)) | Some(Event::Other(frame)) => self.queue(frame),
                _ => {}
            }
        }
        self.session.tick(Instant::now());
        Err("CI-V response timeout; reconnect before another command".into())
    }

    #[cfg(test)]
    fn read(&mut self, command: &[u8]) -> Result<Vec<u8>> {
        self.read_checked(command, |bytes| Ok(bytes.to_vec()))
    }

    pub(super) fn read_checked<V>(
        &mut self,
        command: &[u8],
        decode: impl FnOnce(&[u8]) -> Result<V>,
    ) -> Result<V> {
        self.read_checked_before(command, Instant::now() + Duration::from_secs(2), decode)
    }

    pub(super) fn read_checked_before<V>(
        &mut self,
        command: &[u8],
        deadline: Instant,
        decode: impl FnOnce(&[u8]) -> Result<V>,
    ) -> Result<V> {
        self.read_checked_if(command, deadline, || Ok(()), decode)
    }

    pub(super) fn read_checked_if<V>(
        &mut self,
        command: &[u8],
        deadline: Instant,
        before_send: impl FnOnce() -> Result<()>,
        decode: impl FnOnce(&[u8]) -> Result<V>,
    ) -> Result<V> {
        let frame = self.exchange_if(
            command,
            ExpectedReply::Data(command.to_vec()),
            deadline,
            before_send,
        )?;
        // CI-V has no transaction ID. After a malformed matching frame,
        // the actual answer could otherwise satisfy the next request.
        decode(&frame.body[command.len()..]).inspect_err(|_| self.session.invalidate())
    }

    pub(super) fn set(&mut self, command: &[u8]) -> Result<()> {
        self.set_if(command, || Ok(()))
    }

    pub(super) fn set_if(
        &mut self,
        command: &[u8],
        before_send: impl FnOnce() -> Result<()>,
    ) -> Result<()> {
        self.exchange_if(
            command,
            ExpectedReply::Ack,
            Instant::now() + Duration::from_secs(2),
            before_send,
        )?;
        Ok(())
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

    #[test]
    fn interrupted_reads_preserve_the_reply_and_terminal_errors() {
        use std::io::{Cursor, ErrorKind};

        let mut stream = Cursor::new([0xfe, 0xfe, 0xe0, 0xa4, 0xfb, 0xfd]);
        let mut received = Vec::new();
        let deadline = Instant::now() + Duration::from_secs(2);
        let error = loop {
            let mut interrupted = false;
            match read_before(deadline, "closed", |buf, _| {
                if !std::mem::replace(&mut interrupted, true) {
                    return Err(ErrorKind::Interrupted.into());
                }
                stream.read(buf)
            }) {
                Ok(Some(byte)) => received.push(byte),
                Ok(None) => panic!("lost a reply byte"),
                Err(error) => break error,
            }
        };
        assert_eq!(received, stream.into_inner());
        assert_eq!(error.to_string(), "closed");
        let error =
            read_before(deadline, "closed", |_, _| Err(ErrorKind::BrokenPipe.into())).unwrap_err();
        assert_eq!(
            error.downcast_ref::<std::io::Error>().unwrap().kind(),
            ErrorKind::BrokenPipe
        );
    }

    #[test]
    fn interrupted_read_cannot_extend_the_deadline() {
        let deadline = Instant::now() + Duration::from_millis(5);
        let mut interrupted = false;
        let result = read_before(deadline, "closed", |_, timeout| {
            assert!(!interrupted, "attempted another read past the deadline");
            interrupted = true;
            std::thread::sleep(timeout);
            Err(std::io::ErrorKind::Interrupted.into())
        });
        assert_eq!(result.unwrap(), None);
    }

    #[test]
    fn interrupted_idle_probes_preserve_queued_frames_and_fresh_replies() {
        struct Wire {
            input: VecDeque<u8>,
            probes: std::cell::Cell<usize>,
            writes: usize,
        }

        impl Transport for Wire {
            fn buffered_bytes(&self) -> Result<usize> {
                let probe = self.probes.get() + 1;
                self.probes.set(probe);
                // Interrupt the first check twice and the empty check after draining.
                if matches!(probe, 1 | 2 | 4) {
                    return Err(std::io::Error::from(std::io::ErrorKind::Interrupted).into());
                }
                Ok(self.input.len())
            }

            fn read_byte(&mut self, _: Instant) -> Result<Option<u8>> {
                Ok(self.input.pop_front())
            }

            fn write_frame(&mut self, bytes: &[u8], _: Instant) -> Result<()> {
                assert_eq!(bytes, [0xfe, 0xfe, 0xa4, 0xe0, 3, 0xfd]);
                assert!(self.input.is_empty());
                assert_eq!(self.probes.get(), 5 + self.writes);
                self.writes += 1;
                self.input
                    .extend([0xfe, 0xfe, 0xe0, 0xa4, 3, 0, 0x40, 7, 0x14, 0, 0xfd]);
                Ok(())
            }
        }

        let wire = Wire {
            input: VecDeque::from([0xfe, 0xfe, 0xe0, 0xa4, 3, 0, 0x40, 7, 7, 0, 0xfd]),
            probes: std::cell::Cell::new(0),
            writes: 0,
        };
        let mut bus = Bus::new(wire, 0xa4);
        for _ in 0..2 {
            assert_eq!(bus.read(&[3]).unwrap(), [0, 0x40, 7, 0x14, 0]);
        }
        assert_eq!(bus.transport.writes, 2);
        assert_eq!(bus.next_broadcast().unwrap().body, [3, 0, 0x40, 7, 7, 0]);
        assert_eq!(bus.next_broadcast(), None);
    }

    #[test]
    fn failed_or_expired_idle_probes_block_the_command() {
        use std::io::ErrorKind;

        struct FailedProbe(Option<ErrorKind>, std::cell::Cell<bool>);

        impl Transport for FailedProbe {
            fn idle_clock(start: Instant) -> impl FnMut() -> Instant {
                let mut first = Some(start);
                move || first.take().unwrap_or(start + Duration::from_millis(50))
            }

            fn buffered_bytes(&self) -> Result<usize> {
                assert!(!self.1.replace(true), "unexpected retry");
                match self.0 {
                    Some(kind) => Err(std::io::Error::from(kind).into()),
                    None => Ok(0),
                }
            }

            fn read_byte(&mut self, _: Instant) -> Result<Option<u8>> {
                panic!("nothing to read")
            }

            fn write_frame(&mut self, _: &[u8], _: Instant) -> Result<()> {
                panic!("idle check failed")
            }
        }

        // An empty probe that finishes on the deadline is also too late.
        for kind in [
            Some(ErrorKind::BrokenPipe),
            Some(ErrorKind::Interrupted),
            None,
        ] {
            let mut bus = Bus::new(FailedProbe(kind, std::cell::Cell::new(false)), 0xa4);
            let error = bus.read(&[3]).unwrap_err();
            if kind == Some(ErrorKind::BrokenPipe) {
                assert_eq!(
                    error.downcast_ref::<std::io::Error>().unwrap().kind(),
                    ErrorKind::BrokenPipe
                );
            } else {
                assert!(error.to_string().contains("still busy"), "{error}");
            }
            assert!(bus.read(&[3]).is_err());
        }
    }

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
    fn broadcast_completion_at_or_after_deadline_defers_the_frame_once() {
        use std::sync::atomic::{AtomicBool, Ordering};

        struct Stream<'a> {
            bytes: std::vec::IntoIter<u8>,
            complete: &'a AtomicBool,
        }

        impl Transport for Stream<'_> {
            fn read_byte(&mut self, _: Instant) -> Result<Option<u8>> {
                let byte = self.bytes.next().expect("no second frame on the wire");
                if byte == 0xfd {
                    self.complete.store(true, Ordering::Relaxed);
                }
                Ok(Some(byte))
            }

            fn write_frame(&mut self, _: &[u8], _: Instant) -> Result<()> {
                panic!("polling must not write")
            }
        }

        let start = Instant::now();
        let deadline = start + Duration::from_secs(1);
        for address in [0xa4, 0xb2] {
            for finish in [
                deadline - Duration::from_nanos(1),
                deadline,
                deadline + Duration::from_nanos(1),
            ] {
                let complete = AtomicBool::new(false);
                let bytes = vec![0xfe, 0xfe, 0, address, 0, 0, 0x40, 0x07, 0x14, 0, 0xfd];
                let mut bus = Bus::new(
                    Stream {
                        bytes: bytes.into_iter(),
                        complete: &complete,
                    },
                    address,
                );
                let received = bus
                    .poll_with_clock(deadline, || {
                        if complete.load(Ordering::Relaxed) {
                            finish
                        } else {
                            start
                        }
                    })
                    .unwrap();
                let frame = if finish < deadline {
                    received.unwrap()
                } else {
                    assert_eq!(received, None);
                    bus.poll_broadcast(start).unwrap().unwrap()
                };
                assert_eq!((frame.to, frame.from), (0, address));
                assert_eq!(frame.body, [0, 0, 0x40, 0x07, 0x14, 0]);
                assert_eq!(bus.next_broadcast(), None);
            }
        }
    }

    #[test]
    fn last_idle_byte_at_the_drain_deadline_blocks_the_command() {
        struct LateIdle {
            input: VecDeque<u8>,
            split: bool,
        }
        impl Transport for LateIdle {
            fn buffered_bytes(&self) -> Result<usize> {
                Ok(self.input.len())
            }

            fn read_byte(&mut self, deadline: Instant) -> Result<Option<u8>> {
                let byte = self.input.pop_front();
                if !self.split && byte == Some(0xfd) {
                    // The final queued byte arrives as the idle budget expires.
                    std::thread::sleep(deadline.saturating_duration_since(Instant::now()));
                }
                Ok(byte)
            }

            fn write_frame(&mut self, bytes: &[u8], _: Instant) -> Result<()> {
                assert_eq!(bytes, [0xfe, 0xfe, 0xa4, 0xe0, 0x0f, 1, 0xfd]);
                self.split = true;
                self.input.extend([0xfe, 0xfe, 0xe0, 0xa4, 0xfb, 0xfd]);
                Ok(())
            }
        }

        let peer = LateIdle {
            input: VecDeque::from([0xfe, 0xfe, 0xe0, 0xa4, 0xfb, 0xfd]),
            split: false,
        };
        let mut bus = Bus::new(peer, 0xa4);
        let error = bus.set(&[0x0f, 1]).unwrap_err();
        assert!(error.to_string().contains("still busy"), "{error}");
        assert!(bus.set(&[0x0f, 1]).is_err());
        assert!(!bus.transport.split);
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

    // These two tests check reply ownership, not scheduler latency. Run the
    // idle budget on the scripted clock, but keep all I/O on the real link.
    struct Queued<T> {
        wire: T,
        drain_until: Option<Instant>,
    }

    impl<T: Transport> Queued<T> {
        fn new(wire: T) -> Self {
            Self {
                wire,
                drain_until: None,
            }
        }

        fn wait_for(&mut self, bytes: usize) {
            let until = Instant::now() + Duration::from_secs(3);
            while self.wire.buffered_bytes().unwrap() < bytes {
                assert!(Instant::now() < until, "pending CI-V frame did not arrive");
                std::thread::yield_now();
            }
            // A simulated idle deadline cannot be used as a wall-clock I/O
            // timeout. Bound the entire queued read by one command budget.
            self.drain_until = Some(Instant::now() + Duration::from_secs(2));
        }
    }

    impl<T: Transport> Transport for Queued<T> {
        fn idle_clock(start: Instant) -> impl FnMut() -> Instant {
            simulated_idle_clock(start)
        }

        fn buffered_bytes(&self) -> Result<usize> {
            self.wire.buffered_bytes()
        }

        fn read_byte(&mut self, deadline: Instant) -> Result<Option<u8>> {
            self.wire.read_byte(self.drain_until.unwrap_or(deadline))
        }

        fn write_frame(&mut self, bytes: &[u8], deadline: Instant) -> Result<()> {
            self.drain_until = None;
            self.wire.write_frame(bytes, deadline)
        }
    }

    #[test]
    fn queued_tcp_ack_cannot_confirm_the_next_command() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let timeout = Duration::from_secs(3);
        let tcp = TcpTransport::connect(listener.local_addr().unwrap(), timeout).unwrap();
        let (mut peer, _) = listener.accept().unwrap();
        peer.set_read_timeout(Some(timeout)).unwrap();
        let mut radio = Bus::new(Queued::new(tcp), 0xa4);
        std::thread::scope(|scope| {
            let server = scope.spawn(|| {
                let mut request = [0; 7];
                peer.read_exact(&mut request).unwrap();
                assert_eq!(request, [0xfe, 0xfe, 0xa4, 0xe0, 6, 1, 0xfd]);
                peer.write_all(&[
                    0xfe, 0xfe, 0xe0, 0xa4, 0xfb, 0xfd, 0xfe, 0xfe, 0xe0, 0xa4, 0xfb, 0xfd, 0xfe,
                    0xfe, 0, 0xa4, 1, 1, 0xfd,
                ])
                .unwrap();
                peer.read_exact(&mut request).unwrap();
                assert_eq!(request, [0xfe, 0xfe, 0xa4, 0xe0, 0x0f, 1, 0xfd]);
                peer.write_all(&[0xfe, 0xfe, 0xe0, 0xa4, 0xfa, 0xfd])
                    .unwrap();
            });
            radio.set(&[6, 1]).unwrap();
            // Both the duplicate ACK and the following broadcast must be pending.
            radio.transport.wait_for(6 + 7);
            let result = radio.set(&[0x0f, 1]);
            server.join().unwrap();
            assert_eq!(result.unwrap_err().to_string(), "CI-V command rejected");
            assert_eq!(radio.next_broadcast().unwrap().body, [0xfb]);
            assert_eq!(radio.next_broadcast().unwrap().body, [1, 1]);
        });
    }

    #[cfg(unix)]
    #[test]
    fn queued_serial_frequency_cannot_replace_a_new_reading() {
        use serialport::SerialPort;
        let (mut peer, mut slave) = serialport::TTYPort::pair().unwrap();
        slave.set_exclusive(false).unwrap();
        peer.set_timeout(Duration::from_secs(3)).unwrap();
        let port = SerialTransport::open(&slave.name().unwrap(), 19_200).unwrap();
        let mut radio = Bus::new(Queued::new(port), 0xb2);
        peer.write_all(&[0xfe, 0xfe, 0xe0, 0xb2, 3, 0, 0x40, 7, 7, 0, 0xfd])
            .unwrap();
        radio.transport.wait_for(11);
        std::thread::scope(|scope| {
            let server = scope.spawn(|| {
                let mut request = [0; 6];
                peer.read_exact(&mut request).unwrap();
                assert_eq!(request, [0xfe, 0xfe, 0xb2, 0xe0, 3, 0xfd]);
                peer.write_all(&[0xfe, 0xfe, 0xe0, 0xb2, 3, 0, 0x40, 7, 0x14, 0, 0xfd])
                    .unwrap();
            });
            let dial = radio.read(&[3]).unwrap();
            server.join().unwrap();
            assert_eq!(civ::decode_frequency(&dial).unwrap(), 14_074_000);
            let old = radio.next_broadcast().unwrap();
            assert_eq!(civ::decode_frequency(&old.body[1..]).unwrap(), 7_074_000);
        });
    }

    #[test]
    fn queued_idle_prefix_cannot_hide_a_new_rejection() {
        #[derive(Default)]
        struct Partial {
            requests: usize,
            input: VecDeque<u8>,
        }
        impl Transport for Partial {
            fn write_frame(&mut self, _: &[u8], _: Instant) -> Result<()> {
                self.requests += 1;
                self.input.extend([
                    0xfe, 0xfe, 0xe0, 0xa4, 0xfa, 0xfd, 0xfe, 0xfe, 0xe0, 0xa4, 0xfb, 0xfd,
                ]);
                Ok(())
            }

            fn read_byte(&mut self, _: Instant) -> Result<Option<u8>> {
                Ok(self.input.pop_front())
            }
        }
        let mut radio = Bus::new(Partial::default(), 0xa4);
        assert_eq!(radio.parser.push(0xfe), None);
        let error = radio.set(&[6, 1]).unwrap_err();
        assert!(error.to_string().contains("Ambiguous"));
        assert!(radio.set(&[6, 1]).is_err());
        assert_eq!(radio.transport.requests, 1);
    }

    #[test]
    fn malformed_status_cannot_hide_in_an_oversized_or_interrupted_frame() {
        for address in [0xa4, 0xb2] {
            let ack = [0xfe, 0xfe, 0xe0, address, 0xfb, 0xfd];
            for status in [0xfa, 0xfb] {
                let mut bytes = vec![0xfe, 0xfe, 0xe0, address, status];
                bytes.extend([0; 4094]);
                bytes.push(0xfd);
                bytes.extend(ack);
                for idle in [&[][..], &[0xfe]] {
                    let mut bus = interrupted(address, idle, idle.len(), &bytes);
                    assert!(bus.set(&[0x0f, 1]).is_err());
                    assert!(bus.set(&[0x0f, 0]).is_err());
                }

                let old = [0xfe, 0xfe, 0xe0, address, status, 0, 0xfd];
                for at in 1..old.len() {
                    let mut bus = interrupted(address, &old, at, &ack);
                    bus.set(&[0x0f, 1]).unwrap();
                    assert_eq!(bus.next_broadcast().unwrap().body, [status, 0]);
                }
            }
        }
    }

    #[test]
    fn interrupted_reply_cannot_be_replaced_by_a_later_reading() {
        for address in [0xa4, 0xb2] {
            for padding in [0, 1, 4088, 4093, 4094, 4097] {
                let mut bytes = vec![0xfe, 0xfe, 0xe1, 0x94, 0x03];
                bytes.extend(std::iter::repeat_n(0x11, padding));
                // The foreign frame lacked an FD. The first complete reply
                // reports RX and a later (stale) one reports TX.
                bytes.extend([0xfe, 0xfe, 0xe0, address, 0x1c, 0x00, 0x00, 0xfd]);
                bytes.extend([0xfe, 0xfe, 0xe0, address, 0x1c, 0x00, 0x01, 0xfd]);
                for idle in [&[][..], &[0xfe]] {
                    let mut bus = interrupted(address, idle, idle.len(), &bytes);
                    let result = bus.read(&[0x1c, 0x00]);
                    assert!(result.is_err(), "padding={padding}: {result:?}");
                    assert!(bus.read(&[0x1c, 0x00]).is_err());
                }
            }
        }
    }

    #[test]
    fn payload_preambles_and_foreign_headers_are_not_replies() {
        for (to, from, command) in [(0xe1, 0xa4, 0xfa), (0xe0, 0x94, 0xfa), (0xe0, 0xa4, 0x03)] {
            let data = [0x15, 0xfe, 0xfe, to, from, command];
            let mut bytes = vec![0xfe, 0xfe, 0x00, 0x94];
            bytes.extend(data);
            bytes.extend([0xfd, 0xfe, 0xfe, 0xfe, 0xe0, 0xa4, 0xfb, 0xfd]);
            let mut bus = interrupted(0xa4, &[], 0, &bytes);
            bus.set(&[0x0f, 0x01]).unwrap();
            assert_eq!(bus.next_broadcast().unwrap().body, data);
        }
    }

    #[test]
    fn nested_prefix_must_include_the_entire_query() {
        for command in [&[0x1c, 0x00][..], &[0x1a, 0x05, 0x00, 0x56]] {
            let mut payload = vec![0x15, 0xfe, 0xfe, 0xfe, 0xe0, 0xb2];
            payload.extend(command);
            for matched in [true, false] {
                if !matched {
                    *payload.last_mut().unwrap() ^= 1;
                }
                let mut bytes = vec![0xfe, 0xfe, 0, 0x94];
                bytes.extend(&payload);
                bytes.extend([0xfd, 0xfe, 0xfe, 0xe0, 0xb2]);
                bytes.extend(command);
                bytes.extend([1, 0xfd]);
                let mut bus = interrupted(0xb2, &[], 0, &bytes);
                if matched {
                    assert!(bus.read(command).is_err());
                } else {
                    assert_eq!(bus.read(command).unwrap(), [1]);
                    assert_eq!(bus.next_broadcast().unwrap().body, payload);
                }
            }
        }
    }

    #[test]
    fn oversized_data_is_matched_by_both_addresses_and_full_query() {
        for address in [0xa4, 0xb2] {
            let answer = [0xfe, 0xfe, 0xe0, address, 0x1c, 0x00, 0x01, 0xfd];
            for (to, from, command, sub, matching) in [
                (0xe0, address, 0x1c, 0x00, true),
                (0xe1, address, 0x1c, 0x00, false),
                (0xe0, 0x94, 0x1c, 0x00, false),
                (0xe0, address, 0x15, 0x00, false),
                (0xe0, address, 0x1c, 0x01, false),
                (0x00, address, 0x1c, 0x00, false),
            ] {
                let mut bytes = vec![0xfe, 0xfe, to, from, command, sub];
                bytes.extend([0; 4093]);
                bytes.push(0xfd);
                for idle in [&[][..], &[0xfe]] {
                    let mut input = bytes.clone();
                    input.extend(answer);
                    let mut bus = interrupted(address, idle, idle.len(), &input);
                    let result = bus.read(&[0x1c, 0x00]);
                    if matching {
                        assert!(result.is_err(), "unexpected PTT state {result:?}");
                        assert!(bus.read(&[0x1c, 0x00]).is_err());
                    } else {
                        assert_eq!(result.unwrap(), [1]);
                    }
                }

                // This one started before the query. Its tail still belongs to idle input.
                let mut bus = interrupted(address, &bytes, 6, &answer);
                assert_eq!(bus.read(&[0x1c, 0x00]).unwrap(), [1]);
            }
        }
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
