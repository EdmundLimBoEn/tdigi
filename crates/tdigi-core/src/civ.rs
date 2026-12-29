//! Transport-independent Icom CI-V framing and transaction handling.
//!
//! Frame format, frequency encoding, and IC-7760 address: Icom, IC-7760
//! CI-V Reference Guide, pp. 2 and 16,
//! <https://www.icomeurope.com/wp-content/uploads/2025/01/IC-7760_ENG_CI-V_0.pdf>.
//! Hamlib treats `FC` as a collision terminator; this is UNVERIFIED on the
//! IC-7760: <https://github.com/Hamlib/Hamlib/blob/master/rigs/icom/frame.c>.
//! A transaction has no wire-level identifier. After any retry or timeout,
//! a late reply can be mistaken for a later request. Resynchronize the bus
//! before creating a new session.

use std::time::{Duration, Instant};

pub const BROADCAST: u8 = 0x00;
pub const DEFAULT_CONTROLLER: u8 = 0xe0;
/// Icom IC-705 CI-V Reference Guide, p. 2, <https://www.icomjapan.com/support/manual/3064/>.
pub const IC_705_ADDRESS: u8 = 0xa4;
pub const OK: u8 = 0xfb;
pub const NG: u8 = 0xfa;
const PREAMBLE: u8 = 0xfe;
const END: u8 = 0xfd;
const JAM: u8 = 0xfc;
const MAX_FRAME_BODY: usize = 4096;

// Replies reverse the addresses (IC-7760 CI-V guide, p. 2). With equal IDs
// a 25 dial write is indistinguishable from a read reply.
pub(crate) fn valid_endpoints(controller: u8, radio: u8) -> bool {
    controller != radio
        && [controller, radio]
            .into_iter()
            .all(|id| id != BROADCAST && id < JAM)
}

/// Addresses for models whose defaults have been checked against a manual.
/// Other models require an explicitly configured address (UNVERIFIED defaults).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Model {
    pub name: &'static str,
    pub default_address: Option<u8>,
}

pub const MODELS: &[Model] = &[
    Model {
        name: "Xiegu G90",
        default_address: Some(0x88),
    },
    Model {
        name: "IC-905",
        default_address: Some(0xac),
    },
    Model {
        name: "IC-7760",
        default_address: Some(0xb2),
    },
    Model {
        name: "IC-7300",
        default_address: Some(0x94),
    },
    Model {
        name: "IC-7610",
        default_address: Some(0x98),
    },
    Model {
        name: "IC-705",
        default_address: Some(IC_705_ADDRESS),
    },
    Model {
        name: "IC-9700",
        default_address: Some(0xa2),
    },
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub to: u8,
    pub from: u8,
    /// Command, optional subcommand, and data in wire order.
    pub body: Vec<u8>,
}

fn valid_addresses(to: u8, from: u8) -> bool {
    [to, from]
        .into_iter()
        .all(|address| !matches!(address, END | JAM | PREAMBLE))
}

impl Frame {
    /// CI-V has no escaping for the terminator in an ordinary command frame.
    pub fn encode(&self) -> Result<Vec<u8>, &'static str> {
        if self.body.is_empty()
            || self.body.len() + 2 > MAX_FRAME_BODY
            || !valid_addresses(self.to, self.from)
            || self.body.iter().any(|b| [END, JAM].contains(b))
        {
            return Err("invalid CI-V frame");
        }
        let mut bytes = Vec::with_capacity(self.body.len() + 5);
        bytes.extend([PREAMBLE, PREAMBLE, self.to, self.from]);
        bytes.extend_from_slice(&self.body);
        bytes.push(END);
        Ok(bytes)
    }
}

/// Streaming parser with bounded memory. Feed it arbitrary read fragments.
#[derive(Debug, Default)]
pub struct Parser {
    preamble: u8,
    body: Vec<u8>,
    collecting: bool,
    overflow: bool,
    body_tail: [u8; 4],
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Parsed {
    Frame(Frame),
    Collision,
}

impl Parser {
    pub(crate) fn in_progress(&self) -> bool {
        self.collecting || self.preamble != 0
    }

    pub(crate) fn nested_update(&self, radio: u8, byte: u8) -> bool {
        matches!(byte, 0x00 | 0x01)
            && matches!(self.body_tail, [PREAMBLE, PREAMBLE, BROADCAST | DEFAULT_CONTROLLER, from] if from == radio)
    }

    pub fn push(&mut self, byte: u8) -> Option<Parsed> {
        if byte == JAM {
            *self = Self::default();
            return Some(Parsed::Collision);
        }
        if !self.collecting {
            if byte == PREAMBLE {
                self.preamble += 1;
                if self.preamble == 2 {
                    self.collecting = true;
                    self.preamble = 0;
                }
            } else {
                self.preamble = 0;
            }
            return None;
        }
        // Extra preamble bytes are common on the bus.
        if self.body.is_empty() && byte == PREAMBLE && !self.overflow {
            return None;
        }
        if byte == END {
            self.body_tail = [0; 4];
            self.collecting = false;
            let valid = !self.overflow
                && self.body.len() >= 3
                && valid_addresses(self.body[0], self.body[1]);
            self.overflow = false;
            let bytes = std::mem::take(&mut self.body);
            return valid.then(|| {
                Parsed::Frame(Frame {
                    to: bytes[0],
                    from: bytes[1],
                    body: bytes[2..].to_vec(),
                })
            });
        }
        // Keep a possible embedded reply header even while discarding overflow.
        self.body_tail.copy_within(1.., 0);
        self.body_tail[3] = byte;
        if !self.overflow {
            if self.body.len() == MAX_FRAME_BODY {
                self.body.clear();
                self.overflow = true;
            } else {
                self.body.push(byte);
            }
        }
        None
    }
}

/// Encode a five-byte, little-endian packed-BCD frequency in Hz.
pub fn encode_frequency(mut hz: u64) -> Result<[u8; 5], &'static str> {
    if hz >= 10_000_000_000 {
        return Err("frequency does not fit five BCD bytes");
    }
    let mut bytes = [0; 5];
    for byte in &mut bytes {
        *byte = (hz % 10) as u8;
        hz /= 10;
        *byte |= ((hz % 10) as u8) << 4;
        hz /= 10;
    }
    Ok(bytes)
}

pub fn decode_frequency(bytes: &[u8]) -> Result<u64, &'static str> {
    if bytes.len() != 5 {
        return Err("frequency must contain five BCD bytes");
    }
    let mut value = 0;
    for &byte in bytes.iter().rev() {
        let high = byte >> 4;
        let low = byte & 0x0f;
        if high > 9 || low > 9 {
            return Err("invalid BCD digit");
        }
        value = value * 100 + u64::from(high) * 10 + u64::from(low);
    }
    Ok(value)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExpectedReply {
    Ack,
    /// Some Xiegu firmware replies with the PTT command and state.
    AckOrEcho,
    /// Full command and subcommand prefix, excluding address and preamble.
    Data(Vec<u8>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    Send(Frame),
    Reply(Frame),
    Rejected,
    Timeout,
    Collision,
    Broadcast(Frame),
    Other(Frame),
}

#[derive(Debug)]
struct Pending {
    frame: Frame,
    expected: ExpectedReply,
    deadline: Instant,
    timeout: Duration,
    retries: u8,
    retried: bool,
    nested_prefix: usize,
}

impl Pending {
    // A truncated frame can swallow a complete reply. FE is legal in a
    // payload, so check both addresses and the full query before giving up.
    fn nested_reply(&mut self, parser: &Parser, byte: u8) -> bool {
        if parser.body_tail == [PREAMBLE, PREAMBLE, self.frame.from, self.frame.to] {
            self.nested_prefix = 0;
            if matches!(byte, NG | OK) {
                return true;
            }
        } else if self.nested_prefix == 0 {
            return false;
        }
        let prefix = match &self.expected {
            ExpectedReply::Data(prefix) => prefix,
            ExpectedReply::AckOrEcho => &self.frame.body,
            ExpectedReply::Ack => return false,
        };
        if prefix.get(self.nested_prefix) != Some(&byte) {
            self.nested_prefix = 0;
            return false;
        }
        self.nested_prefix += 1;
        self.nested_prefix == prefix.len()
    }
}

/// A single outstanding exchange. The transport sends `Send` events and feeds
/// received frames and timer ticks back into this state machine.
#[derive(Debug)]
pub struct Session {
    controller: u8,
    radio: u8,
    pending: Option<Pending>,
    needs_resync: bool,
}

impl Session {
    pub fn new(controller: u8, radio: u8) -> Self {
        Self {
            controller,
            radio,
            pending: None,
            needs_resync: false,
        }
    }

    pub(crate) fn ensure_ready(&self) -> Result<(), &'static str> {
        if !valid_endpoints(self.controller, self.radio) {
            return Err("invalid CI-V transaction");
        }
        if self.pending.is_some() || self.needs_resync {
            return Err("CI-V session busy or requires resynchronization");
        }
        Ok(())
    }

    pub(crate) fn invalidate(&mut self) {
        self.pending = None;
        self.needs_resync = true;
    }

    /// Retries are opt-in. Only use them for commands safe to repeat.
    pub fn begin(
        &mut self,
        body: Vec<u8>,
        expected: ExpectedReply,
        timeout: Duration,
        retries: u8,
        now: Instant,
    ) -> Result<Event, &'static str> {
        self.ensure_ready()?;
        if timeout.is_zero()
            || matches!(&expected, ExpectedReply::Data(prefix) if prefix.is_empty())
        {
            return Err("invalid CI-V transaction");
        }
        let frame = Frame {
            to: self.radio,
            from: self.controller,
            body,
        };
        frame.encode()?;
        let deadline = now.checked_add(timeout).ok_or("invalid CI-V deadline")?;
        self.pending = Some(Pending {
            frame: frame.clone(),
            expected,
            deadline,
            timeout,
            retries,
            retried: false,
            nested_prefix: 0,
        });
        Ok(Event::Send(frame))
    }

    fn expects(&self, body: &[u8]) -> bool {
        self.pending.as_ref().is_some_and(|p| match &p.expected {
            ExpectedReply::Ack => body == [OK],
            ExpectedReply::AckOrEcho => body == [OK] || body == p.frame.body,
            ExpectedReply::Data(prefix) => body.starts_with(prefix),
        })
    }

    pub(crate) fn invalid_reply_tail(&mut self, parser: &Parser, byte: u8) -> bool {
        if self
            .pending
            .as_mut()
            .is_some_and(|p| p.nested_reply(parser, byte))
        {
            return true;
        }
        // Reject extra status bytes or overflowing replies before the parser loses the prefix.
        if matches!(byte, END | JAM) {
            return false;
        }
        let [to, from, body @ ..] = parser.body.as_slice() else {
            return false;
        };
        *to == self.controller
            && *from == self.radio
            && (matches!(body, [OK | NG])
                || (parser.body.len() == MAX_FRAME_BODY && self.expects(body)))
    }

    pub fn receive(&mut self, frame: Frame) -> Option<Event> {
        if self.pending.as_ref().is_some_and(|p| frame == p.frame) {
            return None;
        }
        if frame.from == self.radio
            && (frame.to == BROADCAST
                || (frame.to == self.controller && matches!(frame.body.first(), Some(0x00 | 0x01))))
        {
            return Some(Event::Broadcast(frame));
        }
        if frame.from == self.radio && frame.to == self.controller {
            if frame.body == [NG] && self.pending.is_some() {
                self.needs_resync = self.pending.take().is_some_and(|p| p.retried);
                return Some(Event::Rejected);
            }
            if self.expects(&frame.body) {
                self.needs_resync = self.pending.take().is_some_and(|p| p.retried);
                return Some(Event::Reply(frame));
            }
        }
        Some(Event::Other(frame))
    }

    pub fn tick(&mut self, now: Instant) -> Option<Event> {
        let pending = self.pending.as_mut()?;
        if now < pending.deadline {
            return None;
        }
        if pending.retries > 0 {
            pending.retries -= 1;
            if let Some(deadline) = now.checked_add(pending.timeout) {
                pending.deadline = deadline;
                pending.retried = true;
                pending.nested_prefix = 0;
                return Some(Event::Send(pending.frame.clone()));
            }
        }
        self.invalidate();
        Some(Event::Timeout)
    }

    /// Notify the session when the transport detects a bus collision or jam.
    /// The transport must stop transmitting and resynchronize before a new session.
    pub fn collision(&mut self) -> Option<Event> {
        let pending = self.pending.is_some();
        self.invalidate();
        pending.then_some(Event::Collision)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn radio(body: &[u8]) -> Frame {
        Frame {
            to: DEFAULT_CONTROLLER,
            from: 0xb2,
            body: body.to_vec(),
        }
    }

    #[test]
    fn known_frequency_and_fragmented_frame() {
        let encoded = encode_frequency(14_074_000).unwrap();
        assert_eq!(encoded, [0x00, 0x40, 0x07, 0x14, 0x00]);
        assert_eq!(decode_frequency(&encoded), Ok(14_074_000));
        assert!(decode_frequency(&[0xfa, 0, 0, 0, 0]).is_err());
        assert!(encode_frequency(10_000_000_000).is_err());
        let mut parser = Parser::default();
        let bytes = [
            0x40, 0xfe, 0x10, 0xfe, 0xfe, 0xfe, 0xe0, 0xb2, 0x03, 0x00, 0x40, 0x07, 0x14, 0x00,
            0xfd,
        ];
        let frames: Vec<_> = bytes.into_iter().filter_map(|b| parser.push(b)).collect();
        assert_eq!(
            frames,
            [Parsed::Frame(radio(&[0x03, 0x00, 0x40, 0x07, 0x14, 0x00]))]
        );
    }

    #[test]
    fn dial_reads_require_distinct_unicast_endpoints() {
        let now = Instant::now();
        let delay = Duration::from_secs(1);
        let read = |session: &mut Session| {
            let command = vec![0x25, 0];
            session.begin(command.clone(), ExpectedReply::Data(command), delay, 1, now)
        };
        for (controller, radio) in [
            (0, 0xb2),
            (0xe0, 0),
            (0xe0, 0xe0),
            (0xb2, 0xb2),
            (0xff, 0xb2),
            (0xe0, 0xff),
        ] {
            let mut session = Session::new(controller, radio);
            assert_eq!(read(&mut session), Err("invalid CI-V transaction"));
            assert_eq!(session.tick(now + delay), None);
        }

        let dial = |to, from| Frame {
            to,
            from,
            body: vec![0x25, 0, 0, 0x40, 0x07, 0x14, 0],
        };
        for (controller, radio) in [(0xe1, 0xe0), (0xe0, 0xfa), (0xe0, 0xfb)] {
            let mut session = Session::new(controller, radio);
            let Event::Send(request) = read(&mut session).unwrap() else {
                panic!()
            };
            assert_eq!(
                request.encode().unwrap(),
                [0xfe, 0xfe, radio, controller, 0x25, 0, 0xfd]
            );
            let write = dial(radio, controller);
            let reply = dial(controller, radio);
            assert_eq!(session.receive(write.clone()), Some(Event::Other(write)));
            assert_eq!(session.receive(reply.clone()), Some(Event::Reply(reply)));
        }
    }

    #[test]
    fn broadcast_and_echo_do_not_complete_a_command() {
        let now = Instant::now();
        let mut session = Session::new(DEFAULT_CONTROLLER, 0xb2);
        let Event::Send(command) = session
            .begin(
                vec![0x03],
                ExpectedReply::Data(vec![0x03]),
                Duration::from_secs(1),
                0,
                now,
            )
            .unwrap()
        else {
            panic!()
        };
        assert_eq!(session.receive(command), None);
        let broadcast = Frame {
            to: BROADCAST,
            from: 0xb2,
            body: vec![0x00, 0x00, 0x40, 0x07, 0x14, 0x00],
        };
        assert_eq!(
            broadcast.encode().unwrap(),
            [
                0xfe, 0xfe, 0x00, 0xb2, 0x00, 0x00, 0x40, 0x07, 0x14, 0x00, 0xfd
            ]
        );
        assert_eq!(
            session.receive(broadcast.clone()),
            Some(Event::Broadcast(broadcast))
        );
        let answer = radio(&[0x03, 0x00, 0x40, 0x07, 0x14, 0x00]);
        assert_eq!(session.receive(answer.clone()), Some(Event::Reply(answer)));
    }

    #[test]
    fn reject_retry_timeout_and_collision() {
        let now = Instant::now();
        let delay = Duration::from_millis(10);
        let mut session = Session::new(DEFAULT_CONTROLLER, 0xb2);
        let send = session
            .begin(vec![0x05, 0x00], ExpectedReply::Ack, delay, 0, now)
            .unwrap();
        assert!(matches!(send, Event::Send(_)));
        assert_eq!(session.receive(radio(&[NG])), Some(Event::Rejected));
        let send = session
            .begin(vec![0x03], ExpectedReply::Data(vec![0x03]), delay, 1, now)
            .unwrap();
        assert_eq!(session.tick(now + delay), Some(send));
        assert_eq!(session.tick(now + delay * 2), Some(Event::Timeout));
        assert!(
            session
                .begin(vec![0x03], ExpectedReply::Data(vec![0x03]), delay, 0, now)
                .is_err()
        );
        let mut session = Session::new(DEFAULT_CONTROLLER, 0xb2);
        session
            .begin(vec![0x03], ExpectedReply::Data(vec![0x03]), delay, 0, now)
            .unwrap();
        assert_eq!(session.collision(), Some(Event::Collision));
        assert!(
            session
                .begin(vec![0x03], ExpectedReply::Data(vec![0x03]), delay, 0, now)
                .is_err()
        );
    }

    #[test]
    fn jam_interrupts_partial_frame_and_retry_requires_resynchronization() {
        let mut parser = Parser::default();
        let input = [
            0xfe, 0xfe, 0xb2, 0xe0, 0x03, JAM, 0xfe, 0xfe, 0xe0, 0xb2, OK, END,
        ];
        let parsed: Vec<_> = input.into_iter().filter_map(|b| parser.push(b)).collect();
        assert_eq!(parsed, [Parsed::Collision, Parsed::Frame(radio(&[OK]))]);
        let now = Instant::now();
        let delay = Duration::from_millis(10);
        let mut session = Session::new(DEFAULT_CONTROLLER, 0xb2);
        session
            .begin(vec![0x03], ExpectedReply::Data(vec![0x03]), delay, 1, now)
            .unwrap();
        assert!(matches!(session.tick(now + delay), Some(Event::Send(_))));
        assert!(matches!(
            session.receive(radio(&[0x03, 0, 0, 0, 0, 0])),
            Some(Event::Reply(_))
        ));
        assert!(
            session
                .begin(vec![0x05, 0], ExpectedReply::Ack, delay, 0, now)
                .is_err()
        );
    }

    #[test]
    fn parser_recovers_after_oversized_and_short_frames() {
        let mut parser = Parser::default();
        for b in [0xfe, 0xfe, 0xe0, 0xfd, 0xfe, 0xfe]
            .into_iter()
            .chain(std::iter::repeat_n(0x11, MAX_FRAME_BODY + 1))
            .chain([0xfd])
        {
            assert!(parser.push(b).is_none());
        }
        let frame = radio(&[OK]);
        let output: Vec<_> = frame
            .encode()
            .unwrap()
            .into_iter()
            .filter_map(|b| parser.push(b))
            .collect();
        assert_eq!(output, [Parsed::Frame(frame)]);
    }

    #[test]
    fn reserved_source_bytes_never_produce_frames_or_hide_the_next_one() {
        for source in 0..=u8::MAX {
            let mut parser = Parser::default();
            let wire = [
                0xfe, 0xfe, 0xe0, source, 0xfb, 0xfd, 0xfe, 0xfe, 0xfe, 0xe0, 0xb2, 0x03, 0xfe,
                0xfd,
            ];
            let actual: Vec<_> = wire.into_iter().filter_map(|b| parser.push(b)).collect();
            let mut expected = match source {
                0xfc => vec![Parsed::Collision],
                0xfd | 0xfe => vec![],
                _ => vec![Parsed::Frame(Frame {
                    to: 0xe0,
                    from: source,
                    body: vec![0xfb],
                })],
            };
            expected.push(Parsed::Frame(radio(&[0x03, 0xfe])));
            assert_eq!(actual, expected, "source {source:02X}");
        }
    }

    #[test]
    fn parser_short_deterministic_fuzz_and_round_trips() {
        let mut seed = 0x83f4_282au32;
        let mut parser = Parser::default();
        for _ in 0..200_000 {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            if let Some(Parsed::Frame(frame)) = parser.push(seed as u8) {
                assert!(!frame.body.is_empty());
                assert!(frame.body.len() + 2 <= MAX_FRAME_BODY);
                assert!(frame.encode().is_ok(), "{frame:?}");
            }
        }
        for hz in (0..10_000_000_000).step_by(7_919_191) {
            assert_eq!(decode_frequency(&encode_frequency(hz).unwrap()), Ok(hz));
        }
    }
}
