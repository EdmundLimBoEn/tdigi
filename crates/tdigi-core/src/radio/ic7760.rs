//! IC-7760 CI-V control. Command formats are from Icom's CI-V guide,
//! pp. 2–5, 14–16 and 22–25:
//! <https://www.icomeurope.com/wp-content/uploads/2025/01/IC-7760_ENG_CI-V_0.pdf>.
use crate::{
    Result,
    civ::{self, Event, ExpectedReply, Frame, Parsed, Parser, Session},
    radio::interfaces::{
        MeterControl, Meters, PowerSetting, PttControl, PttKind, PttPermit, ReceiverControl,
        ReceiverId, ReceiverState, RigControl, RigState,
    },
};
use std::{
    collections::VecDeque,
    io::{Read, Write},
    net::TcpStream,
    sync::{
        Arc, Mutex, MutexGuard, TryLockError,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

pub mod scope;
pub mod simulator;

pub const ADDRESS: u8 = 0xb2;
pub const MAIN: &str = "main";
pub const SUB: &str = "sub";

/// A transport must bound every read and write to the provided deadline.
pub trait Transport: Send {
    fn write_frame(&mut self, bytes: &[u8], deadline: Instant) -> Result<()>;
    fn read_byte(&mut self, deadline: Instant) -> Result<Option<u8>>;
}

pub trait PttTransport: Transport {
    fn set_line(&mut self, kind: PttKind, enabled: bool) -> Result<()>;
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
        let remaining = deadline
            .checked_duration_since(Instant::now())
            .ok_or("TCP write deadline elapsed")?;
        self.0.set_write_timeout(Some(remaining))?;
        self.0.write_all(bytes)?;
        Ok(())
    }

    fn read_byte(&mut self, deadline: Instant) -> Result<Option<u8>> {
        let remaining = deadline
            .checked_duration_since(Instant::now())
            .ok_or("TCP read deadline elapsed")?;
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

impl PttTransport for TcpTransport {
    fn set_line(&mut self, _: PttKind, _: bool) -> Result<()> {
        Err("TCP CI-V transport does not control serial PTT lines".into())
    }
}

impl SerialTransport {
    /// `path` is the OS port for controller USB virtual port A or B.
    /// USB B must be configured for CI-V if virtual port B is selected.
    pub fn open(path: &str, baud: u32) -> Result<Self> {
        let mut port = serialport::new(path, baud)
            .timeout(Duration::from_millis(50))
            .flow_control(serialport::FlowControl::None)
            .dtr_on_open(false)
            .open()?;
        port.write_request_to_send(false)?;
        port.write_data_terminal_ready(false)?;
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
        let remaining = deadline
            .checked_duration_since(Instant::now())
            .ok_or("serial write deadline elapsed")?;
        self.port.set_timeout(remaining)?;
        self.port.write_all(bytes)?;
        Ok(())
    }

    fn read_byte(&mut self, deadline: Instant) -> Result<Option<u8>> {
        let remaining = deadline
            .checked_duration_since(Instant::now())
            .ok_or("serial read deadline elapsed")?;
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

impl PttTransport for SerialTransport {
    fn set_line(&mut self, kind: PttKind, enabled: bool) -> Result<()> {
        match kind {
            PttKind::SerialRts => self.set_rts(enabled),
            PttKind::SerialDtr => self.set_dtr(enabled),
            _ => Err("unsupported serial PTT method".into()),
        }
    }
}

/// Owns the CI-V bus. No second command may be in flight on this session.
pub struct Ic7760<T: Transport> {
    transport: T,
    address: u8,
    parser: Parser,
    session: Session,
    broadcasts: VecDeque<Frame>,
}

impl<T: Transport> Ic7760<T> {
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

    fn exchange(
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
        self.transport.write_frame(&frame.encode()?, deadline)?;
        loop {
            if Instant::now() >= deadline {
                self.session.tick(Instant::now());
                return Err("CI-V response timeout; reconnect before another command".into());
            }
            let Some(byte) = self.transport.read_byte(deadline)? else {
                continue;
            };
            let Some(parsed) = self.parser.push(byte) else {
                continue;
            };
            let event = match parsed {
                Parsed::Collision => self.session.collision(),
                Parsed::Frame(frame) => self.session.receive(frame),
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
    }

    fn read(&mut self, command: &[u8]) -> Result<Vec<u8>> {
        let frame = self.exchange(
            command,
            ExpectedReply::Data(command.to_vec()),
            Instant::now() + Duration::from_secs(2),
        )?;
        Ok(frame.body[command.len()..].to_vec())
    }

    fn set(&mut self, command: &[u8]) -> Result<()> {
        self.exchange(
            command,
            ExpectedReply::Ack,
            Instant::now() + Duration::from_secs(2),
        )?;
        Ok(())
    }

    fn set_before(&mut self, command: &[u8], deadline: Instant) -> Result<()> {
        self.exchange(command, ExpectedReply::Ack, deadline)?;
        Ok(())
    }

    fn tx_active_before(&mut self, deadline: Instant) -> Result<bool> {
        let frame = self.exchange(
            &[0x1c, 0x00],
            ExpectedReply::Data(vec![0x1c, 0x00]),
            deadline,
        )?;
        match frame.body.as_slice() {
            [0x1c, 0x00, 0] => Ok(false),
            [0x1c, 0x00, 1] => Ok(true),
            _ => Err("invalid IC-7760 transmit status".into()),
        }
    }

    pub fn frequency(&mut self, receiver: &ReceiverId) -> Result<u64> {
        let bytes = self.read(&[0x25, receiver_byte(receiver)?])?;
        Ok(civ::decode_frequency(&bytes)?)
    }

    pub fn set_frequency_for(&mut self, receiver: &ReceiverId, hz: u64) -> Result<()> {
        let mut cmd = vec![0x25, receiver_byte(receiver)?];
        cmd.extend(civ::encode_frequency(hz)?);
        self.set(&cmd)
    }

    pub fn read_mode(&mut self, receiver: &ReceiverId) -> Result<ReceiverState> {
        let bytes = self.read(&[0x26, receiver_byte(receiver)?])?;
        if bytes.len() != 3 || bytes[1] > 3 || !(1..=3).contains(&bytes[2]) {
            return Err("invalid IC-7760 mode response".into());
        }
        Ok(ReceiverState {
            frequency_hz: self.frequency(receiver)?,
            mode: mode_name(bytes[0])?.into(),
            data_mode: Some(bytes[1] != 0),
            filter: Some(bytes[2]),
        })
    }

    pub fn set_mode_for(
        &mut self,
        receiver: &ReceiverId,
        mode: &str,
        data: u8,
        filter: u8,
    ) -> Result<()> {
        if data > 3 || !(1..=3).contains(&filter) {
            return Err("invalid data mode or filter".into());
        }
        self.set(&[
            0x26,
            receiver_byte(receiver)?,
            mode_code(mode)?,
            data,
            filter,
        ])
    }

    pub fn set_dual_watch(&mut self, enabled: bool) -> Result<()> {
        self.set(&[0x07, if enabled { 0xc1 } else { 0xc0 }])
    }

    pub fn select_receiver(&mut self, receiver: &ReceiverId) -> Result<()> {
        self.set(&[0x07, 0xd0 + receiver_byte(receiver)?])
    }

    pub fn power(&mut self) -> Result<u8> {
        let value = decode_level(&self.read(&[0x14, 0x0a])?)?;
        u8::try_from(value).map_err(|_| "invalid RF power level".into())
    }

    pub fn set_power_raw(&mut self, value: u8) -> Result<()> {
        let bcd = encode_level(value);
        self.set(&[0x14, 0x0a, bcd[0], bcd[1]])
    }

    pub fn tx_active(&mut self) -> Result<bool> {
        match self.read(&[0x1c, 0x00])?.as_slice() {
            [0] => Ok(false),
            [1] => Ok(true),
            _ => Err("invalid IC-7760 transmit status".into()),
        }
    }

    /// This timeout applies to CI-V-initiated TX, not USB SEND on RTS/DTR.
    pub fn configure_civ_timeout(&mut self, setting: u8) -> Result<()> {
        if !(1..=5).contains(&setting) {
            return Err("CI-V TX timeout must be enabled".into());
        }
        self.set(&[0x1a, 0x05, 0x00, 0x56, setting])
    }

    pub fn scope_output(&mut self, enabled: bool) -> Result<()> {
        self.set(&[0x27, 0x10, u8::from(enabled)])?;
        self.set(&[0x27, 0x11, u8::from(enabled)])
    }
}

static NEXT_PTT_ID: AtomicU64 = AtomicU64::new(1);

struct PttInner<T: PttTransport> {
    radio: Mutex<Ic7760<T>>,
    id: u64,
    generation: AtomicU64,
    kind: PttKind,
}

/// A transmit handle is constructed only after the caller explicitly enables TX.
pub struct PttHandle<T: PttTransport> {
    inner: Arc<PttInner<T>>,
}

impl<T: PttTransport> Clone for PttHandle<T> {
    fn clone(&self) -> Self {
        Self {
            inner: Arc::clone(&self.inner),
        }
    }
}

impl<T: PttTransport> PttHandle<T> {
    pub fn enable(radio: Ic7760<T>, kind: PttKind) -> Result<Self> {
        if !matches!(kind, PttKind::Cat | PttKind::SerialRts | PttKind::SerialDtr) {
            return Err("unsupported IC-7760 PTT method".into());
        }
        Ok(Self {
            inner: Arc::new(PttInner {
                radio: Mutex::new(radio),
                id: NEXT_PTT_ID.fetch_add(1, Ordering::Relaxed),
                generation: AtomicU64::new(0),
                kind,
            }),
        })
    }

    fn lock_before(&self, deadline: Instant) -> Result<MutexGuard<'_, Ic7760<T>>> {
        loop {
            if Instant::now() >= deadline {
                return Err("PTT deadline elapsed; physical state unknown".into());
            }
            match self.inner.radio.try_lock() {
                Ok(radio) => return Ok(radio),
                Err(TryLockError::Poisoned(_)) => {
                    return Err("PTT control failed; physical state unknown".into());
                }
                Err(TryLockError::WouldBlock) => std::thread::sleep(Duration::from_millis(1)),
            }
        }
    }
}

impl<T: PttTransport> PttControl for PttHandle<T> {
    fn kind(&self) -> PttKind {
        self.inner.kind
    }

    fn prepare_key(&self) -> Result<PttPermit> {
        Ok(PttPermit {
            controller_id: self.inner.id,
            generation: self.inner.generation.load(Ordering::SeqCst),
        })
    }

    fn key(&self, permit: PttPermit, deadline: Instant) -> Result<()> {
        let mut radio = self.lock_before(deadline)?;
        if permit.controller_id != self.inner.id
            || permit.generation != self.inner.generation.load(Ordering::SeqCst)
        {
            return Err("PTT permit invalidated".into());
        }
        // Three minutes is the shortest documented CI-V timeout. It does not
        // apply to USB SEND, so RTS/DTR still needs an independent timeout.
        radio.set_before(&[0x1a, 0x05, 0x00, 0x56, 0x01], deadline)?;
        if permit.generation != self.inner.generation.load(Ordering::SeqCst) {
            return Err("PTT permit invalidated".into());
        }
        match self.inner.kind {
            PttKind::Cat => radio.set_before(&[0x1c, 0x00, 0x01], deadline)?,
            kind => radio.transport.set_line(kind, true)?,
        }
        if Instant::now() >= deadline {
            return Err("PTT deadline elapsed; physical state unknown".into());
        }
        Ok(())
    }

    fn release(&self, deadline: Instant) -> Result<()> {
        self.inner.generation.fetch_add(1, Ordering::SeqCst);
        let mut radio = self.lock_before(deadline)?;
        match self.inner.kind {
            PttKind::Cat => {
                if radio.set_before(&[0x1c, 0x00, 0x00], deadline).is_err() {
                    // A poisoned exchange must not prevent a best-effort OFF.
                    let frame = Frame {
                        to: radio.address,
                        from: civ::DEFAULT_CONTROLLER,
                        body: vec![0x1c, 0x00, 0x00],
                    };
                    let _ = radio.transport.write_frame(&frame.encode()?, deadline);
                    return Err("PTT release unverified; physical state unknown".into());
                }
            }
            kind => radio.transport.set_line(kind, false)?,
        }
        if radio.tx_active_before(deadline)? {
            return Err("radio still reports TX after PTT release".into());
        }
        Ok(())
    }
}

fn receiver_byte(id: &ReceiverId) -> Result<u8> {
    match id.0.as_str() {
        MAIN => Ok(0),
        SUB => Ok(1),
        _ => Err("unknown IC-7760 receiver".into()),
    }
}

fn mode_name(code: u8) -> Result<&'static str> {
    match code {
        0 => Ok("LSB"),
        1 => Ok("USB"),
        2 => Ok("AM"),
        3 => Ok("CW"),
        4 => Ok("RTTY"),
        5 => Ok("FM"),
        7 => Ok("CW-R"),
        8 => Ok("RTTY-R"),
        0x12 => Ok("PSK"),
        0x13 => Ok("PSK-R"),
        _ => Err("unsupported IC-7760 mode".into()),
    }
}

fn mode_code(mode: &str) -> Result<u8> {
    for code in [0, 1, 2, 3, 4, 5, 7, 8, 0x12, 0x13] {
        if mode_name(code)? == mode {
            return Ok(code);
        }
    }
    Err("unsupported IC-7760 mode".into())
}

fn encode_level(value: u8) -> [u8; 2] {
    [value / 100, (((value / 10) % 10) << 4) | (value % 10)]
}
fn decode_level(bytes: &[u8]) -> Result<u16> {
    if bytes.len() != 2 || bytes[0] > 2 || bytes[1] >> 4 > 9 || bytes[1] & 15 > 9 {
        return Err("invalid IC-7760 level".into());
    }
    let value =
        u16::from(bytes[0]) * 100 + u16::from(bytes[1] >> 4) * 10 + u16::from(bytes[1] & 15);
    if value > 255 {
        return Err("invalid IC-7760 level".into());
    }
    Ok(value)
}

impl<T: Transport> ReceiverControl for Ic7760<T> {
    fn receiver_state(&mut self, receiver: &ReceiverId) -> Result<ReceiverState> {
        self.read_mode(receiver)
    }
    fn set_receiver_frequency(&mut self, receiver: &ReceiverId, hz: u64) -> Result<()> {
        self.set_frequency_for(receiver, hz)
    }
    fn set_receiver_mode(&mut self, receiver: &ReceiverId, state: &ReceiverState) -> Result<()> {
        self.set_mode_for(
            receiver,
            &state.mode,
            u8::from(state.data_mode.ok_or("data mode required")?),
            state.filter.ok_or("filter required")?,
        )
    }
}

impl<T: Transport> MeterControl for Ic7760<T> {
    fn meters(&mut self, receiver: &ReceiverId) -> Result<Meters> {
        let signal = decode_level(&self.read(&[0x29, receiver_byte(receiver)?, 0x15, 0x02])?)?;
        let power = decode_level(&self.read(&[0x15, 0x11])?)?;
        let swr = decode_level(&self.read(&[0x15, 0x12])?)?;
        let alc = decode_level(&self.read(&[0x15, 0x13])?)?;
        Ok(Meters {
            signal: Some(signal.into()),
            power: Some(power.into()),
            alc: Some(alc.into()),
            swr: Some(swr.into()),
        })
    }
}

impl<T: Transport> RigControl for Ic7760<T> {
    fn state(&mut self) -> Result<RigState> {
        let selected = match self.read(&[0x07, 0xd2])?.as_slice() {
            [0] => MAIN,
            [1] => SUB,
            _ => return Err("invalid selected receiver".into()),
        };
        let state = self.read_mode(&ReceiverId(selected.into()))?;
        let split = match self.read(&[0x0f])?.as_slice() {
            [0] => false,
            [1] => true,
            _ => return Err("invalid split setting".into()),
        };
        Ok(RigState {
            frequency_hz: state.frequency_hz,
            mode: state.mode,
            split,
            power: Some(PowerSetting::Native {
                value: self.power()?.into(),
                maximum: 255,
            }),
            ptt: self.tx_active()?,
        })
    }
    fn set_frequency(&mut self, hz: u64) -> Result<()> {
        let mut cmd = vec![0x05];
        cmd.extend(civ::encode_frequency(hz)?);
        self.set(&cmd)
    }
    fn set_mode(&mut self, mode: &str) -> Result<()> {
        self.set(&[0x06, mode_code(mode)?])
    }
    fn set_split(&mut self, enabled: bool) -> Result<()> {
        self.set(&[0x0f, u8::from(enabled)])
    }
    fn set_power(&mut self, power: PowerSetting) -> Result<()> {
        match power {
            PowerSetting::Native {
                value,
                maximum: 255,
            } if value <= 255 => self.set_power_raw(value as u8),
            _ => Err("IC-7760 supports only native power settings".into()),
        }
    }
    fn set_ptt(&mut self, _enabled: bool) -> Result<()> {
        Err("PTT requires an explicitly enabled safety controller".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use simulator::Simulator;

    #[test]
    fn frequency_mode_and_power_round_trip_on_two_receivers() {
        let mut radio = Ic7760::new(Simulator::default(), ADDRESS);
        let main = ReceiverId(MAIN.into());
        let sub = ReceiverId(SUB.into());
        radio.set_frequency_for(&main, 14_074_000).unwrap();
        radio.set_frequency_for(&sub, 7_074_000).unwrap();
        radio.set_mode_for(&main, "USB", 1, 2).unwrap();
        radio.set_mode_for(&sub, "CW", 0, 3).unwrap();
        radio.set_power_raw(42).unwrap();
        assert_eq!(radio.frequency(&main).unwrap(), 14_074_000);
        assert_eq!(radio.frequency(&sub).unwrap(), 7_074_000);
        assert_eq!(
            radio.read_mode(&main).unwrap(),
            ReceiverState {
                frequency_hz: 14_074_000,
                mode: "USB".into(),
                filter: Some(2),
                data_mode: Some(true)
            }
        );
        assert_eq!(
            radio.read_mode(&sub).unwrap(),
            ReceiverState {
                frequency_hz: 7_074_000,
                mode: "CW".into(),
                filter: Some(3),
                data_mode: Some(false)
            }
        );
        assert_eq!(radio.power().unwrap(), 42);
        assert!(radio.set_mode_for(&main, "nonsense", 1, 1).is_err());
    }

    #[test]
    fn unsolicited_broadcast_does_not_mask_command_reply() {
        let mut simulator = Simulator::default();
        simulator.queue_broadcast(&[0x00, 0, 0x40, 0x07, 0x14, 0]);
        let mut radio = Ic7760::new(simulator, ADDRESS);
        assert_eq!(
            radio.frequency(&ReceiverId(MAIN.into())).unwrap(),
            14_074_000
        );
        assert_eq!(radio.next_broadcast().unwrap().body[0], 0x00);
    }

    #[test]
    fn rejected_command_does_not_change_state() {
        let mut radio = Ic7760::new(Simulator::default(), ADDRESS);
        assert!(radio.set(&[0x77, 0xff]).is_err());
        assert_eq!(
            radio.frequency(&ReceiverId(MAIN.into())).unwrap(),
            14_074_000
        );
    }

    #[test]
    fn ptt_requires_permit_sets_civ_timer_and_release_invalidates_it() {
        for kind in [PttKind::Cat, PttKind::SerialDtr, PttKind::SerialRts] {
            let radio = Ic7760::new(Simulator::default(), ADDRESS);
            let ptt = PttHandle::enable(radio, kind).unwrap();
            let deadline = || Instant::now() + Duration::from_secs(1);
            let old = ptt.prepare_key().unwrap();
            ptt.key(old, deadline()).unwrap();
            {
                let radio = ptt.inner.radio.lock().unwrap();
                assert!(radio.transport.tx());
                assert_eq!(radio.transport.timeout_setting(), 1);
            }
            ptt.release(deadline()).unwrap();
            assert!(!ptt.inner.radio.lock().unwrap().transport.tx());
            assert!(ptt.key(old, deadline()).is_err());
            ptt.release(deadline()).unwrap();
        }
    }

    #[test]
    fn tcp_simulator_exercises_the_full_framed_transport() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            simulator::serve_tcp(stream).unwrap();
        });
        let transport = TcpTransport::connect(address, Duration::from_secs(1)).unwrap();
        let mut radio = Ic7760::new(transport, ADDRESS);
        let sub = ReceiverId(SUB.into());
        radio.set_frequency_for(&sub, 7_101_500).unwrap();
        assert_eq!(radio.frequency(&sub).unwrap(), 7_101_500);
        drop(radio);
        server.join().unwrap();
    }
}
