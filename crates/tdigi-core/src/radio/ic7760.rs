//! IC-7760 CI-V control. Command formats are from Icom's CI-V guide,
//! pp. 2–5, 14–16 and 22–25:
//! <https://www.icomeurope.com/wp-content/uploads/2025/01/IC-7760_ENG_CI-V_0.pdf>.
use crate::{
    Cancel, Result,
    civ::{self, ExpectedReply, Frame},
    radio::icom::{Bus, decode_level, encode_level},
    radio::interfaces::{
        DataMode, MeterControl, Meters, PowerSetting, PttControl, PttControllerId, PttKind,
        PttPermit, PttProvider, ReceiverControl, ReceiverId, ReceiverState, RigControl, RigState,
        allocate_ptt_controller_id,
    },
};
use std::{
    sync::{
        Arc, Mutex, MutexGuard, TryLockError,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

#[cfg(any(feature = "audio-input", test))]
use super::icom::CONTROL_ERROR;
#[cfg(any(feature = "audio-input", test))]
const FREQUENCY_CHANGED: &str = "Radio frequency changed. Select the receiver again.";
#[cfg(any(feature = "audio-input", test))]
const USB_REQUIRED: &str =
    "IC-7760 audio requires USB mode. Select USB on the receiver and start again.";

pub use super::icom::{SerialTransport, TcpTransport, Transport, valid_address};

pub mod scope;
pub mod simulator;

pub const ADDRESS: u8 = 0xb2;
pub const MAIN: &str = "main";
pub const SUB: &str = "sub";
const PTT_OFF: [u8; 3] = [0x1c, 0x00, 0x00];

pub trait PttTransport: Transport {
    fn set_line(&mut self, kind: PttKind, enabled: bool) -> Result<()>;
}

impl PttTransport for TcpTransport {
    fn set_line(&mut self, _: PttKind, _: bool) -> Result<()> {
        Err("TCP CI-V transport does not control serial PTT lines".into())
    }
}

/// Live AF needs upper sideband and the original dial on its mapped receiver.
#[cfg(feature = "audio-input")]
pub struct RadioAudioSource {
    audio: crate::radio::audio::AudioDecodeSource,
    radio: SharedRadio<SerialTransport>,
    receiver: ReceiverId,
    frequency_hz: u64,
    next_check: Option<Instant>,
    ptt_kind: PttKind,
    pub(super) scope: Option<scope::AudioScope>,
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
            next_check: None,
            ptt_kind,
            scope: None,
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
    fn capture_losses(&self) -> Vec<crate::CaptureLoss> {
        self.audio.capture_losses()
    }
    fn radio_scope(&self) -> Option<scope::ScopeDisplay> {
        self.scope.as_ref().map(|s| s.display.clone())
    }
    fn tracks_dial(&self) -> bool {
        self.scope.is_some()
    }
    fn poll_dial(&mut self) -> Result<Option<crate::radio::RetuneOutcome>> {
        let Some(scope) = self.scope.as_mut() else {
            return Ok(None);
        };
        let Some(hz) = scope.poll(&self.receiver, self.frequency_hz)? else {
            return Ok(None);
        };
        self.frequency_hz = hz;
        self.next_check = None;
        Ok(Some(self.audio.follow_verified_dial(hz as i64)))
    }
    fn ptt_provider(&self) -> Option<Arc<dyn PttProvider>> {
        if self.scope.is_some() {
            return None;
        }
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
        read_verified_audio(
            &mut self.next_check,
            cancel,
            || self.audio.read_block(cancel),
            || verify_live_receiver(&self.radio, &self.receiver, self.frequency_hz, cancel),
            Instant::now,
        )
    }
}

#[cfg(any(feature = "audio-input", test))]
fn read_verified_audio(
    next_check: &mut Option<Instant>,
    cancel: &crate::Cancel,
    read: impl FnOnce() -> Result<Option<crate::source::IqBlock>>,
    verify: impl Fn() -> Result<()>,
    now: impl Fn() -> Instant,
) -> Result<Option<crate::source::IqBlock>> {
    let check = |next: &mut Option<Instant>| -> Result<bool> {
        // A slow dial reply must not extend the lifetime of the earlier mode reading.
        let started = now();
        if next.is_some_and(|due| started < due) {
            return Ok(true);
        }
        match verify() {
            Err(error) if error.is::<crate::Cancelled>() => return Ok(false),
            result => result?,
        }
        *next = Some(started + Duration::from_secs(1));
        Ok(true)
    };

    // Setup verified the radio before opening the audio device. Verify again
    // with the first block in hand, and when a read crosses the next deadline.
    if cancel.is_cancelled() || (next_check.is_some() && !check(next_check)?) {
        return Ok(None);
    }
    let block = read()?;
    if cancel.is_cancelled() || (block.is_some() && !check(next_check)?) {
        return Ok(None);
    }
    Ok(block)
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

pub struct Ic7760<T: Transport> {
    bus: Bus<T>,
}

#[cfg(any(feature = "audio-input", test))]
fn verify_audio_receiver(state: &ReceiverState, frequency_hz: u64) -> Result<()> {
    if state.frequency_hz != frequency_hz {
        return Err(crate::source::CaptureInvalidated::new(FREQUENCY_CHANGED).into());
    }
    // AF detections are placed above the dial by their positive audio frequency.
    if state.mode != "USB" {
        return Err(crate::source::CaptureInvalidated::new(USB_REQUIRED).into());
    }
    Ok(())
}

#[cfg(any(feature = "audio-input", test))]
fn verify_live_receiver<T: Transport>(
    radio: &SharedRadio<T>,
    receiver: &ReceiverId,
    frequency_hz: u64,
    cancel: &crate::Cancel,
) -> Result<()> {
    let check = || -> Result<()> {
        if cancel.is_cancelled() {
            Err(crate::Cancelled.into())
        } else {
            Ok(())
        }
    };
    let state = radio.with_radio(|radio| radio.read_mode_checked(receiver, check));
    check()?;
    verify_audio_receiver(
        &state.map_err(|_| crate::source::CaptureInvalidated::new(CONTROL_ERROR))?,
        frequency_hz,
    )
}

/// Enable dual watch when needed and verify each dial and sideband before capture.
#[cfg(feature = "audio-input")]
pub(super) fn open_audio_radio(
    port: String,
    baud: u32,
    address: u8,
    mappings: &mut [(ReceiverId, usize, i64)],
    radio_scope: bool,
    cancel: &crate::Cancel,
) -> Result<Ic7760<SerialTransport>> {
    use super::audio_input::Startup;
    use std::{sync::mpsc, thread};

    // Serial open can block inside the driver. Keep the existing per-command
    // CI-V deadlines separate from the subsequent audio device deadline.
    let startup = Startup::new(cancel, None);
    startup.check()?;
    let worker_startup = startup.clone();
    let stop = cancel.clone();
    let mut requested = mappings.to_vec();
    let open = move || -> Result<_> {
        let opening = worker_startup
            .reserve_serial(&port)
            .map_err(|_| CONTROL_ERROR)?;
        worker_startup.check()?;
        let serial = SerialTransport::open_port_with_lines(&port, baud, !radio_scope)
            .map_err(|_| CONTROL_ERROR)?;
        let mut radio = Ic7760::new(serial, address);
        // Scope clicks can leave the VFO on a different dial across sessions.
        if radio_scope && !stop.is_cancelled() {
            requested[0].2 = radio.frequency(&requested[0].0)? as i64;
        }
        let result = prepare_audio_receivers(&mut radio, &requested, &stop);
        // A retry that was already waiting cannot assume a timed-out
        // transaction is now safe to repeat.
        if !radio.bus.is_ready() {
            opening.fail_waiters();
        }
        result?;
        Ok((radio, opening, requested))
    };
    let (tx, rx) = mpsc::sync_channel(1);
    thread::Builder::new()
        .name("receiver-radio-control".into())
        .spawn(move || {
            let _ = tx.send(open());
        })
        .map_err(|_| CONTROL_ERROR)?;
    // On cancellation, drop the serial handle before releasing its reservation.
    startup.wait(rx).map(|(radio, _, requested)| {
        mappings.clone_from_slice(&requested);
        radio
    })
}

/// Check Stop between commands. A CI-V reply has no transaction number,
/// so let the worker consume the current reply before releasing the port.
#[cfg(any(feature = "audio-input", test))]
fn prepare_audio_receivers<T: Transport>(
    radio: &mut Ic7760<T>,
    mappings: &[(ReceiverId, usize, i64)],
    cancel: &crate::Cancel,
) -> Result<()> {
    let check = || -> Result<()> {
        if cancel.is_cancelled() {
            Err(crate::Cancelled.into())
        } else {
            Ok(())
        }
    };
    let control_error = |error: crate::Error| -> crate::Error {
        if error.is::<crate::Cancelled>() {
            error
        } else {
            CONTROL_ERROR.into()
        }
    };
    if mappings.len() == 2 {
        check()?;
        radio
            .set_dual_watch_if(true, check)
            .map_err(control_error)?;
        check()?;
        if !radio.dual_watch_if(check).map_err(control_error)? {
            return Err("Dual Watch failed. Check both receivers.".into());
        }
    }
    for (receiver, _, freq_hz) in mappings {
        check()?;
        let state = radio
            .read_mode_checked(receiver, check)
            .map_err(control_error)?;
        verify_audio_receiver(
            &state,
            u64::try_from(*freq_hz).map_err(|_| FREQUENCY_CHANGED)?,
        )?;
    }
    check()
}

impl<T: Transport> Ic7760<T> {
    pub fn new(transport: T, address: u8) -> Self {
        Self {
            bus: Bus::new(transport, address),
        }
    }

    pub fn next_broadcast(&mut self) -> Option<Frame> {
        self.bus.next_broadcast()
    }

    /// Return queued traffic immediately. If a new frame finishes at or after
    /// the deadline, keep it for the next poll and return `None`.
    pub fn poll_broadcast(&mut self, deadline: Instant) -> Result<Option<Frame>> {
        self.bus.poll_broadcast(deadline)
    }

    // A shared radio can be replaced while a handle exists. The last-resort write
    // bypasses Session::begin, so validate the current address here too.
    fn best_effort_off(&mut self, deadline: Instant) {
        if !valid_address(self.bus.address) {
            return;
        }
        // A clean rejection leaves the bus usable. Consume OFF's own reply
        // even though an ACK alone cannot verify release.
        let mut attempted = false;
        let _ = self
            .bus
            .exchange_if(&PTT_OFF, ExpectedReply::Ack, deadline, || {
                attempted = true;
                Ok(())
            });
        if attempted {
            return;
        }

        // An invalid session or failed idle drain must still allow one OFF
        // attempt. Its untracked reply makes further exchanges unsafe.
        self.bus.invalidate();
        let frame = Frame {
            to: self.bus.address,
            from: civ::DEFAULT_CONTROLLER,
            body: PTT_OFF.to_vec(),
        };
        if let Ok(bytes) = frame.encode() {
            let _ = self.bus.transport.write_frame(&bytes, deadline);
        }
    }

    fn tx_dial_matches(&mut self, expected: u64, deadline: Instant) -> Result<bool> {
        use crate::transmit::text::BAND_UNAVAILABLE;
        let flag = |bytes: &[u8]| -> Result<bool> {
            match bytes {
                [0] => Ok(false),
                [1] => Ok(true),
                _ => Err(BAND_UNAVAILABLE.into()),
            }
        };
        let dial_matches = |bytes: &[u8]| -> Result<bool> {
            decode_frequency(bytes)
                .map(|hz| hz == expected)
                .map_err(|_| BAND_UNAVAILABLE.into())
        };
        // Outside split, Main transmits even when Sub is selected.
        if self.bus.read_checked_before(&[0x0f], deadline, flag)?
            || !self
                .bus
                .read_checked_before(&[0x03], deadline, dial_matches)?
            || !self
                .bus
                .read_checked_before(&[0x25, 0x00], deadline, dial_matches)?
        {
            return Ok(false);
        }
        // RIT shares the offset with ΔTX. Only ΔTX moves the transmit frequency.
        if !self
            .bus
            .read_checked_before(&[0x21, 0x02], deadline, flag)?
        {
            return Ok(true);
        }
        self.bus
            .read_checked_before(&[0x21, 0x00], deadline, |bytes| match bytes {
                [lo, hi, 0 | 1] if bytes[..2].iter().all(|b| b >> 4 <= 9 && b & 0xf <= 9) => {
                    Ok(*lo == 0 && *hi == 0)
                }
                _ => Err(BAND_UNAVAILABLE.into()),
            })
    }

    fn tx_active_before(&mut self, deadline: Instant) -> Result<bool> {
        self.bus
            .read_checked_before(&[0x1c, 0x00], deadline, decode_tx_active)
    }

    pub fn frequency(&mut self, receiver: &ReceiverId) -> Result<u64> {
        self.frequency_before(receiver, Instant::now() + Duration::from_secs(2), || Ok(()))
    }

    fn frequency_before(
        &mut self,
        receiver: &ReceiverId,
        deadline: Instant,
        before_send: impl FnOnce() -> Result<()>,
    ) -> Result<u64> {
        self.bus.read_checked_if(
            &[0x25, receiver_byte(receiver)?],
            deadline,
            before_send,
            decode_frequency,
        )
    }

    pub fn set_frequency_for(&mut self, receiver: &ReceiverId, hz: u64) -> Result<()> {
        let mut cmd = vec![0x25, receiver_byte(receiver)?];
        cmd.extend(civ::encode_frequency(receive_frequency(hz)?)?);
        self.bus.set(&cmd)
    }

    pub fn read_mode(&mut self, receiver: &ReceiverId) -> Result<ReceiverState> {
        self.read_mode_checked(receiver, || Ok(()))
    }

    fn read_mode_checked(
        &mut self,
        receiver: &ReceiverId,
        check: impl Fn() -> Result<()>,
    ) -> Result<ReceiverState> {
        check()?;
        let deadline = Instant::now() + Duration::from_secs(2);
        let (mode, data, filter) = self.bus.read_checked_if(
            &[0x26, receiver_byte(receiver)?],
            deadline,
            &check,
            |bytes| {
                let &[mode, data, filter @ 1..=3] = bytes else {
                    return Err("invalid IC-7760 mode response".into());
                };
                let data = match data {
                    0 => DataMode::Off,
                    1 => DataMode::Data1,
                    2 => DataMode::Data2,
                    3 => DataMode::Data3,
                    _ => return Err("invalid IC-7760 mode response".into()),
                };
                Ok((mode_name(mode)?, data, filter))
            },
        )?;
        // Finish each reply before honoring Stop. The bus checks again after
        // draining idle input, just before it sends the next command.
        check()?;
        Ok(ReceiverState {
            frequency_hz: self.frequency_before(receiver, deadline, check)?,
            mode: mode.into(),
            data_mode: Some(data),
            filter: Some(filter),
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
        self.bus.set(&[
            0x26,
            receiver_byte(receiver)?,
            mode_code(mode)?,
            data,
            filter,
        ])
    }

    pub fn set_dual_watch(&mut self, enabled: bool) -> Result<()> {
        self.set_dual_watch_if(enabled, || Ok(()))
    }

    fn set_dual_watch_if(
        &mut self,
        enabled: bool,
        before_send: impl FnOnce() -> Result<()>,
    ) -> Result<()> {
        self.bus
            .set_if(&[0x07, if enabled { 0xc1 } else { 0xc0 }], before_send)
    }

    pub fn dual_watch(&mut self) -> Result<bool> {
        self.dual_watch_if(|| Ok(()))
    }

    fn dual_watch_if(&mut self, before_send: impl FnOnce() -> Result<()>) -> Result<bool> {
        self.bus.read_checked_if(
            &[0x07, 0xc2],
            Instant::now() + Duration::from_secs(2),
            before_send,
            |bytes| match bytes {
                [0] => Ok(false),
                [1] => Ok(true),
                _ => Err("invalid IC-7760 dual-watch status".into()),
            },
        )
    }

    pub fn select_receiver(&mut self, receiver: &ReceiverId) -> Result<()> {
        self.bus.set(&[0x07, 0xd0 + receiver_byte(receiver)?])
    }

    pub fn power(&mut self) -> Result<u8> {
        let value = self.bus.read_checked(&[0x14, 0x0a], decode_level)?;
        u8::try_from(value).map_err(|_| "invalid RF power level".into())
    }

    pub fn set_power_raw(&mut self, value: u8) -> Result<()> {
        let bcd = encode_level(value);
        self.bus.set(&[0x14, 0x0a, bcd[0], bcd[1]])
    }

    pub fn tx_active(&mut self) -> Result<bool> {
        self.bus.read_checked(&[0x1c, 0x00], decode_tx_active)
    }

    /// This timeout applies to CI-V-initiated TX, not USB SEND on RTS/DTR.
    pub fn configure_civ_timeout(&mut self, setting: u8) -> Result<()> {
        if !(1..=5).contains(&setting) {
            return Err("CI-V TX timeout must be enabled".into());
        }
        self.bus.set(&[0x1a, 0x05, 0x00, 0x56, setting])
    }

    pub fn scope_output(&mut self, enabled: bool) -> Result<()> {
        self.bus.set(&[0x27, 0x10, u8::from(enabled)])?;
        self.bus.set(&[0x27, 0x11, u8::from(enabled)])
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
            let timeout =
                radio
                    .bus
                    .read_checked(&[0x1a, 0x05, 0x00, 0x56], |bytes| match bytes {
                        &[value @ 0..=5] => Ok(value),
                        _ => Err("CI-V TX timeout was not confirmed".into()),
                    })?;
            if timeout != 1 {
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

    fn key_after_timer(
        &self,
        radio: &mut Ic7760<T>,
        permit: PttPermit,
        deadline: Instant,
        cancel: &Cancel,
    ) -> Result<()> {
        // Stop or capture loss can occur while the bus is draining input.
        let before_key = || -> Result<()> {
            if cancel.is_cancelled()
                || permit.generation != self.inner.generation.load(Ordering::SeqCst)
            {
                return Err("PTT permit invalidated".into());
            }
            // RTS and DTR have no deadline argument.
            if Instant::now() >= deadline {
                return Err("PTT deadline elapsed; physical state unknown".into());
            }
            self.inner.known_released.store(false, Ordering::Release);
            Ok(())
        };
        match self.inner.kind {
            PttKind::Cat => {
                radio.bus.exchange_if(
                    &[0x1c, 0x00, 0x01],
                    ExpectedReply::Ack,
                    deadline,
                    before_key,
                )?;
            }
            kind => {
                before_key()?;
                radio.bus.transport.set_line(kind, true)?;
            }
        }
        if Instant::now() >= deadline {
            return Err("PTT deadline elapsed; physical state unknown".into());
        }
        Ok(())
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
                    radio.best_effort_off(Instant::now() + Duration::from_millis(100));
                }
                kind => {
                    let _ = radio.bus.transport.set_line(kind, false);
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
        self.key_with_cancel(permit, deadline, &Cancel::new())
    }

    fn key_with_cancel(&self, permit: PttPermit, deadline: Instant, cancel: &Cancel) -> Result<()> {
        let mut radio = self.lock_before(deadline)?;
        if cancel.is_cancelled()
            || permit.controller_id != self.inner.id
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
        radio
            .bus
            .set_before(&[0x1a, 0x05, 0x00, 0x56, 0x01], deadline)?;
        self.key_after_timer(&mut radio, permit, deadline, cancel)
    }

    fn release(&self, deadline: Instant) -> Result<()> {
        self.inner.generation.fetch_add(1, Ordering::SeqCst);
        let mut radio = self.lock_before(deadline)?;
        match self.inner.kind {
            PttKind::Cat => {
                if radio.bus.set_before(&PTT_OFF, deadline).is_err() {
                    radio.best_effort_off(deadline);
                    return Err("PTT release unverified; physical state unknown".into());
                }
            }
            kind => radio.bus.transport.set_line(kind, false)?,
        }
        if radio.tx_active_before(deadline)? {
            return Err("radio still reports TX after PTT release".into());
        }
        self.inner.known_released.store(true, Ordering::Release);
        Ok(())
    }
}

fn receive_frequency(hz: u64) -> Result<u64> {
    if !(30_000..=60_000_000).contains(&hz) {
        return Err("The IC-7760 receive frequency must be between 30 kHz and 60 MHz.".into());
    }
    Ok(hz)
}

fn decode_frequency(bytes: &[u8]) -> Result<u64> {
    receive_frequency(civ::decode_frequency(bytes)?)
}

fn decode_split(bytes: &[u8]) -> Result<bool> {
    match bytes {
        [0] => Ok(false),
        [1] => Ok(true),
        _ => Err("invalid split setting".into()),
    }
}

fn decode_tx_active(bytes: &[u8]) -> Result<bool> {
    match bytes {
        [0] => Ok(false),
        [1] => Ok(true),
        _ => Err("invalid IC-7760 transmit status".into()),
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
        let signal = self
            .bus
            .read_checked(&[0x29, receiver_byte(receiver)?, 0x15, 0x02], decode_level)?;
        let power = self.bus.read_checked(&[0x15, 0x11], decode_level)?;
        let swr = self.bus.read_checked(&[0x15, 0x12], decode_level)?;
        let alc = self.bus.read_checked(&[0x15, 0x13], decode_level)?;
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
        let selected = self.bus.read_checked(&[0x07, 0xd2], |bytes| match bytes {
            [0] => Ok(MAIN),
            [1] => Ok(SUB),
            _ => Err("invalid selected receiver".into()),
        })?;
        let state = self.read_mode(&ReceiverId(selected.into()))?;
        let split = self.bus.read_checked(&[0x0f], decode_split)?;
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
        cmd.extend(civ::encode_frequency(receive_frequency(hz)?)?);
        self.bus.set(&cmd)
    }
    fn set_mode(&mut self, mode: &str) -> Result<()> {
        self.bus.set(&[0x06, mode_code(mode)?])
    }
    fn set_split(&mut self, enabled: bool) -> Result<()> {
        self.bus.set(&[0x0f, u8::from(enabled)])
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

    #[cfg(feature = "audio-input")]
    #[test]
    fn audio_startup_stop_during_dual_watch_prevents_further_commands() {
        struct StopOnWrite(Simulator, crate::Cancel);

        impl Transport for StopOnWrite {
            fn idle_clock(start: Instant) -> impl FnMut() -> Instant {
                Simulator::idle_clock(start)
            }

            fn write_frame(&mut self, bytes: &[u8], deadline: Instant) -> Result<()> {
                assert!(!self.1.is_cancelled(), "sent a command after Stop");
                self.0.write_frame(bytes, deadline)?;
                self.1.cancel();
                Ok(())
            }

            fn read_byte(&mut self, deadline: Instant) -> Result<Option<u8>> {
                self.0.read_byte(deadline)
            }
        }

        let cancel = crate::Cancel::new();
        let transport = StopOnWrite(Simulator::default(), cancel.clone());
        let mappings = [
            (ReceiverId(MAIN.into()), 0, 14_074_000),
            (ReceiverId(SUB.into()), 1, 7_074_000),
        ];
        let mut radio = Ic7760::new(transport, ADDRESS);
        let error = prepare_audio_receivers(&mut radio, &mappings, &cancel).unwrap_err();
        assert!(error.is::<crate::Cancelled>(), "{error}");
        // No echo or OK may be left for the next session to consume.
        assert_eq!(radio.bus.transport.read_byte(Instant::now()).unwrap(), None);
    }

    #[cfg(feature = "audio-input")]
    #[test]
    fn audio_startup_token_does_not_interfere_with_later_ptt_release() {
        let cancel = crate::Cancel::new();
        let mappings = [(ReceiverId(MAIN.into()), 0, 14_074_000)];
        let mut simulator = Simulator::default();
        simulator.queue_broadcast(&[0x00, 0x00, 0x40, 0x07, 0x14, 0x00]);
        let mut radio = Ic7760::new(simulator, ADDRESS);
        prepare_audio_receivers(&mut radio, &mappings, &cancel).unwrap();
        assert_eq!(
            radio.next_broadcast().unwrap().body,
            [0x00, 0x00, 0x40, 0x07, 0x14, 0x00]
        );
        let shared = SharedRadio::new(radio);
        let ptt = PttHandle::enable_shared(shared.clone(), PttKind::Cat).unwrap();
        let deadline = || Instant::now() + Duration::from_secs(1);
        ptt.key(ptt.prepare_key().unwrap(), deadline()).unwrap();
        assert!(shared.with_radio(|r| r.tx_active()).unwrap());
        cancel.cancel();
        ptt.release(deadline()).unwrap();
        assert!(!shared.with_radio(|r| r.tx_active()).unwrap());
    }

    #[cfg(feature = "audio-input")]
    #[test]
    fn audio_startup_stop_during_idle_drain_prevents_each_command() {
        struct StopOnProbe {
            simulator: Simulator,
            cancel: crate::Cancel,
            writes: usize,
            stop_at: usize,
        }

        impl Transport for StopOnProbe {
            fn idle_clock(start: Instant) -> impl FnMut() -> Instant {
                Simulator::idle_clock(start)
            }

            fn buffered_bytes(&self) -> Result<usize> {
                if self.writes == self.stop_at {
                    self.cancel.cancel();
                }
                self.simulator.buffered_bytes()
            }

            fn write_frame(&mut self, bytes: &[u8], deadline: Instant) -> Result<()> {
                self.writes += 1;
                self.simulator.write_frame(bytes, deadline)
            }

            fn read_byte(&mut self, deadline: Instant) -> Result<Option<u8>> {
                self.simulator.read_byte(deadline)
            }
        }

        let mappings = [
            (ReceiverId(MAIN.into()), 0, 14_074_000),
            (ReceiverId(SUB.into()), 1, 7_074_000),
        ];
        for stop_at in 0..6 {
            let cancel = crate::Cancel::new();
            let transport = StopOnProbe {
                simulator: Simulator::default(),
                cancel: cancel.clone(),
                writes: 0,
                stop_at,
            };
            let mut radio = Ic7760::new(transport, ADDRESS);
            let error = prepare_audio_receivers(&mut radio, &mappings, &cancel).unwrap_err();
            assert!(error.is::<crate::Cancelled>(), "{error}");
            assert_eq!(radio.bus.transport.writes, stop_at);
            assert!(radio.bus.is_ready());
        }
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
        assert!(!shared.radio.lock().unwrap().bus.transport.tx());

        shared
            .with_radio(|radio| radio.set_frequency_for(&sub, 14_074_000))
            .unwrap();
        key().unwrap();
        assert!(shared.radio.lock().unwrap().bus.transport.tx());

        // A Main dial change must allow OFF and block the next ON.
        shared
            .with_radio(|radio| radio.set_frequency_for(&ReceiverId(MAIN.into()), 14_074_001))
            .unwrap();
        ptt.release(deadline()).unwrap();
        assert!(!shared.radio.lock().unwrap().bus.transport.tx());
        assert_eq!(
            key().unwrap_err().to_string(),
            crate::transmit::text::BAND_UNAVAILABLE
        );
        assert!(!shared.radio.lock().unwrap().bus.transport.tx());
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
                    let data = &mut radio.bus.transport.read_data;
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
                assert_eq!(shared.radio.lock().unwrap().bus.transport.tx(), allowed);
                ptt.release(deadline()).unwrap();
                assert!(!shared.radio.lock().unwrap().bus.transport.tx());
            }
        }
    }

    #[test]
    fn guarded_ptt_rejects_malformed_main_and_delta_tx_replies() {
        for (command, payload) in [
            (&[0x0f][..], &[][..]),
            (&[0x0f], &[0, 0]),
            (&[0x03], &[0; 4]),
            (&[0x03], &[0x0a, 0x40, 7, 0x14, 0]),
            (&[0x25, 0x00], &[]),
            (&[0x25, 0x00], &[0x0a, 0x40, 0x07, 0x14, 0]),
            (&[0x25, 0x00], &[0, 0x40, 0x07, 0x14, 0, 0]),
            (&[0x21, 0x02], &[]),
            (&[0x21, 0x02], &[2]),
            (&[0x21, 0x02], &[0, 0]),
            (&[0x21, 0x00], &[]),
            (&[0x21, 0x00], &[0, 0]),
            (&[0x21, 0x00], &[0, 0, 2]),
            (&[0x21, 0x00], &[0, 0, 0, 0]),
            (&[0x21, 0x00], &[0, 0x0a, 1]),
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
            assert!(!shared.radio.lock().unwrap().bus.transport.tx());

            // Even a plausible answer next time could be the late original reply.
            shared.radio.lock().unwrap().bus.transport.read_data.clear();
            assert!(ptt.key(ptt.prepare_key().unwrap(), deadline).is_err());
            assert!(!shared.radio.lock().unwrap().bus.transport.tx());
            assert!(ptt.release(deadline).is_err());
        }
    }

    #[test]
    fn dual_audio_preparation_enables_dual_watch_and_verifies_both_dials() {
        let mut radio = Ic7760::new(Simulator::default(), ADDRESS);
        let mappings = [
            (ReceiverId(MAIN.into()), 0, 14_074_000),
            (ReceiverId(SUB.into()), 1, 7_074_000),
        ];
        prepare_audio_receivers(&mut radio, &mappings, &crate::Cancel::new()).unwrap();
        assert!(radio.dual_watch().unwrap());
        let bad = [
            (ReceiverId(MAIN.into()), 0, 14_074_000),
            (ReceiverId(SUB.into()), 1, 7_075_000),
        ];
        assert_eq!(
            prepare_audio_receivers(&mut radio, &bad, &crate::Cancel::new())
                .unwrap_err()
                .to_string(),
            "Radio frequency changed. Select the receiver again."
        );
    }

    #[test]
    fn live_audio_rechecks_the_first_block_and_slow_reads_before_publication() {
        use crate::source::IqBlock;
        use std::cell::Cell;

        for (name, dial) in [(MAIN, 14_074_000), (SUB, 7_074_000)] {
            let id = ReceiverId(name.into());
            let radio = SharedRadio::new(Ic7760::new(Simulator::default(), ADDRESS));
            let cancel = crate::Cancel::new();
            let verify = || verify_live_receiver(&radio, &id, dial, &cancel);
            let start = Instant::now();
            let clock = Cell::new(start);
            let block = |index| {
                Ok(Some(IqBlock {
                    first_index: index,
                    samples: vec![num_complex::Complex32::new(0.5, 0.0)],
                }))
            };
            let mut next = None;
            verify().unwrap();
            radio
                .with_radio(|r| r.set_mode_for(&id, "LSB", 0, 1))
                .unwrap();
            let err = read_verified_audio(&mut next, &cancel, || block(0), verify, || clock.get())
                .unwrap_err();
            assert!(err.is::<crate::source::CaptureInvalidated>());
            assert_eq!(err.to_string(), USB_REQUIRED);

            radio
                .with_radio(|r| r.set_mode_for(&id, "USB", 1, 2))
                .unwrap();
            let first =
                read_verified_audio(&mut next, &cancel, || block(0), verify, || clock.get())
                    .unwrap()
                    .unwrap();
            assert_eq!(first.first_index, 0);
            clock.set(start + Duration::from_millis(999));
            let fast = read_verified_audio(
                &mut next,
                &cancel,
                || block(1),
                || panic!("rechecked before the one-second interval"),
                || clock.get(),
            )
            .unwrap()
            .unwrap();
            assert_eq!(fast.first_index, 1);
            let err = read_verified_audio(
                &mut next,
                &cancel,
                || {
                    radio.with_radio(|r| r.set_frequency_for(&id, dial + 1))?;
                    clock.set(start + Duration::from_secs(1));
                    block(2)
                },
                verify,
                || clock.get(),
            )
            .unwrap_err();
            assert!(err.is::<crate::source::CaptureInvalidated>());
            assert_eq!(err.to_string(), FREQUENCY_CHANGED);
            let err = read_verified_audio(
                &mut next,
                &cancel,
                || panic!("read after a known dial change"),
                verify,
                || clock.get(),
            )
            .unwrap_err();
            assert!(err.is::<crate::source::CaptureInvalidated>());
            assert_eq!(err.to_string(), FREQUENCY_CHANGED);
        }
    }

    #[test]
    fn slow_dial_reply_does_not_extend_the_mode_check_for_queued_audio() {
        use crate::source::IqBlock;
        use std::cell::Cell;

        for (name, dial) in [(MAIN, 14_074_000), (SUB, 7_074_000)] {
            let id = ReceiverId(name.into());
            let radio = SharedRadio::new(Ic7760::new(Simulator::default(), ADDRESS));
            let cancel = crate::Cancel::new();
            let start = Instant::now();
            let clock = Cell::new(start);
            let mut next = None;
            let block = |first_index| {
                Ok(Some(IqBlock {
                    first_index,
                    samples: vec![num_complex::Complex32::new(0.25, 0.0)],
                }))
            };
            let verify = || verify_live_receiver(&radio, &id, dial, &cancel);
            let first = read_verified_audio(
                &mut next,
                &cancel,
                || block(0),
                || {
                    verify()?;
                    // The radio answered USB, then changed while the dial reply was in flight.
                    radio.with_radio(|r| r.set_mode_for(&id, "LSB", 0, 1))?;
                    clock.set(start + Duration::from_millis(1_150));
                    Ok(())
                },
                || clock.get(),
            )
            .unwrap()
            .unwrap();
            assert_eq!(first.first_index, 0);
            let err = read_verified_audio(&mut next, &cancel, || block(1), verify, || clock.get())
                .unwrap_err();
            assert!(err.is::<crate::source::CaptureInvalidated>());
            assert_eq!(err.to_string(), USB_REQUIRED);
        }
    }

    #[test]
    fn live_audio_stop_eof_and_input_fault_do_not_start_another_exchange() {
        let cancel = crate::Cancel::new();
        let mut next = None;
        let verify = || panic!("checked a block that cannot be published");
        assert!(
            read_verified_audio(&mut next, &cancel, || Ok(None), verify, Instant::now)
                .unwrap()
                .is_none()
        );
        let err = read_verified_audio(
            &mut next,
            &cancel,
            || Err("audio fault".into()),
            verify,
            Instant::now,
        )
        .unwrap_err();
        assert_eq!(err.to_string(), "audio fault");
        let block = read_verified_audio(
            &mut next,
            &cancel,
            || {
                cancel.cancel();
                Ok(Some(crate::source::IqBlock {
                    first_index: 0,
                    samples: vec![num_complex::Complex32::new(0.5, 0.0)],
                }))
            },
            verify,
            Instant::now,
        )
        .unwrap();
        assert!(block.is_none());
    }

    #[test]
    fn audio_requires_upper_sideband_on_each_selected_receiver() {
        let mut radio = Ic7760::new(Simulator::default(), ADDRESS);
        let receivers = [
            (ReceiverId(MAIN.into()), 0, 14_074_000),
            (ReceiverId(SUB.into()), 1, 7_074_000),
        ];
        for (index, (id, _, dial)) in receivers.iter().enumerate() {
            for mode in [
                "LSB", "AM", "CW", "CW-R", "RTTY", "RTTY-R", "FM", "PSK", "PSK-R",
            ] {
                radio.set_mode_for(id, mode, 0, 2).unwrap();
                let other = &receivers[1 - index];
                prepare_audio_receivers(
                    &mut radio,
                    std::slice::from_ref(other),
                    &crate::Cancel::new(),
                )
                .unwrap();
                let error = prepare_audio_receivers(&mut radio, &receivers, &crate::Cancel::new())
                    .unwrap_err();
                assert!(error.to_string().contains("USB"), "{mode}: {error}");
                let state = radio.read_mode(id).unwrap();
                assert_eq!(state.frequency_hz, *dial as u64);
                assert_eq!(state.mode, mode, "capture must not switch modes");
            }
            for data in 0..=3 {
                for filter in 1..=3 {
                    radio.set_mode_for(id, "USB", data, filter).unwrap();
                    prepare_audio_receivers(&mut radio, &receivers, &crate::Cancel::new()).unwrap();
                }
            }
        }
    }

    #[derive(Default)]
    struct AudioPeer {
        radio: Simulator,
        cancel: crate::Cancel,
        stop_on_write: Option<u8>,
        stop_on_probe: Option<usize>,
        sent: Vec<(u8, Instant)>,
        close_on_read: Option<u8>,
        malformed: Option<Vec<u8>>,
        prefix: std::collections::VecDeque<u8>,
    }

    impl Transport for AudioPeer {
        fn idle_clock(start: Instant) -> impl FnMut() -> Instant {
            crate::radio::icom::simulated_idle_clock(start)
        }

        fn buffered_bytes(&self) -> Result<usize> {
            if self.stop_on_probe == Some(self.sent.len()) {
                self.cancel.cancel();
            }
            self.radio.buffered_bytes()
        }

        fn write_frame(&mut self, bytes: &[u8], deadline: Instant) -> Result<()> {
            let command = bytes[4];
            self.sent.push((command, deadline));
            if let Some(body) = self.malformed.take_if(|body| body[0] == command) {
                self.prefix.extend(
                    Frame {
                        to: civ::DEFAULT_CONTROLLER,
                        from: ADDRESS,
                        body,
                    }
                    .encode()?,
                );
            }
            self.radio.write_frame(bytes, deadline)?;
            if self.stop_on_write == Some(command) {
                self.cancel.cancel();
            }
            Ok(())
        }

        fn read_byte(&mut self, deadline: Instant) -> Result<Option<u8>> {
            if let Some(command) = self.close_on_read
                && self.sent.last().is_some_and(|&(last, _)| last == command)
            {
                return Err(std::io::Error::from(std::io::ErrorKind::UnexpectedEof).into());
            }
            match self.prefix.pop_front() {
                Some(byte) => Ok(Some(byte)),
                None => self.radio.read_byte(deadline),
            }
        }
    }

    #[test]
    fn stop_during_live_verification_drains_only_the_current_reply() {
        for (stop_on_write, stop_on_probe, expected) in [
            (None, None, &[][..]),
            (None, Some(0), &[]),
            (Some(0x26), None, &[0x26]),
            (None, Some(1), &[0x26]),
            (Some(0x25), None, &[0x26, 0x25]),
        ] {
            let cancel = crate::Cancel::new();
            let peer = AudioPeer {
                cancel: cancel.clone(),
                stop_on_write,
                stop_on_probe,
                ..AudioPeer::default()
            };
            let radio = SharedRadio::new(Ic7760::new(peer, ADDRESS));
            if stop_on_write.is_none() && stop_on_probe.is_none() {
                cancel.cancel();
            }
            // A stale dial must not replace Stop with a frequency error.
            let error = verify_live_receiver(
                &radio,
                &ReceiverId(MAIN.into()),
                14_075_000,
                &cancel.child(),
            )
            .unwrap_err();
            assert!(error.is::<crate::Cancelled>());
            radio
                .with_radio(|rig| {
                    let peer = &mut rig.bus.transport;
                    assert!(
                        peer.sent
                            .iter()
                            .map(|&(cmd, _)| cmd)
                            .eq(expected.iter().copied())
                    );
                    if let [(_, mode), (_, dial)] = peer.sent.as_slice() {
                        assert_eq!(mode, dial);
                    }
                    assert_eq!(peer.read_byte(Instant::now())?, None);
                    assert_eq!(rig.frequency(&ReceiverId(SUB.into()))?, 7_074_000);
                    Ok(())
                })
                .unwrap();
        }
    }

    #[test]
    fn stop_takes_precedence_if_the_peer_closes_during_live_verification() {
        for command in [0x26, 0x25] {
            for stopping in [false, true] {
                let peer = AudioPeer {
                    stop_on_write: stopping.then_some(command),
                    close_on_read: Some(command),
                    ..AudioPeer::default()
                };
                let cancel = peer.cancel.child();
                let radio = SharedRadio::new(Ic7760::new(peer, ADDRESS));
                let receiver = ReceiverId(MAIN.into());
                let due = Instant::now();
                let mut next = Some(due);
                let result = read_verified_audio(
                    &mut next,
                    &cancel,
                    || panic!("read audio without a working control link"),
                    || verify_live_receiver(&radio, &receiver, 14_074_000, &cancel),
                    || due,
                );
                assert_eq!(next, Some(due));
                if stopping {
                    assert!(result.unwrap().is_none());
                } else {
                    let error = result.unwrap_err();
                    assert!(error.is::<crate::source::CaptureInvalidated>());
                    assert_eq!(error.to_string(), CONTROL_ERROR);
                }
            }
        }
    }

    #[test]
    fn malformed_audio_reply_blocks_reuse_of_the_late_valid_reply() {
        for body in [
            vec![0x26, 0, 1, 0],
            vec![0x26, 0, 1, 4, 1],
            vec![0x26, 0, 1, 1, 0],
            vec![0x26, 0, 0x55, 1, 1],
            vec![0x25, 0, 0x0a, 0x40, 0x07, 0x14, 0],
        ] {
            let expected_queries = if body[0] == 0x26 { 1 } else { 2 };
            let peer = AudioPeer {
                malformed: Some(body),
                ..AudioPeer::default()
            };
            let mut radio = Ic7760::new(peer, ADDRESS);
            let mappings = [(ReceiverId(MAIN.into()), 0, 14_074_000)];
            for _ in 0..2 {
                let error = prepare_audio_receivers(&mut radio, &mappings, &crate::Cancel::new())
                    .unwrap_err();
                assert_eq!(error.to_string(), CONTROL_ERROR);
                assert_eq!(radio.bus.transport.sent.len(), expected_queries);
            }
        }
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
        assert!(radio.bus.set(&[0x77, 0xff]).is_err());
        assert_eq!(
            radio.frequency(&ReceiverId(MAIN.into())).unwrap(),
            14_074_000
        );
    }

    #[derive(Default)]
    struct OffPeer {
        simulator: Simulator,
        off_writes: usize,
        reject_first_off: bool,
        partial_off: Option<usize>,
        fail_probe: bool,
    }

    impl Transport for OffPeer {
        fn idle_clock(start: Instant) -> impl FnMut() -> Instant {
            crate::radio::icom::simulated_idle_clock(start)
        }

        fn buffered_bytes(&self) -> Result<usize> {
            if self.fail_probe {
                return Err(std::io::Error::from(std::io::ErrorKind::BrokenPipe).into());
            }
            // Replies arrive on the next blocking read, after any idle probe.
            Ok(0)
        }

        fn write_frame(&mut self, bytes: &[u8], deadline: Instant) -> Result<()> {
            let reject = match &bytes[4..bytes.len() - 1] {
                [0x1c, 0, 0] => {
                    self.off_writes += 1;
                    if self.partial_off == Some(self.off_writes) {
                        self.simulator.write_frame(&bytes[..5], deadline)?;
                        return Err("simulated partial write".into());
                    }
                    self.reject_first_off && self.off_writes == 1
                }
                [0x06, _] => true,
                _ => false,
            };
            if reject {
                // An unknown command makes the simulator send a real NG.
                let mut unknown = bytes.to_vec();
                unknown[4] = 0x77;
                return self.simulator.write_frame(&unknown, deadline);
            }
            self.simulator.write_frame(bytes, deadline)
        }

        fn read_byte(&mut self, deadline: Instant) -> Result<Option<u8>> {
            self.simulator.read_byte(deadline)
        }
    }

    impl PttTransport for OffPeer {
        fn set_line(&mut self, _: PttKind, _: bool) -> Result<()> {
            panic!("unexpected serial PTT")
        }
    }

    fn key_simulator(peer: OffPeer) -> (SharedRadio<OffPeer>, PttHandle<OffPeer>) {
        let shared = SharedRadio::new(Ic7760::new(peer, ADDRESS));
        let ptt = PttHandle::enable_shared(shared.clone(), PttKind::Cat).unwrap();
        ptt.key(
            ptt.prepare_key().unwrap(),
            Instant::now() + Duration::from_secs(1),
        )
        .unwrap();
        assert!(shared.radio.lock().unwrap().bus.transport.simulator.tx());
        (shared, ptt)
    }

    fn check_mode_rejection(shared: &SharedRadio<OffPeer>, off_writes: usize) {
        let mut radio = shared.radio.lock().unwrap();
        assert_eq!(radio.bus.transport.off_writes, off_writes);
        assert_eq!(radio.bus.transport.simulator.buffered_bytes().unwrap(), 0);
        assert_eq!(
            radio.set_mode("CW").unwrap_err().to_string(),
            "CI-V command rejected"
        );
        radio.set_split(false).unwrap();
    }

    #[test]
    fn rejected_off_fallback_cannot_acknowledge_a_mode_change() {
        let (shared, ptt) = key_simulator(OffPeer {
            reject_first_off: true,
            ..Default::default()
        });
        let old = ptt.prepare_key().unwrap();
        let deadline = || Instant::now() + Duration::from_secs(1);
        assert_eq!(
            ptt.release(deadline()).unwrap_err().to_string(),
            "PTT release unverified; physical state unknown"
        );
        assert_ne!(old, ptt.prepare_key().unwrap());
        assert!(!ptt.inner.known_released.load(Ordering::Acquire));
        assert!(!shared.radio.lock().unwrap().bus.transport.simulator.tx());
        check_mode_rejection(&shared, 2);
        ptt.release(deadline()).unwrap();
        drop(ptt);
        assert!(PttHandle::enable_shared(shared, PttKind::Cat).is_ok());
    }

    #[test]
    fn drop_off_replies_do_not_leak_into_later_commands() {
        for reject_first_off in [false, true] {
            let (shared, ptt) = key_simulator(OffPeer {
                reject_first_off,
                ..Default::default()
            });
            drop(ptt);
            assert_eq!(
                shared.radio.lock().unwrap().bus.transport.simulator.tx(),
                reject_first_off
            );
            assert!(PttHandle::enable_shared(shared.clone(), PttKind::Cat).is_err());
            check_mode_rejection(&shared, 1);
        }
    }

    #[test]
    fn partial_off_write_blocks_further_exchanges_but_still_attempts_off() {
        for partial in [1, 2] {
            let (shared, ptt) = key_simulator(OffPeer {
                reject_first_off: true,
                partial_off: Some(partial),
                ..Default::default()
            });
            let deadline = Instant::now() + Duration::from_secs(1);
            assert!(ptt.release(deadline).is_err());
            assert_eq!(shared.radio.lock().unwrap().bus.transport.off_writes, 2);
            assert!(
                shared
                    .with_radio(|radio| radio.poll_broadcast(Instant::now()))
                    .is_err()
            );
            assert_eq!(
                shared
                    .with_radio(|radio| radio.set_mode("CW"))
                    .unwrap_err()
                    .to_string(),
                "CI-V session busy or requires resynchronization"
            );
            drop(ptt);
            assert_eq!(shared.radio.lock().unwrap().bus.transport.off_writes, 3);
        }
    }

    #[test]
    fn failed_idle_drain_still_attempts_off_and_blocks_untracked_replies() {
        for dropping in [false, true] {
            let (shared, ptt) = key_simulator(OffPeer::default());
            shared.radio.lock().unwrap().bus.transport.fail_probe = true;
            if dropping {
                drop(ptt);
            } else {
                assert!(
                    ptt.release(Instant::now() + Duration::from_secs(1))
                        .is_err()
                );
            }
            let mut radio = shared.radio.lock().unwrap();
            radio.bus.transport.fail_probe = false;
            assert_eq!(radio.bus.transport.off_writes, 1);
            assert!(!radio.bus.transport.simulator.tx());
            assert!(radio.poll_broadcast(Instant::now()).is_err());
            assert!(radio.set_mode("CW").is_err());
        }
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
                assert!(radio.bus.transport.tx());
                assert_eq!(radio.bus.transport.timeout_setting(), 1);
            }
            ptt.release(deadline()).unwrap();
            assert!(!ptt.inner.shared.radio.lock().unwrap().bus.transport.tx());
            assert!(ptt.key(old, deadline()).is_err());
            ptt.release(deadline()).unwrap();
        }
    }

    #[test]
    fn expired_deadline_after_timer_cannot_assert_usb_send() {
        for kind in [PttKind::SerialRts, PttKind::SerialDtr] {
            let radio = Ic7760::new(Simulator::default(), ADDRESS);
            let ptt = PttHandle::enable(radio, kind).unwrap();
            let permit = ptt.prepare_key().unwrap();
            let mut radio = ptt.inner.shared.radio.lock().unwrap();
            assert!(
                ptt.key_after_timer(&mut radio, permit, Instant::now(), &Cancel::new())
                    .is_err()
            );
            assert!(
                !radio.bus.transport.tx(),
                "{kind:?} asserted after deadline"
            );
            assert!(ptt.inner.known_released.load(Ordering::Acquire));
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
        use std::io::{Read, Write};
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
    fn invalid_addresses_never_send_commands_but_serial_release_still_runs() {
        #[derive(Default)]
        struct Port {
            sim: Simulator,
            block_frames: bool,
        }
        impl Transport for Port {
            fn idle_clock(start: Instant) -> impl FnMut() -> Instant {
                crate::radio::icom::simulated_idle_clock(start)
            }
            fn buffered_bytes(&self) -> Result<usize> {
                assert!(!self.block_frames, "probed input using an invalid address");
                self.sim.buffered_bytes()
            }
            fn write_frame(&mut self, bytes: &[u8], deadline: Instant) -> Result<()> {
                assert!(!self.block_frames, "invalid CI-V write {bytes:x?}");
                self.sim.write_frame(bytes, deadline)
            }
            fn read_byte(&mut self, deadline: Instant) -> Result<Option<u8>> {
                assert!(!self.block_frames, "read using an invalid address");
                self.sim.read_byte(deadline)
            }
        }
        impl PttTransport for Port {
            fn set_line(&mut self, kind: PttKind, enabled: bool) -> Result<()> {
                assert!(!self.block_frames || !enabled);
                self.sim.set_line(kind, enabled)
            }
        }

        let deadline = || Instant::now() + Duration::from_secs(1);
        let main = ReceiverId(MAIN.into());
        for address in [0, 0xe0, 0xfc, 0xfd, 0xfe, 0xff] {
            let mut radio = Ic7760::new(
                Port {
                    block_frames: true,
                    ..Default::default()
                },
                address,
            );
            assert!(radio.frequency(&main).is_err());
            assert!(radio.set_frequency_for(&main, 14_074_000).is_err());
            assert!(radio.poll_broadcast(deadline()).is_err());
            assert!(PttHandle::enable(radio, PttKind::Cat).is_err());

            for kind in [PttKind::Cat, PttKind::SerialRts, PttKind::SerialDtr] {
                let shared = SharedRadio::new(Ic7760::new(Port::default(), ADDRESS));
                let ptt = PttHandle::enable_shared(shared.clone(), kind).unwrap();
                ptt.key(ptt.prepare_key().unwrap(), deadline()).unwrap();
                shared
                    .with_radio(|radio| {
                        let mut port = std::mem::take(&mut radio.bus.transport);
                        assert!(port.sim.tx());
                        port.block_frames = true;
                        *radio = Ic7760::new(port, address);
                        Ok(())
                    })
                    .unwrap();
                assert!(ptt.key(ptt.prepare_key().unwrap(), deadline()).is_err());
                assert!(ptt.release(deadline()).is_err());
                assert!(!ptt.inner.known_released.load(Ordering::Acquire));
                drop(ptt);
                let active = shared.with_radio(|r| Ok(r.bus.transport.sim.tx())).unwrap();
                assert_eq!(active, kind == PttKind::Cat);
                assert!(PttHandle::enable_shared(shared, kind).is_err());
            }
        }
    }

    #[test]
    fn lost_transport_reports_unknown_ptt_release() {
        use std::sync::atomic::AtomicBool;
        struct Disconnecting {
            inner: Simulator,
            lost: Arc<AtomicBool>,
            off_attempts: Arc<AtomicU64>,
        }
        impl Transport for Disconnecting {
            fn write_frame(&mut self, bytes: &[u8], deadline: Instant) -> Result<()> {
                if self.lost.load(Ordering::SeqCst) {
                    assert_eq!(bytes, [0xfe, 0xfe, 0xb2, 0xe0, 0x1c, 0, 0, 0xfd]);
                    self.off_attempts.fetch_add(1, Ordering::SeqCst);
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
        let off_attempts = Arc::new(AtomicU64::new(0));
        let transport = Disconnecting {
            inner: Simulator::default(),
            lost: lost.clone(),
            off_attempts: off_attempts.clone(),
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
        assert_eq!(off_attempts.load(Ordering::SeqCst), 2);
        drop(ptt);
        assert_eq!(off_attempts.load(Ordering::SeqCst), 3);
        assert!(PttHandle::enable_shared(shared, PttKind::Cat).is_err());
    }

    #[test]
    fn release_during_the_last_input_check_blocks_cat_keying() {
        #[derive(Default)]
        struct Interrupted {
            simulator: Simulator,
            timer_written: bool,
            stop: std::cell::Cell<Option<Box<dyn FnOnce() + Send>>>,
        }

        impl Transport for Interrupted {
            fn write_frame(&mut self, bytes: &[u8], deadline: Instant) -> Result<()> {
                self.timer_written = bytes.get(4..) == Some(&[0x1a, 5, 0, 0x56, 1, 0xfd]);
                self.simulator.write_frame(bytes, deadline)
            }
            fn read_byte(&mut self, deadline: Instant) -> Result<Option<u8>> {
                self.simulator.read_byte(deadline)
            }
            fn buffered_bytes(&self) -> Result<usize> {
                if self.timer_written
                    && let Some(stop) = self.stop.take()
                {
                    stop();
                }
                self.simulator.buffered_bytes()
            }
        }

        impl PttTransport for Interrupted {
            fn set_line(&mut self, kind: PttKind, enabled: bool) -> Result<()> {
                self.simulator.set_line(kind, enabled)
            }
        }

        let radio = SharedRadio::new(Ic7760::new(Interrupted::default(), ADDRESS));
        let ptt = PttHandle::enable_shared(radio.clone(), PttKind::Cat).unwrap();
        let permit = ptt.prepare_key().unwrap();
        let stop = ptt.clone();
        radio
            .with_radio(|radio| {
                radio.bus.transport.stop.set(Some(Box::new(move || {
                    // Release invalidates the permit even if it cannot get the radio lock.
                    assert!(stop.release(Instant::now()).is_err());
                })));
                Ok(())
            })
            .unwrap();
        let deadline = || Instant::now() + Duration::from_secs(1);
        let result = ptt.key(permit, deadline());
        radio
            .with_radio(|radio| {
                assert!(!radio.bus.transport.simulator.tx());
                Ok(())
            })
            .unwrap();
        assert_eq!(result.unwrap_err().to_string(), "PTT permit invalidated");
        ptt.release(deadline()).unwrap();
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
        assert!(
            !ptt.inner
                .shared
                .radio
                .lock()
                .unwrap()
                .bus
                .transport
                .inner
                .tx()
        );
    }
}
