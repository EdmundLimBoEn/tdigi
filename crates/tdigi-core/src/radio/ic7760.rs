//! IC-7760 CI-V control. Command formats are from Icom's CI-V guide,
//! pp. 2–5, 14–16 and 22–25:
//! <https://www.icomeurope.com/wp-content/uploads/2025/01/IC-7760_ENG_CI-V_0.pdf>.
use crate::{
    Result,
    civ::{self, Event, ExpectedReply, Frame, Parsed, Parser, Session},
    radio::interfaces::{
        DataMode, MeterControl, Meters, PowerSetting, PttControl, PttControllerId, PttKind,
        PttPermit, PttProvider, ReceiverControl, ReceiverId, ReceiverState, RigControl, RigState,
        allocate_ptt_controller_id,
    },
};
use std::{
    collections::VecDeque,
    io::{Read, Write},
    net::TcpStream,
    sync::{
        Arc, Mutex, MutexGuard, TryLockError,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

#[cfg(any(feature = "audio-input", test))]
const CONTROL_ERROR: &str = "Radio control failed. Check the CI-V port and address.";
#[cfg(any(feature = "audio-input", test))]
const FREQUENCY_CHANGED: &str = "Radio frequency changed. Select the receiver again.";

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
    /// `path` is the OS port for controller USB virtual port A or B.
    /// USB B must be configured for CI-V if virtual port B is selected.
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

/// Live AF is labelled only while the receiver still reports its initial dial.
#[cfg(feature = "audio-input")]
pub struct RadioAudioSource {
    audio: crate::radio::audio::AudioDecodeSource,
    radio: SharedRadio<SerialTransport>,
    receiver: ReceiverId,
    frequency_hz: u64,
    next_check: Instant,
    ptt_kind: PttKind,
}

#[cfg(feature = "audio-input")]
impl RadioAudioSource {
    pub fn new(
        audio: crate::radio::audio::AudioDecodeSource,
        radio: SharedRadio<SerialTransport>,
        receiver: ReceiverId,
        frequency_hz: u64,
        ptt_kind: PttKind,
    ) -> Self {
        Self {
            audio,
            radio,
            receiver,
            frequency_hz,
            next_check: Instant::now() + Duration::from_secs(1),
            ptt_kind,
        }
    }
}

#[cfg(feature = "audio-input")]
impl crate::source::IqSource for RadioAudioSource {
    fn info(&self) -> crate::source::SourceInfo {
        self.audio.info()
    }
    fn is_live(&self) -> bool {
        true
    }
    fn is_audio(&self) -> bool {
        true
    }
    fn ptt_provider(&self) -> Option<Arc<dyn PttProvider>> {
        Some(Arc::new(Ic7760PttProvider {
            radio: self.radio.clone(),
            kind: self.ptt_kind,
            expected_dial: Some(self.frequency_hz),
        }))
    }
    fn centre_provenance(&self) -> crate::radio::CentreProvenance {
        crate::radio::CentreProvenance::Verified
    }
    fn read_block(&mut self, cancel: &crate::Cancel) -> Result<Option<crate::source::IqBlock>> {
        if cancel.is_cancelled() {
            return Ok(None);
        }
        if Instant::now() >= self.next_check {
            if self
                .radio
                .with_radio(|radio| radio.frequency(&self.receiver))
                .map_err(|_| CONTROL_ERROR)?
                != self.frequency_hz
            {
                return Err(FREQUENCY_CHANGED.into());
            }
            self.next_check = Instant::now() + Duration::from_secs(1);
        }
        self.audio.read_block(cancel)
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

/// Enable dual watch when needed and verify each configured dial before capture.
#[cfg(any(feature = "audio-input", test))]
pub(crate) fn prepare_audio_receivers<T: Transport>(
    radio: &mut Ic7760<T>,
    mappings: &[(ReceiverId, usize, i64)],
) -> Result<()> {
    if mappings.len() == 2 {
        radio.set_dual_watch(true).map_err(|_| CONTROL_ERROR)?;
        if !radio.dual_watch().map_err(|_| CONTROL_ERROR)? {
            return Err("Dual Watch failed. Check both receivers.".into());
        }
    }
    for (receiver, _, freq_hz) in mappings {
        let observed = radio.frequency(receiver).map_err(|_| CONTROL_ERROR)?;
        if i64::try_from(observed).ok() != Some(*freq_hz) {
            return Err(FREQUENCY_CHANGED.into());
        }
    }
    Ok(())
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

    /// Read unsolicited CI-V traffic while no command is in flight.
    pub fn poll_broadcast(&mut self, deadline: Instant) -> Result<Option<Frame>> {
        if let Some(frame) = self.broadcasts.pop_front() {
            return Ok(Some(frame));
        }
        while Instant::now() < deadline {
            let Some(byte) = self.transport.read_byte(deadline)? else {
                continue;
            };
            match self.parser.push(byte) {
                Some(Parsed::Frame(frame)) => return Ok(Some(frame)),
                Some(Parsed::Collision) => {
                    return Err("CI-V collision; reconnect before another command".into());
                }
                None => {}
            }
        }
        Ok(None)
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
        self.read_before(command, Instant::now() + Duration::from_secs(2))
    }

    fn read_before(&mut self, command: &[u8], deadline: Instant) -> Result<Vec<u8>> {
        let frame = self.exchange(command, ExpectedReply::Data(command.to_vec()), deadline)?;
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

    fn tx_dial_matches(&mut self, expected: u64, deadline: Instant) -> Result<bool> {
        // Outside split, Main transmits even when Sub is selected.
        let dial = civ::encode_frequency(expected)?;
        if self.read_before(&[0x0f], deadline)? != [0]
            || self.read_before(&[0x03], deadline)? != dial
            || self.read_before(&[0x25, 0x00], deadline)? != dial
        {
            return Ok(false);
        }
        // RIT shares the offset with ΔTX. Only ΔTX moves the transmit frequency.
        match self.read_before(&[0x21, 0x02], deadline)?.as_slice() {
            [0] => Ok(true),
            [1] => {
                let offset = self.read_before(&[0x21, 0x00], deadline)?;
                Ok(matches!(offset.as_slice(), [0, 0, 0 | 1]))
            }
            _ => Ok(false),
        }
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
            data_mode: Some(match bytes[1] {
                0 => DataMode::Off,
                1 => DataMode::Data1,
                2 => DataMode::Data2,
                3 => DataMode::Data3,
                _ => unreachable!(),
            }),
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

    pub fn dual_watch(&mut self) -> Result<bool> {
        match self.read(&[0x07, 0xc2])?.as_slice() {
            [0] => Ok(false),
            [1] => Ok(true),
            _ => Err("invalid IC-7760 dual-watch status".into()),
        }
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

/// Shares one serial connection between receiver control and a single PTT owner.
pub struct SharedRadio<T: Transport> {
    radio: Arc<Mutex<Ic7760<T>>>,
    ptt_claimed: Arc<AtomicBool>,
}

impl<T: Transport> Clone for SharedRadio<T> {
    fn clone(&self) -> Self {
        Self {
            radio: self.radio.clone(),
            ptt_claimed: self.ptt_claimed.clone(),
        }
    }
}

impl<T: Transport> SharedRadio<T> {
    pub fn new(radio: Ic7760<T>) -> Self {
        Self {
            radio: Arc::new(Mutex::new(radio)),
            ptt_claimed: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn with_radio<R>(&self, operation: impl FnOnce(&mut Ic7760<T>) -> Result<R>) -> Result<R> {
        let mut radio = self.radio.lock().map_err(|_| "CI-V control unavailable")?;
        operation(&mut radio)
    }
}

struct PttInner<T: PttTransport> {
    shared: SharedRadio<T>,
    id: PttControllerId,
    generation: AtomicU64,
    known_released: AtomicBool,
    kind: PttKind,
    expected_dial: Option<u64>,
}

/// A transmit handle is constructed only after the caller explicitly enables TX.
pub struct PttHandle<T: PttTransport> {
    inner: Arc<PttInner<T>>,
}

pub struct Ic7760PttProvider<T: PttTransport> {
    radio: SharedRadio<T>,
    kind: PttKind,
    expected_dial: Option<u64>,
}

impl<T: PttTransport> Ic7760PttProvider<T> {
    pub fn new(radio: SharedRadio<T>, kind: PttKind) -> Self {
        Self {
            radio,
            kind,
            expected_dial: None,
        }
    }
}

impl<T: PttTransport + 'static> PttProvider for Ic7760PttProvider<T> {
    fn acquire(&self) -> Result<Arc<dyn PttControl>> {
        Ok(Arc::new(PttHandle::enable_shared_at_dial(
            self.radio.clone(),
            self.kind,
            self.expected_dial,
        )?))
    }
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
        Self::enable_shared(SharedRadio::new(radio), kind)
    }

    pub fn enable_shared(shared: SharedRadio<T>, kind: PttKind) -> Result<Self> {
        Self::enable_shared_at_dial(shared, kind, None)
    }

    fn enable_shared_at_dial(
        shared: SharedRadio<T>,
        kind: PttKind,
        expected_dial: Option<u64>,
    ) -> Result<Self> {
        if !matches!(kind, PttKind::Cat | PttKind::SerialRts | PttKind::SerialDtr) {
            return Err("unsupported IC-7760 PTT method".into());
        }
        if shared
            .ptt_claimed
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return Err("PTT controller already open".into());
        }
        let result = shared.with_radio(|radio| {
            if radio.tx_active()? {
                return Err("radio already reports TX".into());
            }
            radio.configure_civ_timeout(1)?;
            if radio.read(&[0x1a, 0x05, 0x00, 0x56])?.as_slice() != [1] {
                return Err("CI-V TX timeout was not confirmed".into());
            }
            allocate_ptt_controller_id()
        });
        let id = match result {
            Ok(id) => id,
            Err(error) => {
                shared.ptt_claimed.store(false, Ordering::Release);
                return Err(error);
            }
        };
        Ok(Self {
            inner: Arc::new(PttInner {
                shared,
                id,
                generation: AtomicU64::new(0),
                known_released: AtomicBool::new(true),
                kind,
                expected_dial,
            }),
        })
    }

    fn lock_before(&self, deadline: Instant) -> Result<MutexGuard<'_, Ic7760<T>>> {
        loop {
            if Instant::now() >= deadline {
                return Err("PTT deadline elapsed; physical state unknown".into());
            }
            match self.inner.shared.radio.try_lock() {
                Ok(radio) => return Ok(radio),
                Err(TryLockError::Poisoned(_)) => {
                    return Err("PTT control failed; physical state unknown".into());
                }
                Err(TryLockError::WouldBlock) => std::thread::sleep(Duration::from_millis(1)),
            }
        }
    }
}

impl<T: PttTransport> Drop for PttInner<T> {
    fn drop(&mut self) {
        let known_released = self.known_released.load(Ordering::Acquire);
        if !known_released && let Ok(mut radio) = self.shared.radio.try_lock() {
            match self.kind {
                PttKind::Cat => {
                    let frame = Frame {
                        to: radio.address,
                        from: civ::DEFAULT_CONTROLLER,
                        body: vec![0x1c, 0x00, 0x00],
                    };
                    if let Ok(bytes) = frame.encode() {
                        let _ = radio
                            .transport
                            .write_frame(&bytes, Instant::now() + Duration::from_millis(100));
                    }
                }
                kind => {
                    let _ = radio.transport.set_line(kind, false);
                }
            }
        }
        if known_released {
            self.shared.ptt_claimed.store(false, Ordering::Release);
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
        if let Some(expected) = self.inner.expected_dial
            && !radio.tx_dial_matches(expected, deadline)?
        {
            return Err(crate::transmit::text::BAND_UNAVAILABLE.into());
        }
        // Three minutes is the shortest documented CI-V timeout. It does not
        // apply to USB SEND, so RTS/DTR still needs an independent timeout.
        radio.set_before(&[0x1a, 0x05, 0x00, 0x56, 0x01], deadline)?;
        if permit.generation != self.inner.generation.load(Ordering::SeqCst) {
            return Err("PTT permit invalidated".into());
        }
        self.inner.known_released.store(false, Ordering::Release);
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
        self.inner.known_released.store(true, Ordering::Release);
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
            match state.data_mode.ok_or("data mode required")? {
                DataMode::Off => 0,
                DataMode::Data1 => 1,
                DataMode::Data2 => 2,
                DataMode::Data3 => 3,
            },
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
            ptt: Some(self.tx_active()?),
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
}

#[cfg(test)]
mod tests {
    use super::*;
    use simulator::Simulator;

    fn guarded_ptt(
        peer: Simulator,
        kind: PttKind,
    ) -> (SharedRadio<Simulator>, PttHandle<Simulator>) {
        let shared = SharedRadio::new(Ic7760::new(peer, ADDRESS));
        let ptt = PttHandle::enable_shared_at_dial(shared.clone(), kind, Some(14_074_000)).unwrap();
        (shared, ptt)
    }

    #[test]
    fn guarded_ptt_rejects_split_or_changed_dial() {
        let (shared, ptt) = guarded_ptt(Simulator::default(), PttKind::Cat);
        shared.with_radio(|radio| radio.set_split(true)).unwrap();
        assert!(
            ptt.key(
                ptt.prepare_key().unwrap(),
                Instant::now() + Duration::from_secs(1)
            )
            .is_err()
        );
        assert!(!shared.with_radio(|radio| radio.tx_active()).unwrap());
        shared
            .with_radio(|radio| {
                radio.set_split(false)?;
                radio.set_frequency(14_075_000)
            })
            .unwrap();
        assert!(
            ptt.key(
                ptt.prepare_key().unwrap(),
                Instant::now() + Duration::from_secs(1)
            )
            .is_err()
        );
        assert!(!shared.with_radio(|radio| radio.tx_active()).unwrap());
    }

    #[test]
    fn guarded_ptt_requires_both_dials_when_sub_is_selected() {
        let (shared, ptt) = guarded_ptt(Simulator::default(), PttKind::Cat);
        let deadline = || Instant::now() + Duration::from_secs(1);
        let key = || ptt.key(ptt.prepare_key().unwrap(), deadline());
        let sub = ReceiverId(SUB.into());
        shared
            .with_radio(|radio| radio.select_receiver(&sub))
            .unwrap();
        assert!(key().is_err());
        assert!(!shared.radio.lock().unwrap().transport.tx());

        shared
            .with_radio(|radio| radio.set_frequency_for(&sub, 14_074_000))
            .unwrap();
        key().unwrap();
        assert!(shared.radio.lock().unwrap().transport.tx());

        // A Main dial change must allow OFF and block the next ON.
        shared
            .with_radio(|radio| radio.set_frequency_for(&ReceiverId(MAIN.into()), 14_074_001))
            .unwrap();
        ptt.release(deadline()).unwrap();
        assert!(!shared.radio.lock().unwrap().transport.tx());
        assert_eq!(
            key().unwrap_err().to_string(),
            crate::transmit::text::BAND_UNAVAILABLE
        );
        assert!(!shared.radio.lock().unwrap().transport.tx());
    }

    #[test]
    fn guarded_ptt_rechecks_delta_tx_and_allows_rit_only() {
        let deadline = || Instant::now() + Duration::from_secs(1);
        for kind in [PttKind::Cat, PttKind::SerialRts, PttKind::SerialDtr] {
            let (shared, ptt) = guarded_ptt(Simulator::default(), kind);
            for (delta_tx, offset, allowed) in [
                (0, [1, 0, 0], true),
                (1, [1, 0, 0], false),
                (1, [0, 0, 0], true),
                (1, [0, 1, 1], false),
                (1, [0, 0, 1], true),
            ] {
                let permit = ptt.prepare_key().unwrap();
                {
                    let mut radio = shared.radio.lock().unwrap();
                    let data = &mut radio.transport.read_data;
                    data.insert(vec![0x21, 0x01], vec![1]);
                    data.insert(vec![0x21, 0x02], vec![delta_tx]);
                    data.insert(vec![0x21, 0x00], offset.to_vec());
                }
                let result = ptt.key(permit, deadline());
                assert_eq!(
                    result.is_ok(),
                    allowed,
                    "{kind:?} ΔTX={delta_tx} {offset:?}"
                );
                assert_eq!(shared.radio.lock().unwrap().transport.tx(), allowed);
                ptt.release(deadline()).unwrap();
                assert!(!shared.radio.lock().unwrap().transport.tx());
            }
        }
    }

    #[test]
    fn guarded_ptt_rejects_malformed_main_and_delta_tx_replies() {
        for (command, payload) in [
            ([0x25, 0x00], &[][..]),
            ([0x25, 0x00], &[0x0a, 0x40, 0x07, 0x14, 0]),
            ([0x25, 0x00], &[0, 0x40, 0x07, 0x14, 0, 0]),
            ([0x21, 0x02], &[]),
            ([0x21, 0x02], &[2]),
            ([0x21, 0x02], &[0, 0]),
            ([0x21, 0x00], &[]),
            ([0x21, 0x00], &[0, 0]),
            ([0x21, 0x00], &[0, 0, 2]),
            ([0x21, 0x00], &[0, 0, 0, 0]),
            ([0x21, 0x00], &[0, 0x0a, 1]),
        ] {
            let mut peer = Simulator::default();
            peer.read_data.insert(vec![0x21, 0x02], vec![1]);
            peer.read_data.insert(vec![0x21, 0x00], vec![0, 0, 0]);
            peer.read_data.insert(command.to_vec(), payload.to_vec());
            let (shared, ptt) = guarded_ptt(peer, PttKind::Cat);
            let deadline = Instant::now() + Duration::from_secs(1);
            assert_eq!(
                ptt.key(ptt.prepare_key().unwrap(), deadline)
                    .unwrap_err()
                    .to_string(),
                crate::transmit::text::BAND_UNAVAILABLE,
                "{command:?} {payload:?}"
            );
            assert!(!shared.radio.lock().unwrap().transport.tx());
        }
    }

    #[test]
    fn dual_audio_preparation_enables_dual_watch_and_verifies_both_dials() {
        let mut radio = Ic7760::new(Simulator::default(), ADDRESS);
        let mappings = [
            (ReceiverId(MAIN.into()), 0, 14_074_000),
            (ReceiverId(SUB.into()), 1, 7_074_000),
        ];
        prepare_audio_receivers(&mut radio, &mappings).unwrap();
        assert!(radio.dual_watch().unwrap());
        let bad = [
            (ReceiverId(MAIN.into()), 0, 14_074_000),
            (ReceiverId(SUB.into()), 1, 7_075_000),
        ];
        assert_eq!(
            prepare_audio_receivers(&mut radio, &bad)
                .unwrap_err()
                .to_string(),
            "Radio frequency changed. Select the receiver again."
        );
    }

    #[test]
    fn frequency_mode_and_power_round_trip_on_two_receivers() {
        let mut radio = Ic7760::new(Simulator::default(), ADDRESS);
        let main = ReceiverId(MAIN.into());
        let sub = ReceiverId(SUB.into());
        assert!(!radio.dual_watch().unwrap());
        radio.set_dual_watch(true).unwrap();
        assert!(radio.dual_watch().unwrap());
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
                data_mode: Some(DataMode::Data1)
            }
        );
        assert_eq!(
            radio.read_mode(&sub).unwrap(),
            ReceiverState {
                frequency_hz: 7_074_000,
                mode: "CW".into(),
                filter: Some(3),
                data_mode: Some(DataMode::Off)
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
                let radio = ptt.inner.shared.radio.lock().unwrap();
                assert!(radio.transport.tx());
                assert_eq!(radio.transport.timeout_setting(), 1);
            }
            ptt.release(deadline()).unwrap();
            assert!(!ptt.inner.shared.radio.lock().unwrap().transport.tx());
            assert!(ptt.key(old, deadline()).is_err());
            ptt.release(deadline()).unwrap();
        }
    }

    #[test]
    fn shared_radio_has_one_ptt_controller_and_keeps_receiver_control() {
        let shared = SharedRadio::new(Ic7760::new(Simulator::default(), ADDRESS));
        let ptt = PttHandle::enable_shared(shared.clone(), PttKind::Cat).unwrap();
        assert!(PttHandle::enable_shared(shared.clone(), PttKind::Cat).is_err());
        assert_eq!(
            shared
                .with_radio(|radio| radio.frequency(&ReceiverId(SUB.into())))
                .unwrap(),
            7_074_000
        );
        let deadline = Instant::now() + Duration::from_secs(1);
        ptt.key(ptt.prepare_key().unwrap(), deadline).unwrap();
        ptt.release(deadline).unwrap();
        drop(ptt);
        assert!(PttHandle::enable_shared(shared, PttKind::Cat).is_ok());
    }

    #[test]
    fn adversarial_permit_sequences_never_rekey_after_release() {
        let shared = SharedRadio::new(Ic7760::new(Simulator::default(), ADDRESS));
        let ptt = PttHandle::enable_shared(shared.clone(), PttKind::Cat).unwrap();
        let mut permits = vec![(ptt.prepare_key().unwrap(), 0u64)];
        let mut generation = 0u64;
        let mut transmitting = false;
        let mut seed = 0x7b39_1e57u32;
        for _ in 0..256 {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            let deadline = Instant::now() + Duration::from_secs(1);
            match seed % 3 {
                0 => permits.push((ptt.prepare_key().unwrap(), generation)),
                1 => {
                    let (permit, issued) = permits[seed as usize % permits.len()];
                    let result = ptt.key(permit, deadline);
                    assert_eq!(result.is_ok(), issued == generation);
                    if issued == generation {
                        transmitting = true;
                    }
                }
                _ => {
                    ptt.release(deadline).unwrap();
                    generation += 1;
                    transmitting = false;
                }
            }
            assert_eq!(
                shared.with_radio(|radio| radio.tx_active()).unwrap(),
                transmitting
            );
        }
        ptt.release(Instant::now() + Duration::from_secs(1))
            .unwrap();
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

    #[cfg(unix)]
    #[test]
    fn pseudo_terminal_exercises_serial_framing() {
        use serialport::SerialPort;
        let (mut master, mut slave) = serialport::TTYPort::pair().unwrap();
        slave.set_exclusive(false).unwrap();
        let path = slave.name().unwrap();
        let (finished, wait) = std::sync::mpsc::channel();
        let server = std::thread::spawn(move || {
            let mut sim = Simulator::default();
            let mut bytes = [0; 128];
            let count = master.read(&mut bytes).unwrap();
            sim.write_frame(&bytes[..count], Instant::now()).unwrap();
            let mut output = Vec::new();
            while let Some(byte) = sim.read_byte(Instant::now()).unwrap() {
                output.push(byte);
            }
            master.write_all(&output).unwrap();
            wait.recv_timeout(Duration::from_secs(2)).unwrap();
        });
        let mut radio = Ic7760::new(SerialTransport::open_pty(&path, 19_200).unwrap(), ADDRESS);
        assert_eq!(radio.frequency(&ReceiverId(SUB.into())).unwrap(), 7_074_000);
        finished.send(()).unwrap();
        server.join().unwrap();
    }

    #[test]
    fn lost_transport_reports_unknown_ptt_release() {
        use std::sync::atomic::AtomicBool;
        struct Disconnecting {
            inner: Simulator,
            lost: Arc<AtomicBool>,
        }
        impl Transport for Disconnecting {
            fn write_frame(&mut self, bytes: &[u8], deadline: Instant) -> Result<()> {
                if self.lost.load(Ordering::SeqCst) {
                    return Err("disconnected".into());
                }
                self.inner.write_frame(bytes, deadline)
            }
            fn read_byte(&mut self, deadline: Instant) -> Result<Option<u8>> {
                self.inner.read_byte(deadline)
            }
        }
        impl PttTransport for Disconnecting {
            fn set_line(&mut self, kind: PttKind, enabled: bool) -> Result<()> {
                self.inner.set_line(kind, enabled)
            }
        }
        let lost = Arc::new(AtomicBool::new(false));
        let transport = Disconnecting {
            inner: Simulator::default(),
            lost: lost.clone(),
        };
        let shared = SharedRadio::new(Ic7760::new(transport, ADDRESS));
        let ptt = PttHandle::enable_shared(shared.clone(), PttKind::Cat).unwrap();
        let deadline = || Instant::now() + Duration::from_secs(1);
        ptt.key(ptt.prepare_key().unwrap(), deadline()).unwrap();
        lost.store(true, Ordering::SeqCst);
        assert!(
            ptt.release(deadline())
                .unwrap_err()
                .to_string()
                .contains("unknown")
        );
        drop(ptt);
        assert!(PttHandle::enable_shared(shared, PttKind::Cat).is_err());
    }

    #[test]
    fn release_invalidates_a_key_blocked_during_preparation() {
        check_release_during_key(None, &[0x1a, 0x05, 0x00, 0x56, 0x01]);
    }

    #[test]
    fn guarded_ptt_honors_release_during_delta_tx_read() {
        check_release_during_key(Some(14_074_000), &[0x21, 0x02]);
    }

    fn check_release_during_key(expected_dial: Option<u64>, command: &'static [u8]) {
        use std::sync::{atomic::AtomicBool, mpsc};
        struct Blocked {
            inner: Simulator,
            block: Arc<AtomicBool>,
            command: &'static [u8],
            entered: mpsc::Sender<Instant>,
            resume: mpsc::Receiver<()>,
        }
        impl Transport for Blocked {
            fn write_frame(&mut self, bytes: &[u8], deadline: Instant) -> Result<()> {
                if self.block.load(Ordering::SeqCst) && &bytes[4..bytes.len() - 1] == self.command {
                    self.entered.send(deadline)?;
                    self.resume.recv_timeout(Duration::from_secs(1))?;
                }
                self.inner.write_frame(bytes, deadline)
            }
            fn read_byte(&mut self, deadline: Instant) -> Result<Option<u8>> {
                self.inner.read_byte(deadline)
            }
        }
        impl PttTransport for Blocked {
            fn set_line(&mut self, kind: PttKind, enabled: bool) -> Result<()> {
                self.inner.set_line(kind, enabled)
            }
        }
        let (entered_tx, entered_rx) = mpsc::channel();
        let (resume_tx, resume_rx) = mpsc::channel();
        let block = Arc::new(AtomicBool::new(false));
        let transport = Blocked {
            inner: Simulator::default(),
            block: block.clone(),
            command,
            entered: entered_tx,
            resume: resume_rx,
        };
        let shared = SharedRadio::new(Ic7760::new(transport, ADDRESS));
        let ptt = PttHandle::enable_shared_at_dial(shared, PttKind::Cat, expected_dial).unwrap();
        let permit = ptt.prepare_key().unwrap();
        block.store(true, Ordering::SeqCst);
        let worker_ptt = ptt.clone();
        let deadline = Instant::now() + Duration::from_secs(1);
        let worker = std::thread::spawn(move || worker_ptt.key(permit, deadline));
        assert_eq!(
            entered_rx.recv_timeout(Duration::from_secs(1)).unwrap(),
            deadline
        );
        assert!(
            ptt.release(Instant::now() + Duration::from_millis(20))
                .is_err()
        );
        block.store(false, Ordering::SeqCst);
        resume_tx.send(()).unwrap();
        assert_eq!(
            worker.join().unwrap().unwrap_err().to_string(),
            "PTT permit invalidated"
        );
        assert!(!ptt.inner.shared.radio.lock().unwrap().transport.inner.tx());
    }
}
