//! Owns one manually requested desktop transmission at a time.
use crate::{
    controller::{TransmitContext, TransmitTarget},
    transmit_audio::CpalTxSink,
};
use serde::Serialize;
use std::{
    path::PathBuf,
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};
use tdigi_core::{
    Cancel, Result,
    decoder::Mode,
    radio::interfaces::{PttControl, PttProvider},
    settings::{Settings, TransmitParity, TransmitPtt},
    transmit::{
        Parity, StandardMessage, WaveEncoder,
        controller::{Controller, UnconfirmedOutput},
        digital,
        rigctld::RigctldPtt,
        safety::State,
        schedule_slot, text,
    },
};
use time::OffsetDateTime;

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TxStatus {
    // A decimal string keeps the full generation intact across JavaScript IPC.
    pub request_epoch: String,
    pub sequence: u64,
    pub active: bool,
    pub armed: bool,
    pub hotkey_ready: bool,
    pub watchdog_armed: bool,
    pub release_unconfirmed: bool,
    pub state: &'static str,
}

struct Job {
    id: u64,
    cancel: Cancel,
    controller: Option<Arc<Controller>>,
    ptt: Option<Arc<dyn PttControl>>,
    ptt_unconfirmed: bool,
    running: bool,
    releases: Arc<()>,
}

impl Job {
    fn worker_outcome(&self, outcome: &'static str) -> &'static str {
        // The worker can observe cancellation before the observer records Stop.
        if self.cancel.is_cancelled() {
            tdigi_core::transmit::text::STOPPED
        } else {
            outcome
        }
    }
}

enum StopSource {
    Requested,
    Receiver(u64),
    WorkerCleanup(u64),
}

fn stop_warning(output: UnconfirmedOutput) -> &'static str {
    match output {
        UnconfirmedOutput::Audio => text::AUDIO_STOP_UNCONFIRMED,
        UnconfirmedOutput::Ptt => text::RELEASE_UNCONFIRMED,
    }
}

pub(crate) fn supports_digital(mode: Mode, settings: &Settings) -> bool {
    let output = settings.transmit.output_device.trim();
    !output.is_empty()
        && !output.eq_ignore_ascii_case("default")
        && matches!(
            settings.transmit.ptt,
            Some(TransmitPtt::Ic705 | TransmitPtt::XieguG90 { rts: false })
        )
        && (mode.js8_speed().is_some()
            || matches!(
                mode,
                Mode::Rtty | Mode::Olivia | Mode::Olivia16 | Mode::Olivia8Narrow | Mode::Olivia32
            ))
}

pub enum Input<'a> {
    Standard(&'a str),
    Digital(digital::Request, Option<String>),
}

impl<'a> From<&'a str> for Input<'a> {
    fn from(value: &'a str) -> Self {
        Self::Standard(value)
    }
}

enum Message {
    Standard(StandardMessage),
    Digital(digital::Request),
}

struct Request {
    settings: Settings,
    target: TransmitTarget,
    message: Message,
    executable: PathBuf,
    ptt: PttTarget,
    receiver_cancel: Cancel,
}

enum PttTarget {
    Tci(tdigi_core::radio::tci::Settings, u64),
    Rigctld(std::net::SocketAddr, u64),
    Flrig(std::net::SocketAddr, u64),
    Ic7760(Arc<dyn PttProvider>),
    Native(Arc<dyn PttProvider>, u64, bool),
    Openhpsdr(Arc<dyn PttProvider>, u64),
    Smartsdr(Arc<dyn PttProvider>, u64),
}

struct Arm {
    expiry: Instant,
    epoch: u64,
    target: TransmitTarget,
    receiver_cancel: Cancel,
}

impl Arm {
    fn current(&self, epoch: u64) -> bool {
        self.expiry > Instant::now() && self.epoch == epoch && !self.receiver_cancel.is_cancelled()
    }
}

#[derive(Default)]
struct Inner {
    status_sequence: u64,
    next_id: u64,
    arm: Option<Arm>,
    job: Option<Job>,
    state: &'static str,
}

#[derive(Clone, Default)]
pub struct TxSession {
    inner: Arc<Mutex<Inner>>,
    hotkey_ready: Arc<AtomicBool>,
    configuration: Arc<Mutex<()>>,
    // Stop invalidates pending requests. Arm also advances this counter so a
    // retried command cannot extend or consume a later consent.
    stop_epoch: Arc<AtomicU64>,
}

impl TxSession {
    pub fn configuration_guard(&self) -> MutexGuard<'_, ()> {
        self.configuration
            .lock()
            .unwrap_or_else(|error| error.into_inner())
    }

    pub fn request_guard(
        &self,
        observed: &str,
    ) -> std::result::Result<(MutexGuard<'_, ()>, u64), &'static str> {
        self.request_guard_with(observed, || self.configuration_guard())
    }

    fn request_guard_with<'a>(
        &'a self,
        observed: &str,
        lock: impl FnOnce() -> MutexGuard<'a, ()>,
    ) -> std::result::Result<(MutexGuard<'a, ()>, u64), &'static str> {
        // Stop can run before an IPC retry or while settings hold the lock.
        // Arm and Send recheck this same generation under the session lock.
        let epoch = self.stop_epoch();
        if epoch == u64::MAX || observed != epoch.to_string() {
            return Err(tdigi_core::transmit::text::STOPPED);
        }
        Ok((lock(), epoch))
    }

    fn stop_epoch(&self) -> u64 {
        self.stop_epoch.load(Ordering::Acquire)
    }

    fn invalidate_pending(&self) {
        let _ = self
            .stop_epoch
            .try_update(Ordering::AcqRel, Ordering::Acquire, |value| {
                value.checked_add(1)
            });
    }

    pub fn set_hotkey_ready(&self, ready: bool) {
        self.hotkey_ready.store(ready, Ordering::Release);
        if !ready {
            let _ = self.stop();
        }
    }

    pub fn status(&self) -> TxStatus {
        let mut inner = self.inner.lock().unwrap_or_else(|error| error.into_inner());
        // A poll can read the session before an earlier Arm command acquires it.
        inner.status_sequence = inner.status_sequence.saturating_add(1);
        let output = inner
            .job
            .as_ref()
            .and_then(|job| job.controller.as_ref())
            .map(|controller| controller.output_status());
        let watchdog_armed = matches!(output, Some((State::Keying | State::Transmitting, _)));
        // The initial PTT check may still be pending during preparation.
        // A retained job can also have a Stop in flight after the worker exits.
        let warning = output.and_then(|(_, warning)| warning).or_else(|| {
            let job = inner.job.as_ref()?;
            (!job.running || (job.ptt_unconfirmed && inner.state != text::PREPARING))
                .then_some(UnconfirmedOutput::Ptt)
        });
        let state = if let Some(output) = warning {
            stop_warning(output)
        } else if inner.state == tdigi_core::transmit::text::SCHEDULED && watchdog_armed {
            tdigi_core::transmit::text::TRANSMITTING
        } else if inner.state.is_empty() {
            tdigi_core::transmit::text::IDLE
        } else {
            inner.state
        };
        let epoch = self.stop_epoch();
        TxStatus {
            request_epoch: epoch.to_string(),
            sequence: inner.status_sequence,
            active: inner.job.is_some(),
            armed: inner.arm.as_ref().is_some_and(|arm| arm.current(epoch)),
            hotkey_ready: self.hotkey_ready.load(Ordering::Acquire),
            watchdog_armed,
            release_unconfirmed: warning.is_some(),
            state,
        }
    }

    pub fn arm(
        &self,
        context: &TransmitContext,
        licensed: bool,
        expected_epoch: u64,
    ) -> Result<()> {
        let settings = &context.settings;
        if !licensed
            || !settings.transmit.enabled
            || settings.station.call.trim().is_empty()
            || !(context.target.mode.is_jt9() || supports_digital(context.target.mode, settings))
            || !self.hotkey_ready.load(Ordering::Acquire)
        {
            return Err(tdigi_core::transmit::text::ARM_REQUIRED.into());
        }
        let mut inner = self.inner.lock().unwrap_or_else(|error| error.into_inner());
        if expected_epoch == u64::MAX || self.stop_epoch() != expected_epoch {
            return Err(tdigi_core::transmit::text::STOPPED.into());
        }
        if inner.job.is_some() {
            return Err(tdigi_core::transmit::text::BUSY.into());
        }
        if context.receiver_cancel.is_cancelled() {
            return Err(tdigi_core::transmit::text::RECEIVER_UNAVAILABLE.into());
        }
        // A retry must not renew consent, and a delayed Send must not use a
        // subsequent Arm even when the first one simply timed out.
        let next = expected_epoch + 1;
        if next == u64::MAX
            || self
                .stop_epoch
                .compare_exchange(expected_epoch, next, Ordering::AcqRel, Ordering::Acquire)
                .is_err()
        {
            return Err(tdigi_core::transmit::text::STOPPED.into());
        }
        inner.arm = Some(Arm {
            expiry: Instant::now() + Duration::from_secs(60),
            epoch: next,
            target: context.target,
            receiver_cancel: context.receiver_cancel.clone(),
        });
        Ok(())
    }

    fn validate_request(&self, context: TransmitContext, input: Input<'_>) -> Result<Request> {
        let TransmitContext {
            mut settings,
            target,
            tci,
            provider,
            receiver_cancel,
            encoder: executable,
        } = context;
        settings.normalize_validate()?;
        if !self.hotkey_ready.load(Ordering::Acquire) {
            return Err(tdigi_core::transmit::text::HOTKEY_UNAVAILABLE.into());
        }
        if !settings.transmit.enabled || settings.station.call.trim().is_empty() {
            return Err(tdigi_core::transmit::text::NOT_ENABLED_OR_NO_CALL.into());
        }
        if settings.transmit.output_device.is_empty()
            && !matches!(
                settings.transmit.ptt,
                Some(TransmitPtt::Tci | TransmitPtt::Smartsdr | TransmitPtt::Openhpsdr)
            )
        {
            return Err(tdigi_core::transmit::text::NO_OUTPUT.into());
        }
        if receiver_cancel.is_cancelled() {
            return Err(tdigi_core::transmit::text::RECEIVER_UNAVAILABLE.into());
        }
        let ptt = match &settings.transmit.ptt {
            Some(TransmitPtt::Tci) => PttTarget::Tci(
                tci.ok_or(tdigi_core::transmit::text::PTT_UNAVAILABLE)?,
                target.dial_hz,
            ),
            Some(TransmitPtt::Rigctld { address }) => {
                PttTarget::Rigctld(address.parse()?, target.dial_hz)
            }
            Some(TransmitPtt::Flrig { address }) => {
                PttTarget::Flrig(address.parse()?, target.dial_hz)
            }
            Some(TransmitPtt::Smartsdr) => PttTarget::Smartsdr(
                provider.ok_or(tdigi_core::transmit::text::PTT_UNAVAILABLE)?,
                target.dial_hz,
            ),
            Some(TransmitPtt::Openhpsdr) => PttTarget::Openhpsdr(
                provider.ok_or(tdigi_core::transmit::text::PTT_UNAVAILABLE)?,
                target.dial_hz,
            ),
            Some(method @ (TransmitPtt::Ic705 | TransmitPtt::XieguG90 { .. })) => {
                PttTarget::Native(
                    provider.ok_or(tdigi_core::transmit::text::PTT_UNAVAILABLE)?,
                    target.dial_hz,
                    matches!(method, TransmitPtt::XieguG90 { rts: true }),
                )
            }
            Some(TransmitPtt::Ic7760) => {
                PttTarget::Ic7760(provider.ok_or(tdigi_core::transmit::text::PTT_UNAVAILABLE)?)
            }
            _ => return Err(tdigi_core::transmit::text::PTT_UNAVAILABLE.into()),
        };
        let message = match input {
            Input::Standard(text) if target.mode.is_jt9() => {
                Message::Standard(StandardMessage::parse(text).map_err(|_| text::INVALID_MESSAGE)?)
            }
            Input::Digital(request, observed)
                if supports_digital(target.mode, &settings)
                    && request.profile.mode() == target.mode
                    && u64::try_from(request.dial_hz) == Ok(target.dial_hz) =>
            {
                request.validate(&settings)?;
                // The UI's reviewed slot must still match the last live frame.
                // Never take a caller-supplied timestamp as evidence of reception.
                if (crate::digital::js8_partner(&request).is_some() && observed.is_none())
                    || observed != request.reply_to_utc
                {
                    return Err(
                        "Wait for a live JS8 decode from this station on this dial and speed."
                            .into(),
                    );
                }
                Message::Digital(request)
            }
            _ => return Err(text::UNSUPPORTED_MODE.into()),
        };
        Ok(Request {
            settings,
            target,
            message,
            executable,
            ptt,
            receiver_cancel,
        })
    }

    fn prepare<'a>(
        &self,
        context: Result<TransmitContext>,
        input: impl Into<Input<'a>>,
        expected_epoch: u64,
    ) -> Result<(u64, Cancel, Request)> {
        let request = context.and_then(|context| self.validate_request(context, input.into()));
        let mut inner = self.inner.lock().unwrap_or_else(|error| error.into_inner());
        if expected_epoch == u64::MAX || self.stop_epoch() != expected_epoch {
            return Err(tdigi_core::transmit::text::STOPPED.into());
        }
        if inner.job.is_some() {
            return Err(tdigi_core::transmit::text::BUSY.into());
        }
        // A failed receiver check must consume this attempt too, but a stale
        // request from before Stop must never clear a later arm.
        let arm = inner.arm.take();
        let request = request?;
        let armed =
            arm.is_some_and(|arm| arm.current(expected_epoch) && arm.target == request.target);
        if let Message::Standard(standard) = &request.message
            && standard.sender() != request.settings.station.call
        {
            // Send consumed the arm, so the next status poll must explain why.
            if armed {
                inner.state = text::SENDER_MISMATCH;
            }
            return Err(text::SENDER_MISMATCH.into());
        }
        if !armed {
            return Err(tdigi_core::transmit::text::ARM_REQUIRED.into());
        }
        let cancel = request.receiver_cancel.child();
        let id = Self::start_job(&mut inner, &cancel)?;
        Ok((id, cancel, request))
    }

    fn start_job(inner: &mut Inner, cancel: &Cancel) -> Result<u64> {
        inner.next_id = inner
            .next_id
            .checked_add(1)
            .ok_or(tdigi_core::transmit::text::BUSY)?;
        let id = inner.next_id;
        inner.job = Some(Job {
            id,
            cancel: cancel.clone(),
            controller: None,
            ptt: None,
            ptt_unconfirmed: false,
            running: true,
            releases: Arc::new(()),
        });
        inner.state = tdigi_core::transmit::text::PREPARING;
        Ok(id)
    }

    pub(crate) fn simulate(
        &self,
        settings: Settings,
        request: digital::Request,
        licensed: bool,
        observed: &str,
    ) -> Result<String> {
        let cancel = Cancel::new();
        let id = {
            let (_config, epoch) = self.request_guard(observed)?;
            let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            if !licensed || !self.hotkey_ready.load(Ordering::Acquire) {
                return Err(text::ARM_REQUIRED.into());
            }
            if inner.job.is_some() || inner.arm.as_ref().is_some_and(|arm| arm.current(epoch)) {
                return Err(text::BUSY.into());
            }
            self.stop_epoch
                .compare_exchange(epoch, epoch + 1, Ordering::AcqRel, Ordering::Acquire)
                .map_err(|_| text::STOPPED)?;
            Self::start_job(&mut inner, &cancel)?
        };
        let _guard = JobGuard {
            session: self.clone(),
            id,
        };
        let wave = request.simulate(&settings, licensed, &cancel, |controller| {
            let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            let job = inner
                .job
                .as_mut()
                .filter(|job| job.id == id && !job.cancel.is_cancelled())
                .ok_or(text::STOPPED)?;
            job.controller = Some(controller);
            inner.state = text::SCHEDULED;
            Ok(())
        });
        self.set_state(
            id,
            if wave.is_ok() {
                text::COMPLETE
            } else {
                text::FAILED
            },
        );
        self.finish(id);
        Ok(wave?.decoded)
    }

    pub fn queue(
        &self,
        context: Result<TransmitContext>,
        message: &str,
        expected_epoch: u64,
    ) -> Result<()> {
        self.queue_input(context, Input::Standard(message), expected_epoch)
    }

    pub(crate) fn queue_input<'a>(
        &self,
        context: Result<TransmitContext>,
        input: impl Into<Input<'a>>,
        expected_epoch: u64,
    ) -> Result<()> {
        let (id, cancel, request) = self.prepare(context, input, expected_epoch)?;
        let session = self.clone();
        let spawn = thread::Builder::new()
            .name("tx-session".into())
            .spawn(move || {
                let guard = JobGuard {
                    session: session.clone(),
                    id,
                };
                let (finished, wait) = mpsc::channel();
                let observer = session.clone();
                let receiver_cancel = request.receiver_cancel.clone();
                let watched = receiver_cancel.clone();
                thread::spawn(move || watch_receiver(observer, id, watched, wait));
                let result = session.run(id, cancel, request);
                let _ = finished.send(());
                session.finish_worker(id, result, &receiver_cancel);
                drop(guard);
            });
        if spawn.is_err() {
            self.set_state(id, tdigi_core::transmit::text::FAILED);
            self.finish(id);
            return Err(tdigi_core::transmit::text::FAILED.into());
        }
        Ok(())
    }

    fn run(&self, id: u64, cancel: Cancel, request: Request) -> Result<()> {
        self.run_with_audio(
            id,
            cancel,
            request,
            |device, samples, _cancel| CpalTxSink::open(device, samples),
            CpalTxSink::transmit,
        )
    }

    fn run_with_audio<S>(
        &self,
        id: u64,
        cancel: Cancel,
        request: Request,
        open_audio: impl Fn(String, Vec<f32>, Cancel) -> Result<S>,
        transmit: impl Fn(&mut S, &Controller, &[f32], Instant) -> Result<()>,
    ) -> Result<()> {
        let Request {
            settings,
            target,
            message,
            executable,
            ptt,
            receiver_cancel,
        } = request;
        let mode = target.mode;
        let (samples, wave, watchdog) = match message {
            Message::Standard(message) => {
                let samples = WaveEncoder::new(&executable)?.encode(
                    mode,
                    &message,
                    settings.transmit.offset_hz.into(),
                    settings.transmit.level,
                    &cancel,
                )?;
                (
                    samples,
                    None,
                    Duration::from_secs(settings.transmit.watchdog_seconds.into()),
                )
            }
            Message::Digital(request) => {
                let wave = request.generate(&settings, &cancel)?;
                let watchdog = wave.watchdog();
                (wave.first_frame().to_vec(), Some(wave), watchdog)
            }
        };
        if cancel.is_cancelled() {
            return Err(tdigi_core::transmit::text::STOPPED.into());
        }
        enum Output<S> {
            SoundCard(S),
            Iq(tdigi_core::radio::registry::openhpsdr::Waveform),
            Tci(Arc<tdigi_core::radio::tci::Transmitter>),
            Dax(Box<dyn tdigi_core::radio::interfaces::TxAudioSink>),
        }
        let sound_card = || -> Result<Output<S>> {
            let sink = open_audio(
                settings.transmit.output_device.clone(),
                samples.clone(),
                cancel.clone(),
            )?;
            if cancel.is_cancelled() {
                return Err(tdigi_core::transmit::text::STOPPED.into());
            }
            if receiver_cancel.is_cancelled() {
                return Err(tdigi_core::transmit::text::RECEIVER_UNAVAILABLE.into());
            }
            Ok(Output::SoundCard(sink))
        };
        let (mut output, ptt): (Output<S>, Arc<dyn PttControl>) = match ptt {
            PttTarget::Tci(options, dial) => {
                let radio = tdigi_core::radio::tci::Transmitter::new(options, dial)?;
                (Output::Tci(radio.clone()), radio)
            }
            PttTarget::Smartsdr(provider, dial) => {
                let radio = provider.acquire_audio(dial, &samples)?;
                (Output::Dax(radio.audio), radio.ptt)
            }
            PttTarget::Rigctld(address, dial) => (
                sound_card()?,
                Arc::new(RigctldPtt::for_dial(address, dial)?),
            ),
            PttTarget::Flrig(address, dial) => (
                sound_card()?,
                Arc::new(tdigi_core::radio::flrig::FlrigPtt::for_dial(address, dial)?),
            ),
            PttTarget::Ic7760(provider) => (sound_card()?, provider.acquire()?),
            PttTarget::Native(provider, dial, rts) => (
                sound_card()?,
                if rts {
                    provider.acquire_rts_for_dial(dial)?
                } else {
                    provider.acquire_for_dial(dial)?
                },
            ),
            PttTarget::Openhpsdr(provider, dial) => {
                let (ptt, iq) = provider.acquire_iq(dial)?;
                (
                    Output::Iq(tdigi_core::radio::registry::openhpsdr::Waveform::prepare(
                        iq, &samples,
                    )?),
                    ptt,
                )
            }
        };
        if cancel.is_cancelled() {
            return Err(tdigi_core::transmit::text::STOPPED.into());
        }
        if receiver_cancel.is_cancelled() {
            return Err(tdigi_core::transmit::text::RECEIVER_UNAVAILABLE.into());
        }
        {
            let mut inner = self.inner.lock().unwrap_or_else(|error| error.into_inner());
            let job = inner
                .job
                .as_mut()
                .filter(|job| job.id == id)
                .ok_or(tdigi_core::transmit::text::STOPPED)?;
            if job.cancel.is_cancelled() || receiver_cancel.is_cancelled() {
                return Err(tdigi_core::transmit::text::STOPPED.into());
            }
            job.ptt = Some(ptt.clone());
            job.ptt_unconfirmed = true;
        }
        let controller =
            Arc::new(Controller::new(ptt, watchdog)?.with_parent_cancel(cancel.clone()));
        controller.enable(&settings)?;
        {
            let mut inner = self.inner.lock().unwrap_or_else(|error| error.into_inner());
            let job = inner
                .job
                .as_mut()
                .filter(|job| job.id == id)
                .ok_or(tdigi_core::transmit::text::STOPPED)?;
            if job.cancel.is_cancelled()
                || receiver_cancel.is_cancelled()
                || !self.hotkey_ready.load(Ordering::Acquire)
            {
                return Err(tdigi_core::transmit::text::STOPPED.into());
            }
            job.ptt_unconfirmed = false;
            job.controller = Some(controller.clone());
            inner.state = tdigi_core::transmit::text::SCHEDULED;
        }
        if let Some(wave) = wave {
            let Output::SoundCard(first) = output else {
                return Err(text::UNSUPPORTED_MODE.into());
            };
            let mut first = Some(first);
            wave.send_frames(true, |samples, start| {
                if receiver_cancel.is_cancelled() || !self.hotkey_ready.load(Ordering::Acquire) {
                    return Err(text::STOPPED.into());
                }
                let mut sink = match first.take() {
                    Some(sink) => sink,
                    None => open_audio(
                        settings.transmit.output_device.clone(),
                        samples.to_vec(),
                        cancel.clone(),
                    )?,
                };
                transmit(&mut sink, &controller, samples, start)
            })?;
            self.set_state(id, text::COMPLETE);
            return Ok(());
        }
        let parity = match settings.transmit.parity {
            TransmitParity::Even => Parity::Even,
            TransmitParity::Odd => Parity::Odd,
        };
        let now = OffsetDateTime::now_utc();
        let schedule = schedule_slot(mode, parity, now, Instant::now())?;
        match output {
            Output::Tci(radio) => {
                controller.transmit(&mut radio.output(), &samples, schedule.audio_start)?
            }
            Output::Dax(mut audio) => {
                controller.transmit(audio.as_mut(), &samples, schedule.audio_start)?
            }
            Output::SoundCard(mut sink) => {
                transmit(&mut sink, &controller, &samples, schedule.audio_start)?
            }
            Output::Iq(ref mut sink) => {
                controller.transmit(sink, &samples, schedule.audio_start)?
            }
        }
        self.set_state(id, tdigi_core::transmit::text::COMPLETE);
        Ok(())
    }

    pub fn stop(&self) -> std::result::Result<(), &'static str> {
        self.stop_matching(StopSource::Requested)
    }

    fn stop_matching(&self, source: StopSource) -> std::result::Result<(), &'static str> {
        let id = match source {
            StopSource::Requested => None,
            StopSource::Receiver(id) | StopSource::WorkerCleanup(id) => Some(id),
        };
        if id.is_none() {
            self.invalidate_pending();
        }
        let (job_id, controller, ptt, release) = {
            let mut inner = self.inner.lock().unwrap_or_else(|error| error.into_inner());
            if id.is_none() {
                inner.arm = None;
            }
            let Some(job) = inner.job.as_ref() else {
                if id.is_none() {
                    inner.state = tdigi_core::transmit::text::STOPPED;
                }
                return Ok(());
            };
            if id.is_some_and(|id| job.id != id) {
                return Ok(());
            }
            if id.is_some() {
                self.invalidate_pending();
            }
            // The guard can also run during unwinding, before the worker records a result.
            let outcome = match source {
                StopSource::WorkerCleanup(_) if job.running => {
                    job.worker_outcome(tdigi_core::transmit::text::FAILED)
                }
                StopSource::WorkerCleanup(_) => inner.state,
                StopSource::Requested | StopSource::Receiver(_) => {
                    tdigi_core::transmit::text::STOPPED
                }
            };
            job.cancel.cancel();
            // Release runs outside the session lock. Another Stop or the
            // worker guard can finish before this result comes back.
            let handles = (
                job.id,
                job.controller.clone(),
                job.ptt.clone(),
                job.releases.clone(),
            );
            inner.state = outcome;
            handles
        };
        let result = if let Some(control) = controller {
            control.stop()
        } else if let Some(ptt) = ptt {
            ptt.release(Instant::now() + Duration::from_millis(500))
        } else {
            Ok(())
        };
        let finished = {
            let mut inner = self.inner.lock().unwrap_or_else(|error| error.into_inner());
            drop(release);
            let Some(job) = inner.job.as_mut().filter(|job| job.id == job_id) else {
                return result.map_err(|_| text::RELEASE_UNCONFIRMED);
            };
            if let Some(control) = &job.controller {
                // The controller serializes releases. A later retry may already
                // have changed or resolved the warning before we reacquired the lock.
                if let Some(output) = control.output_status().1 {
                    return Err(stop_warning(output));
                }
            } else {
                job.ptt_unconfirmed = result.is_err();
                result.map_err(|_| text::RELEASE_UNCONFIRMED)?;
            }
            !job.running
        };
        if finished {
            self.finish(job_id);
        }
        Ok(())
    }

    fn set_state(&self, id: u64, state: &'static str) {
        let mut inner = self.inner.lock().unwrap_or_else(|error| error.into_inner());
        if let Some(job) = inner.job.as_ref().filter(|job| job.id == id && job.running) {
            inner.state = job.worker_outcome(state);
        }
    }

    fn finish_worker(&self, id: u64, result: Result<()>, receiver: &Cancel) {
        if result.is_err() {
            // The worker can see receiver loss before the observer wakes.
            let state = if receiver.is_cancelled() {
                tdigi_core::transmit::text::STOPPED
            } else {
                tdigi_core::transmit::text::FAILED
            };
            self.set_state(id, state);
        }
        self.finish(id);
    }

    fn finish(&self, id: u64) {
        let mut inner = self.inner.lock().unwrap_or_else(|error| error.into_inner());
        let mut removed = None;
        if let Some(job) = inner.job.as_mut().filter(|job| job.id == id) {
            // Only this lock can grant new release handles. The job must
            // be the sole owner before a new transmission can be armed.
            let unknown = Arc::strong_count(&job.releases) != 1
                || job.ptt_unconfirmed
                || job
                    .controller
                    .as_ref()
                    .is_some_and(|controller| controller.output_status().1.is_some());
            if unknown {
                job.running = false;
            } else {
                removed = inner.job.take();
            }
        }
        drop(inner);
        drop(removed);
    }
}

fn watch_receiver(session: TxSession, id: u64, receiver_cancel: Cancel, wait: mpsc::Receiver<()>) {
    loop {
        if receiver_cancel.is_cancelled() {
            let _ = session.stop_matching(StopSource::Receiver(id));
            break;
        }
        match wait.recv_timeout(Duration::from_millis(5)) {
            Ok(()) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
    }
}

struct JobGuard {
    session: TxSession,
    id: u64,
}
impl Drop for JobGuard {
    fn drop(&mut self) {
        let _ = self
            .session
            .stop_matching(StopSource::WorkerCleanup(self.id));
        self.session.finish(self.id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicBool;
    use tdigi_core::radio::{
        ic7760::{ADDRESS, Ic7760, Ic7760PttProvider, SharedRadio, simulator::Simulator},
        interfaces::{PttKind, PttPermit, TxAudioSink, TxAudioStop, allocate_ptt_controller_id},
    };
    use tdigi_core::transmit::text;

    struct UnconfirmedPtt {
        fail: AtomicBool,
        permit: PttPermit,
        releases: AtomicU64,
        pause: Mutex<Option<(mpsc::Sender<()>, mpsc::Receiver<()>)>>,
    }

    impl UnconfirmedPtt {
        fn pause_next_release(&self) -> (mpsc::Receiver<()>, mpsc::Sender<()>) {
            let (entered, ready) = mpsc::channel();
            let (resume, wait) = mpsc::channel();
            *self.pause.lock().unwrap() = Some((entered, wait));
            (ready, resume)
        }
    }

    #[derive(Default)]
    struct StopAudio {
        fail: AtomicBool,
        stopped: AtomicBool,
    }
    impl TxAudioStop for StopAudio {
        fn stop(&self, _: Instant) -> Result<()> {
            if self.fail.load(Ordering::Acquire) {
                return Err("audio buffer state unknown".into());
            }
            self.stopped.store(true, Ordering::Release);
            Ok(())
        }
    }
    struct HeldAudio {
        entered: mpsc::Sender<()>,
        stop: Arc<StopAudio>,
    }
    impl TxAudioSink for HeldAudio {
        fn rate_hz(&self) -> u32 {
            12_000
        }
        fn stop_handle(&self) -> Arc<dyn TxAudioStop> {
            self.stop.clone()
        }
        fn write_audio(&mut self, _: &[f32], cancel: &Cancel, deadline: Instant) -> Result<()> {
            self.entered.send(())?;
            while !cancel.is_cancelled() && Instant::now() < deadline {
                thread::sleep(Duration::from_millis(2));
            }
            Err("cancelled".into())
        }
        fn finish(&mut self, _: &Cancel, _: Instant) -> Result<()> {
            Ok(())
        }
        fn abort(&mut self, _: Instant) -> Result<()> {
            Ok(())
        }
    }

    impl PttControl for UnconfirmedPtt {
        fn kind(&self) -> PttKind {
            PttKind::Cat
        }
        fn prepare_key(&self) -> Result<PttPermit> {
            Ok(self.permit)
        }
        fn key(&self, _: PttPermit, _: Instant) -> Result<()> {
            Err("simulated key failure".into())
        }
        fn release(&self, _: Instant) -> Result<()> {
            self.releases.fetch_add(1, Ordering::SeqCst);
            let pause = self.pause.lock().unwrap().take();
            if let Some((entered, wait)) = pause {
                entered.send(())?;
                wait.recv_timeout(Duration::from_secs(5))?;
            }
            if self.fail.load(Ordering::SeqCst) {
                Err("unconfirmed".into())
            } else {
                Ok(())
            }
        }
    }

    fn job(id: u64) -> Job {
        Job {
            id,
            cancel: Cancel::new(),
            controller: None,
            ptt: None,
            ptt_unconfirmed: false,
            running: true,
            releases: Arc::new(()),
        }
    }

    fn context() -> TransmitContext {
        let mut settings = Settings::default();
        settings.station.call = "K0EDL".into();
        settings.transmit.enabled = true;
        settings.transmit.output_device = "simulated".into();
        settings.transmit.ptt = Some(TransmitPtt::Rigctld {
            address: "127.0.0.1:4532".into(),
        });
        TransmitContext {
            settings,
            target: TransmitTarget {
                mode: Mode::Ft8,
                dial_hz: 14_074_000,
                config_revision: 7,
                session_id: 2,
                rf_epoch: 1,
            },
            tci: None,
            provider: None,
            receiver_cancel: Cancel::new(),
            encoder: PathBuf::new(),
        }
    }

    #[test]
    fn disabled_or_missing_hotkey_never_starts_a_job() {
        let session = TxSession::default();
        let send = |context| session.queue(Ok(context), "CQ K0EDL OJ11", session.stop_epoch());
        assert_eq!(
            send(context()).unwrap_err().to_string(),
            text::HOTKEY_UNAVAILABLE
        );
        assert!(!session.status().active);
        session.set_hotkey_ready(true);
        let mut disabled = context();
        disabled.settings.transmit.enabled = false;
        assert_eq!(
            send(disabled).unwrap_err().to_string(),
            text::NOT_ENABLED_OR_NO_CALL
        );
        assert!(!session.status().active);
    }

    #[test]
    fn g90_requires_enable_before_arm_or_queue_for_both_methods() {
        let session = TxSession::default();
        session.set_hotkey_ready(true);
        for rts in [false, true] {
            let mut disabled = context();
            disabled.settings.transmit.ptt = Some(TransmitPtt::XieguG90 { rts });
            disabled.settings.transmit.enabled = false;
            assert!(session.arm(&disabled, true, session.stop_epoch()).is_err());
            let err = session
                .queue(Ok(disabled), "CQ K0EDL OJ11", session.stop_epoch())
                .unwrap_err();
            assert_eq!(err.to_string(), text::NOT_ENABLED_OR_NO_CALL);
            assert!(!session.status().active);
        }
    }

    #[test]
    fn arm_requires_consent_and_expires_without_starting_a_job() {
        let session = TxSession::default();
        session.set_hotkey_ready(true);
        let approved = context();
        assert!(session.arm(&approved, false, session.stop_epoch()).is_err());
        let idle = session.status();
        assert!(!idle.armed);
        session.arm(&approved, true, session.stop_epoch()).unwrap();
        let armed = serde_json::to_value(session.clone().status()).unwrap();
        assert_eq!(armed["armed"], true);
        let observed = armed["sequence"].as_u64().unwrap();
        assert!(observed > idle.sequence);
        session.inner.lock().unwrap().arm.as_mut().unwrap().expiry = Instant::now();
        let expired = session.status();
        assert!(!expired.armed);
        assert!(expired.sequence > observed);
        assert_eq!(armed["requestEpoch"], expired.request_epoch);
        let result = session.queue(Ok(approved), "CQ K0EDL OJ11", session.stop_epoch());
        assert_eq!(
            result.unwrap_err().to_string(),
            tdigi_core::transmit::text::ARM_REQUIRED
        );
        assert!(!session.status().active);
        session.arm(&context(), true, session.stop_epoch()).unwrap();
        session.stop().unwrap();
        assert!(!session.status().armed);
    }

    #[test]
    fn retried_arm_cannot_renew_expired_consent() {
        let session = TxSession::default();
        session.set_hotkey_ready(true);
        let approved = context();
        let before_confirmation = session.stop_epoch();
        session.arm(&approved, true, before_confirmation).unwrap();
        assert!(session.status().armed);
        session.inner.lock().unwrap().arm.as_mut().unwrap().expiry = Instant::now();
        assert!(!session.status().armed);

        let retry = session.arm(&approved, true, before_confirmation);
        assert_eq!(
            retry.unwrap_err().to_string(),
            tdigi_core::transmit::text::STOPPED
        );
        assert!(!session.status().armed);
    }

    #[test]
    fn delayed_send_cannot_use_a_later_arm() {
        let session = TxSession::default();
        session.set_hotkey_ready(true);
        let approved = context();
        session.arm(&approved, true, session.stop_epoch()).unwrap();
        let first_arm = session.stop_epoch();
        session.inner.lock().unwrap().arm.as_mut().unwrap().expiry = Instant::now();
        assert!(!session.status().armed);
        session.arm(&approved, true, session.stop_epoch()).unwrap();
        let stale = session.queue(Ok(approved), "CQ K0EDL OJ11", first_arm);
        assert_eq!(
            stale.unwrap_err().to_string(),
            tdigi_core::transmit::text::STOPPED
        );
        assert!(session.status().armed);
        assert!(!session.status().active);
    }

    #[test]
    fn stop_rejects_a_retried_arm_before_the_settings_lock() {
        let session = TxSession::default();
        session.set_hotkey_ready(true);
        session.stop_epoch.store((1 << 53) + 1, Ordering::Release);
        let before = serde_json::to_value(session.status()).unwrap();
        let observed = before["requestEpoch"].as_str().unwrap();
        assert_eq!(observed, "9007199254740993");
        let approved = context();
        {
            let (_guard, first) = session.request_guard(observed).unwrap();
            session.arm(&approved, true, first).unwrap();
        }
        assert!(session.status().armed);
        session.stop().unwrap();
        for stale in [
            observed,
            "",
            "+9007199254740995",
            "9007199254740994",
            "18446744073709551616",
        ] {
            assert_eq!(
                session
                    .request_guard_with(stale, || panic!("stale approval waited for settings"))
                    .unwrap_err(),
                tdigi_core::transmit::text::STOPPED
            );
        }
        assert!(!session.status().armed);
        let (_guard, fresh) = session
            .request_guard(&session.status().request_epoch)
            .unwrap();
        session.arm(&approved, true, fresh).unwrap();
        assert!(session.status().armed);
    }

    #[test]
    fn stop_while_waiting_for_configuration_cancels_arm_and_send() {
        let session = TxSession::default();
        session.set_hotkey_ready(true);
        let approved = context();

        let held = session.configuration_guard();
        let (entered, waiting) = mpsc::sync_channel(0);
        let pending = session.clone();
        let request = thread::spawn(move || {
            let observed = pending.status().request_epoch;
            let (_guard, epoch) = pending
                .request_guard_with(&observed, || {
                    entered.send(()).unwrap();
                    pending.configuration_guard()
                })
                .unwrap();
            epoch
        });
        waiting.recv_timeout(Duration::from_secs(5)).unwrap();
        session.stop().unwrap();
        drop(held);
        let stale = request.join().unwrap();
        assert_eq!(
            session.arm(&approved, true, stale).unwrap_err().to_string(),
            tdigi_core::transmit::text::STOPPED
        );
        assert!(!session.status().armed);
        assert!(!session.status().active);

        let (_guard, fresh) = session
            .request_guard(&session.status().request_epoch)
            .unwrap();
        session.arm(&approved, true, fresh).unwrap();
        assert!(session.status().armed);
        let queued = session.queue(Ok(approved), "CQ K0EDL OJ11", stale);
        assert_eq!(
            queued.unwrap_err().to_string(),
            tdigi_core::transmit::text::STOPPED
        );
        assert!(session.status().armed);
        assert!(!session.status().active);
    }

    #[test]
    fn stop_invalidates_a_request_before_it_is_queued() {
        let session = TxSession::default();
        session.set_hotkey_ready(true);
        let stale = session.stop_epoch();
        session.stop().unwrap();
        session.arm(&context(), true, session.stop_epoch()).unwrap();
        let result = session.queue(Ok(context()), "CQ K0EDL OJ11", stale);
        assert_eq!(
            result.unwrap_err().to_string(),
            tdigi_core::transmit::text::STOPPED
        );
        let invalid = session.queue(
            Err(text::RECEIVER_UNAVAILABLE.into()),
            "CQ K0EDL OJ11",
            stale,
        );
        assert_eq!(invalid.unwrap_err().to_string(), text::STOPPED);
        assert!(session.status().armed);
        assert!(!session.status().active);
    }

    #[test]
    fn transmit_arm_rejects_changed_target_and_consumes_consent() {
        let session = TxSession::default();
        session.set_hotkey_ready(true);
        let approved = context();
        let target = approved.target;
        for changed in [
            TransmitTarget {
                mode: Mode::Ft4,
                ..target
            },
            TransmitTarget {
                dial_hz: 14_080_000,
                ..target
            },
            TransmitTarget {
                config_revision: 8,
                ..target
            },
            TransmitTarget {
                session_id: 3,
                ..target
            },
            TransmitTarget {
                rf_epoch: 2,
                ..target
            },
        ] {
            session.arm(&approved, true, session.stop_epoch()).unwrap();
            let epoch = session.stop_epoch();
            let mut send = context();
            send.target = changed;
            let result = session.queue(Ok(send), "CQ K0EDL OJ11", epoch);
            assert_eq!(result.unwrap_err().to_string(), text::ARM_REQUIRED);
            assert!(!session.status().armed);
            let replay = session.queue(Ok(context()), "CQ K0EDL OJ11", epoch);
            assert_eq!(replay.unwrap_err().to_string(), text::ARM_REQUIRED);
            assert!(!session.status().active);
            assert_eq!(session.inner.lock().unwrap().next_id, 0);
        }
    }

    #[test]
    fn transmit_arm_prepares_only_one_matching_request() {
        let session = TxSession::default();
        session.set_hotkey_ready(true);
        let mut approved = context();
        approved.target.mode = Mode::Ft4;
        session.arm(&approved, true, session.stop_epoch()).unwrap();
        let epoch = session.stop_epoch();
        let (id, _, request) = session
            .prepare(Ok(approved), "CQ K0EDL OJ11", epoch)
            .unwrap();
        assert_eq!(request.target.mode, Mode::Ft4);
        assert_eq!(request.target.dial_hz, 14_074_000);
        assert!(matches!(request.ptt, PttTarget::Rigctld(_, 14_074_000)));
        assert!(!session.status().armed);
        assert!(session.status().active);
        session.finish(id);
        let mut replay = context();
        replay.target = request.target;
        assert_eq!(
            session
                .queue(Ok(replay), "CQ K0EDL OJ11", epoch)
                .unwrap_err()
                .to_string(),
            tdigi_core::transmit::text::ARM_REQUIRED
        );
        assert!(!session.status().active);
        assert_eq!(session.inner.lock().unwrap().next_id, 1);
    }

    #[test]
    fn transmit_arm_is_consumed_by_invalid_message() {
        let session = TxSession::default();
        session.set_hotkey_ready(true);
        let approved = context();
        session.arm(&approved, true, session.stop_epoch()).unwrap();
        let result = session.queue(Ok(approved), "", session.stop_epoch());
        assert_eq!(result.unwrap_err().to_string(), text::INVALID_MESSAGE);
        assert!(!session.status().armed);
        assert!(!session.status().active);
    }

    fn registered_ptt() -> (TxSession, JobGuard, Arc<UnconfirmedPtt>) {
        let session = TxSession::default();
        let ptt = Arc::new(UnconfirmedPtt {
            fail: AtomicBool::new(true),
            permit: PttPermit {
                controller_id: allocate_ptt_controller_id().unwrap(),
                generation: 0,
            },
            releases: AtomicU64::new(0),
            pause: Mutex::new(None),
        });
        let mut active = job(1);
        active.ptt = Some(ptt.clone());
        active.ptt_unconfirmed = true;
        let guard = JobGuard {
            session: session.clone(),
            id: active.id,
        };
        session.inner.lock().unwrap().job = Some(active);
        session.set_state(guard.id, text::PREPARING);
        assert_eq!(session.status().state, text::PREPARING);
        (session, guard, ptt)
    }

    fn failed_controller_setup() -> (TxSession, JobGuard, Arc<UnconfirmedPtt>) {
        let (session, guard, ptt) = registered_ptt();
        assert!(Controller::new(ptt.clone(), Duration::from_secs(2)).is_err());
        (session, guard, ptt)
    }

    fn finish_failed_worker(guard: &JobGuard) {
        guard.session.set_state(guard.id, text::FAILED);
        assert_eq!(guard.session.status().state, text::RELEASE_UNCONFIRMED);
        guard.session.finish(guard.id);
        let status = guard.session.status();
        assert!(status.active);
        assert_eq!(status.state, text::RELEASE_UNCONFIRMED);
    }

    #[test]
    fn successful_guard_retry_preserves_transmission_failure() {
        let (session, guard, ptt) = failed_controller_setup();
        finish_failed_worker(&guard);
        ptt.fail.store(false, Ordering::SeqCst);
        drop(guard);
        assert_eq!(ptt.releases.load(Ordering::SeqCst), 2);
        assert_eq!(session.status().state, text::FAILED);
        assert!(!session.status().active);
    }

    #[test]
    fn controller_release_fault_masks_failure_until_guard_retry_succeeds() {
        let (session, guard, ptt) = registered_ptt();
        ptt.fail.store(false, Ordering::SeqCst);
        let controller = Arc::new(Controller::new(ptt.clone(), Duration::from_secs(2)).unwrap());
        {
            let mut inner = session.inner.lock().unwrap();
            let job = inner.job.as_mut().unwrap();
            job.ptt_unconfirmed = false;
            job.controller = Some(controller.clone());
            inner.state = text::SCHEDULED;
        }
        ptt.fail.store(true, Ordering::SeqCst);
        assert!(controller.stop().is_err());
        assert_eq!(session.status().state, text::RELEASE_UNCONFIRMED);
        finish_failed_worker(&guard);
        ptt.fail.store(false, Ordering::SeqCst);
        drop(guard);
        assert_eq!(ptt.releases.load(Ordering::SeqCst), 3);
        assert_eq!(session.status().state, text::FAILED);
        assert!(!session.status().active);
    }

    #[test]
    fn cleanup_reports_the_latest_stop_failure_and_blocks_rearming() {
        let (session, guard, ptt) = registered_ptt();
        session.set_hotkey_ready(true);
        let approved = context();
        ptt.fail.store(false, Ordering::SeqCst);
        let controller = Arc::new(Controller::new(ptt.clone(), Duration::from_secs(2)).unwrap());
        controller.enable(&approved.settings).unwrap();
        {
            let mut inner = session.inner.lock().unwrap();
            let job = inner.job.as_mut().unwrap();
            job.ptt_unconfirmed = false;
            job.controller = Some(controller.clone());
            inner.state = text::SCHEDULED;
        }
        let stop = Arc::new(StopAudio::default());
        stop.fail.store(true, Ordering::Release);
        let mut sink = HeldAudio {
            entered: mpsc::channel().0,
            stop: stop.clone(),
        };
        // A failed key triggers worker cleanup before any manual Stop.
        assert!(
            controller
                .transmit(&mut sink, &[0.2; 120], Instant::now())
                .is_err()
        );
        assert_eq!(session.status().state, text::AUDIO_STOP_UNCONFIRMED);
        session.finish_worker(guard.id, Err(text::FAILED.into()), &Cancel::new());
        drop(guard);
        let status = serde_json::to_value(session.status()).unwrap();
        assert_eq!(status["state"], text::AUDIO_STOP_UNCONFIRMED);
        assert_eq!(status["releaseUnconfirmed"], true);
        for (ptt_fails, audio_fails, warning) in [
            (false, true, text::AUDIO_STOP_UNCONFIRMED),
            (true, true, text::RELEASE_UNCONFIRMED),
            (true, false, text::RELEASE_UNCONFIRMED),
        ] {
            ptt.fail.store(ptt_fails, Ordering::Release);
            stop.fail.store(audio_fails, Ordering::Release);
            assert_eq!(session.stop(), Err(warning));
            assert_eq!(crate::stop_transmit(&session).unwrap_err().message, warning);
            assert_eq!(
                crate::receiver_start_guard(&session).unwrap_err().message,
                warning
            );
            session.set_state(1, text::FAILED);
            assert_eq!(session.status().state, warning);
            session.finish(1);
            assert_eq!(session.status().state, warning);
            assert!(session.status().active);
            assert!(session.arm(&approved, true, session.stop_epoch()).is_err());
        }
        assert!(stop.stopped.load(Ordering::Acquire));
        ptt.fail.store(false, Ordering::Release);
        session.stop().unwrap();
        assert!(!session.status().active);
        assert_eq!(session.status().state, text::STOPPED);
        assert!(!session.status().release_unconfirmed);
        session.arm(&approved, true, session.stop_epoch()).unwrap();
    }

    #[test]
    fn failed_release_remains_blocked_until_a_successful_retry() {
        let (session, guard, ptt) = failed_controller_setup();
        finish_failed_worker(&guard);
        drop(guard);
        assert_eq!(ptt.releases.load(Ordering::SeqCst), 2);
        assert_eq!(session.status().state, text::RELEASE_UNCONFIRMED);
        assert!(session.status().active);
        assert!(session.stop().is_err());
        let warning = session.status();
        assert_eq!(warning.state, text::RELEASE_UNCONFIRMED);
        assert!(warning.active);
        assert_eq!(
            serde_json::to_value(warning).unwrap()["releaseUnconfirmed"],
            true
        );
        ptt.fail.store(false, Ordering::SeqCst);
        session.stop().unwrap();
        assert_eq!(ptt.releases.load(Ordering::SeqCst), 4);
        let stopped = session.status();
        assert_eq!(stopped.state, text::STOPPED);
        assert!(!stopped.active);
        assert_eq!(
            serde_json::to_value(stopped).unwrap()["releaseUnconfirmed"],
            false
        );
    }

    #[test]
    fn stop_during_guard_retry_takes_precedence() {
        let (session, guard, ptt) = failed_controller_setup();
        finish_failed_worker(&guard);
        ptt.fail.store(false, Ordering::SeqCst);
        let (ready, resume) = ptt.pause_next_release();
        thread::scope(|scope| {
            scope.spawn(move || drop(guard));
            ready.recv_timeout(Duration::from_secs(5)).unwrap();
            assert_eq!(session.status().state, text::RELEASE_UNCONFIRMED);
            session.stop().unwrap();
            resume.send(()).unwrap();
        });
        assert_eq!(session.status().state, text::STOPPED);
        assert!(!session.status().active);
    }

    #[test]
    fn successful_guard_retry_cannot_discard_an_outstanding_stop() {
        let (session, guard, ptt) = failed_controller_setup();
        session.set_hotkey_ready(true);
        let approved = context();
        let (ready, resume) = ptt.pause_next_release();
        thread::scope(|scope| {
            let stop = scope.spawn(|| session.stop());
            ready.recv_timeout(Duration::from_secs(5)).unwrap();
            finish_failed_worker(&guard);
            ptt.fail.store(false, Ordering::SeqCst);
            drop(guard);
            let status = session.status();
            let armed = session.arm(&approved, true, session.stop_epoch()).is_ok();
            ptt.fail.store(true, Ordering::SeqCst);
            resume.send(()).unwrap();
            assert!(stop.join().unwrap().is_err());
            assert!(!armed);
            assert!(status.active);
            assert_eq!(status.state, text::RELEASE_UNCONFIRMED);
        });
        assert!(session.status().active);
        assert_eq!(session.status().state, text::RELEASE_UNCONFIRMED);
        ptt.fail.store(false, Ordering::SeqCst);
        session.stop().unwrap();
        assert_eq!(ptt.releases.load(Ordering::SeqCst), 4);
        assert!(!session.status().active);
        assert_eq!(session.status().state, text::STOPPED);
        session.arm(&approved, true, session.stop_epoch()).unwrap();
    }

    #[test]
    fn stop_can_confirm_release_after_worker_and_guard_finish() {
        let (session, guard, ptt) = failed_controller_setup();
        let (ready, resume) = ptt.pause_next_release();
        thread::scope(|scope| {
            let stop = scope.spawn(|| session.stop());
            ready.recv_timeout(Duration::from_secs(5)).unwrap();
            finish_failed_worker(&guard);
            drop(guard);
            assert_eq!(session.status().state, text::RELEASE_UNCONFIRMED);
            ptt.fail.store(false, Ordering::SeqCst);
            resume.send(()).unwrap();
            stop.join().unwrap().unwrap();
        });
        assert_eq!(session.status().state, text::STOPPED);
        assert!(!session.status().active);
    }

    #[test]
    fn receiver_cancellation_survives_guard_retry() {
        let (session, guard, ptt) = failed_controller_setup();
        let receiver_cancel = Cancel::new();
        receiver_cancel.cancel();
        let (_, wait) = mpsc::channel();
        watch_receiver(session.clone(), guard.id, receiver_cancel, wait);
        finish_failed_worker(&guard);
        ptt.fail.store(false, Ordering::SeqCst);
        drop(guard);
        assert_eq!(ptt.releases.load(Ordering::SeqCst), 3);
        assert_eq!(session.status().state, text::STOPPED);
        assert!(!session.status().active);
    }

    #[test]
    fn worker_sees_receiver_loss_before_the_observer() {
        let (session, guard, ptt) = registered_ptt();
        let receiver = Cancel::new();
        session.inner.lock().unwrap().job.as_mut().unwrap().cancel = receiver.child();
        receiver.cancel();
        session.finish_worker(guard.id, Err(text::STOPPED.into()), &receiver);
        assert_eq!(session.status().state, text::RELEASE_UNCONFIRMED);
        ptt.fail.store(false, Ordering::SeqCst);
        drop(guard);
        assert_eq!(session.status().state, text::STOPPED);
        assert!(!session.status().active);
    }

    #[test]
    fn cancelled_worker_cannot_leave_an_idle_session_scheduled() {
        for phase in [text::PREPARING, text::SCHEDULED] {
            let receiver = Cancel::new();
            let session = TxSession::default();
            let id = 1;
            let mut active = job(id);
            active.cancel = receiver.child();
            session.inner.lock().unwrap().job = Some(active);
            session.set_state(id, phase);
            assert_eq!(session.status().state, phase);

            receiver.cancel();
            session.finish_worker(id, Err(text::STOPPED.into()), &receiver);
            let status = session.status();
            assert!(!status.active);
            assert!(!status.watchdog_armed);
            assert_eq!(status.state, text::STOPPED);
        }
    }

    #[test]
    fn cancel_before_guard_cleanup_keeps_a_stopped_outcome() {
        let (session, guard, ptt) = registered_ptt();
        let receiver = Cancel::new();
        session.inner.lock().unwrap().job.as_mut().unwrap().cancel = receiver.child();
        receiver.cancel();
        ptt.fail.store(false, Ordering::SeqCst);
        // Simulate unwinding before the worker has reported a result.
        drop(guard);
        assert_eq!(ptt.releases.load(Ordering::SeqCst), 1);
        assert!(!session.status().active);
        assert_eq!(session.status().state, text::STOPPED);
    }

    #[test]
    fn worker_panic_releases_ptt_and_reports_failure() {
        let (session, guard, ptt) = failed_controller_setup();
        ptt.fail.store(false, Ordering::SeqCst);
        let unwind = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
            let _guard = guard;
            panic!("worker panic");
        }));
        assert!(unwind.is_err());
        assert_eq!(ptt.releases.load(Ordering::SeqCst), 2);
        assert_eq!(session.status().state, text::FAILED);
        assert!(!session.status().active);
    }

    #[test]
    fn receiver_stop_still_closes_capture_after_a_failed_release() {
        use crate::controller::{Controller as Receiver, Phase};
        use std::{
            io::{Read, Write},
            net::TcpListener,
        };
        use tdigi_core::transmit::text;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("receive.yaml");
        std::fs::write(
            &config,
            include_str!("../../../examples/m1-rtl-tcp.yaml")
                .replace(
                    "127.0.0.1:1234",
                    &listener.local_addr().unwrap().to_string(),
                )
                .replace("rate: 2048000", "rate: 240000")
                .replace("mode: FT8", "mode: CW")
                .replace("decoder: jt9", "decoder: cw"),
        )
        .unwrap();
        let receiver = Receiver::default();
        let id = receiver
            .start(config, None, dir.path().into(), false)
            .unwrap()
            .session_id;
        let deadline = Instant::now() + Duration::from_secs(5);
        let (mut stream, _) = loop {
            match listener.accept() {
                Ok(pair) => break pair,
                Err(e)
                    if e.kind() == std::io::ErrorKind::WouldBlock && Instant::now() < deadline =>
                {
                    thread::sleep(Duration::from_millis(5));
                }
                Err(e) => panic!("receiver did not connect: {e}"),
            }
        };
        stream.set_nonblocking(false).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        stream
            .set_write_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        stream.write_all(b"RTL0\0\0\0\0\0\0\0\0").unwrap();
        stream.read_exact(&mut [0; 30]).unwrap();
        // Supply the settling second and one complete IQ block, then leave the stream open.
        stream
            .write_all(&vec![128; 2 * (240_000 + 16_384)])
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while receiver.status().phase == Phase::Starting && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(receiver.status().phase, Phase::Running);

        let session = TxSession::default();
        let radio = SharedRadio::new(Ic7760::new(Simulator::default(), ADDRESS));
        let ptt = Ic7760PttProvider::new(radio.clone(), PttKind::Cat)
            .acquire()
            .unwrap();
        ptt.key(
            ptt.prepare_key().unwrap(),
            Instant::now() + Duration::from_secs(2),
        )
        .unwrap();
        let mut active = job(1);
        active.running = false;
        active.ptt = Some(ptt.clone());
        session.inner.lock().unwrap().job = Some(active);

        // Hold the serial port through both release attempts, then let Stop retry.
        radio
            .with_radio(|rig| {
                assert!(rig.tx_active()?);
                let error = crate::stop_receiver(&session, &receiver, id).err().unwrap();
                assert_eq!(error.code, "Transmit");
                assert_eq!(error.message, text::RELEASE_UNCONFIRMED);
                assert!(matches!(
                    receiver.status().phase,
                    Phase::Stopping | Phase::Idle
                ));
                let closed = stream.read(&mut [0; 1]);
                assert!(
                    matches!(closed, Ok(0))
                        || closed.is_err_and(|e| e.kind() == std::io::ErrorKind::ConnectionReset)
                );
                let deadline = Instant::now() + Duration::from_secs(3);
                while receiver.working() && Instant::now() < deadline {
                    thread::sleep(Duration::from_millis(5));
                }
                assert_eq!(receiver.status().phase, Phase::Idle);
                assert!(session.status().active);
                assert_eq!(session.status().state, text::RELEASE_UNCONFIRMED);
                assert!(crate::stop_transmit(&session).is_err());
                let blocked = crate::receiver_start_guard(&session).unwrap_err();
                assert_eq!(blocked.message, text::RELEASE_UNCONFIRMED);
                assert!(rig.tx_active()?);
                Ok(())
            })
            .unwrap();
        session.stop().unwrap();
        assert!(!radio.with_radio(|rig| rig.tx_active()).unwrap());
        assert!(!session.status().active);
        assert!(crate::receiver_start_guard(&session).is_ok());
    }

    #[test]
    fn stale_receiver_stop_leaves_the_current_transmission_alone() {
        let session = TxSession::default();
        let active = job(1);
        let cancel = active.cancel.clone();
        session.inner.lock().unwrap().job = Some(active);
        let receiver = crate::controller::Controller::default();
        let before = receiver.status();
        let epoch = session.stop_epoch();
        assert!(crate::receiver_start_guard(&session).is_err());
        let after = crate::stop_receiver(&session, &receiver, before.session_id + 1).unwrap();
        assert_eq!(after.session_id, before.session_id);
        assert_eq!(session.stop_epoch(), epoch);
        assert!(!cancel.is_cancelled());
        assert!(session.status().active);
    }

    #[test]
    fn stale_worker_guard_cannot_cancel_a_new_job() {
        let session = TxSession::default();
        let current = job(2);
        let cancel = current.cancel.clone();
        session.inner.lock().unwrap().job = Some(current);
        session.set_state(2, text::PREPARING);
        let epoch = session.stop_epoch();
        drop(JobGuard {
            session: session.clone(),
            id: 1,
        });
        assert!(!cancel.is_cancelled());
        assert!(session.status().active);
        assert_eq!(session.status().state, text::PREPARING);
        assert_eq!(session.stop_epoch(), epoch);
    }

    #[test]
    fn stop_during_preparation_cancels_work_without_starting_ptt() {
        let session = TxSession::default();
        let active = job(7);
        let cancel = active.cancel.clone();
        session.inner.lock().unwrap().job = Some(active);
        session.stop().unwrap();
        assert!(cancel.is_cancelled());
        session.set_state(7, tdigi_core::transmit::text::FAILED);
        assert_eq!(session.status().state, tdigi_core::transmit::text::STOPPED);
        session.finish(7);
        assert!(!session.status().active);
    }

    #[test]
    fn losing_the_global_hotkey_stops_and_blocks_transmission() {
        let session = TxSession::default();
        session.set_hotkey_ready(true);
        let mut active = job(3);
        active.running = false;
        let cancel = active.cancel.clone();
        session.inner.lock().unwrap().job = Some(active);
        session.set_hotkey_ready(false);
        assert!(cancel.is_cancelled());
        assert!(!session.status().active);
        assert!(!session.status().hotkey_ready);
    }

    #[test]
    fn stop_without_a_job_is_acknowledged() {
        let session = TxSession::default();
        session.stop().unwrap();
        assert_eq!(session.status().state, tdigi_core::transmit::text::STOPPED);
        assert!(!session.status().active);
    }

    #[test]
    fn queue_checks_the_sender_against_my_call_before_requiring_an_arm() {
        use tdigi_core::transmit::text;

        let session = TxSession::default();
        session.set_hotkey_ready(true);
        // Leave the session unarmed so even a matching message cannot launch a worker.
        for (my_call, message, expected) in [
            ("K0EDL", "K0EDL K1ABC -12", text::SENDER_MISMATCH),
            ("K0EDL", "cq dx k1abc fn42", text::SENDER_MISMATCH),
            ("K0EDL", "CQ 123 K1ABC", text::SENDER_MISMATCH),
            ("K0EDL", "CQ K0EDL/P", text::SENDER_MISMATCH),
            ("K0EDL/P", "CQ K0EDL OJ11", text::SENDER_MISMATCH),
            ("K0EDL/P", "CQ K0EDL/R", text::SENDER_MISMATCH),
            ("K1ABC", "K0EDL K1ABC -12", text::ARM_REQUIRED),
            (" k0edl ", "K1ABC K0EDL -12", text::ARM_REQUIRED),
            ("K0EDL", "K1ABC/P K0EDL OJ11", text::ARM_REQUIRED),
            ("K0EDL", " cq  dx k0edl oj11 ", text::ARM_REQUIRED),
            ("K0EDL/P", "CQ 123 k0edl/p oj11", text::ARM_REQUIRED),
            (" k0edl/r ", "K1ABC K0EDL/R RR73", text::ARM_REQUIRED),
            ("K0EDL", "CQ K1ABC -12", text::INVALID_MESSAGE),
            ("K0EDL", "CQ K0EDL\n", text::INVALID_MESSAGE),
        ] {
            for mode in [Mode::Ft8, Mode::Ft4] {
                let mut ctx = context();
                ctx.settings.station.call = my_call.into();
                ctx.target.mode = mode;
                let error = session
                    .queue(Ok(ctx), message, session.stop_epoch())
                    .unwrap_err()
                    .to_string();
                assert_eq!(error, expected, "{mode:?} {my_call:?} {message:?}");
                assert!(text::is_transmit_message(&error));
                assert!(!session.status().active);
            }
        }
    }

    #[test]
    fn sender_mismatch_consumes_the_arm_and_survives_a_status_refresh() {
        let session = TxSession::default();
        session.set_hotkey_ready(true);
        let ctx = context();
        session.arm(&ctx, true, session.stop_epoch()).unwrap();
        assert!(session.status().armed);
        let error = session
            .queue(Ok(ctx), "CQ K1ABC FN42", session.stop_epoch())
            .unwrap_err();
        assert_eq!(error.to_string(), text::SENDER_MISMATCH);
        let status = session.status();
        assert!(!status.armed && !status.active);
        assert_eq!(status.state, text::SENDER_MISMATCH);
        session.stop().unwrap();
        assert_eq!(session.status().state, text::STOPPED);
    }

    #[test]
    fn receiver_loss_releases_simulated_ic7760_and_stops_audio() {
        let radio = SharedRadio::new(Ic7760::new(Simulator::default(), ADDRESS));
        let ptt = Ic7760PttProvider::new(radio.clone(), PttKind::Cat)
            .acquire()
            .unwrap();
        let controller = Arc::new(Controller::new(ptt.clone(), Duration::from_secs(2)).unwrap());
        let mut settings = Settings::default();
        settings.transmit.enabled = true;
        settings.station.call = "K0EDL".into();
        controller.enable(&settings).unwrap();
        let session = TxSession::default();
        let mut active = job(9);
        active.controller = Some(controller.clone());
        active.ptt = Some(ptt);
        session.inner.lock().unwrap().job = Some(active);
        let receiver_cancel = Cancel::new();
        let (finish, wait) = mpsc::channel();
        let observer = session.clone();
        let source_cancel = receiver_cancel.clone();
        let watch = thread::spawn(move || watch_receiver(observer, 9, source_cancel, wait));
        let (entered, ready) = mpsc::channel();
        let stop = Arc::new(StopAudio::default());
        let mut sink = HeldAudio {
            entered,
            stop: stop.clone(),
        };
        let worker = controller.clone();
        let send = thread::spawn(move || {
            // Start at a slot boundary so the watchdog and simulated radio get the
            // normal keying lead before the audio deadline.
            let slot = schedule_slot(
                Mode::Ft8,
                Parity::Even,
                OffsetDateTime::UNIX_EPOCH,
                Instant::now(),
            )?;
            worker.transmit(&mut sink, &[0.2; 120], slot.audio_start)
        });
        match ready.recv_timeout(Duration::from_secs(2)) {
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                panic!(
                    "simulation ended before audio started with {:?}",
                    send.join().unwrap()
                )
            }
            started => started.unwrap(),
        }
        assert!(radio.with_radio(|radio| radio.tx_active()).unwrap());
        receiver_cancel.cancel();
        watch.join().unwrap();
        assert!(!radio.with_radio(|radio| radio.tx_active()).unwrap());
        assert!(stop.stopped.load(Ordering::Acquire));
        assert!(send.join().unwrap().is_err());
        assert_eq!(session.status().state, text::STOPPED);
        drop(finish);
    }
}

#[cfg(test)]
mod digital_tests {
    use super::*;
    use tdigi_core::{radio::loopback::LoopbackTx, transmit::digital::Profile};
    const DIAL: u64 = 14_078_000;
    struct Provider(LoopbackTx);
    impl PttProvider for Provider {
        fn acquire(&self) -> Result<Arc<dyn PttControl>> {
            panic!("unbound PTT")
        }
        fn acquire_for_dial(&self, dial: u64) -> Result<Arc<dyn PttControl>> {
            assert_eq!(dial, DIAL);
            Ok(Arc::new(self.0.ptt()))
        }
    }
    fn context(radio: &LoopbackTx, mode: Mode) -> TransmitContext {
        let mut settings = Settings::default();
        settings.station.call = "K1ABC".into();
        settings.transmit.enabled = true;
        settings.transmit.output_device = "fake usb".into();
        settings.transmit.ptt = Some(TransmitPtt::Ic705);
        settings.transmit.watchdog_seconds = 60;
        TransmitContext {
            settings,
            target: TransmitTarget {
                mode,
                dial_hz: DIAL,
                config_revision: 7,
                session_id: 42,
                rf_epoch: 1,
            },
            tci: None,
            provider: Some(Arc::new(Provider(radio.clone()))),
            receiver_cancel: Cancel::new(),
            encoder: PathBuf::new(),
        }
    }
    fn message(profile: Profile) -> digital::Request {
        digital::Request {
            profile,
            message: "K2ABC MSG RECEIVE ONLY TEST".into(),
            dial_hz: DIAL as i64,
            max_seconds: 45,
            reply_to_utc: profile
                .mode()
                .js8_speed()
                .map(|_| "2026-12-04T12:00:00Z".into()),
        }
    }

    fn reviewed(profile: Profile) -> Input<'static> {
        let request = message(profile);
        let observed = request.reply_to_utc.clone();
        Input::Digital(request, observed)
    }

    #[test]
    fn live_js8_requires_the_reviewed_station_observation_but_free_text_does_not() {
        let radio = LoopbackTx::default();
        let session = TxSession::default();
        session.set_hotkey_ready(true);
        let prepare = |request, observed| {
            let ctx = context(&radio, Mode::Js8Turbo);
            session.arm(&ctx, true, session.stop_epoch()).unwrap();
            session.prepare(
                Ok(ctx),
                Input::Digital(request, observed),
                session.stop_epoch(),
            )
        };
        let mut request = message(Profile::Js8Turbo);
        assert!(prepare(request.clone(), None).is_err());
        assert!(!session.status().armed);
        assert!(prepare(request.clone(), Some("2026-12-04T12:00:06Z".into())).is_err());
        request.reply_to_utc = None;
        assert!(prepare(request.clone(), None).is_err());
        request.message = "HELLO WORLD".into();
        let (id, _, _) = prepare(request, None).unwrap();
        session.finish(id);
        assert!(!radio.is_keyed());
    }

    #[test]
    fn digital_requires_exact_dial_profile_live_consent_and_cat() {
        let radio = LoopbackTx::default();
        let session = TxSession::default();
        session.set_hotkey_ready(true);
        for profile in [
            Profile::Js8,
            Profile::Js8Fast,
            Profile::Js8Slow,
            Profile::Js8Turbo,
            Profile::Rtty,
            Profile::Olivia8,
            Profile::Olivia8Narrow,
            Profile::Olivia16,
            Profile::Olivia32,
        ] {
            let mode = profile.mode();
            let mut ctx = context(&radio, mode);
            assert!(session.arm(&ctx, false, session.stop_epoch()).is_err());
            ctx.settings.transmit.output_device = "default".into();
            assert!(session.arm(&ctx, true, session.stop_epoch()).is_err());
            ctx.settings.transmit.output_device = "fake usb".into();
            ctx.settings.transmit.ptt = Some(TransmitPtt::XieguG90 { rts: true });
            assert!(session.arm(&ctx, true, session.stop_epoch()).is_err());
            ctx.settings.transmit.ptt = Some(TransmitPtt::XieguG90 { rts: false });
            session.arm(&ctx, true, session.stop_epoch()).unwrap();
            let mut changed = message(profile);
            changed.dial_hz += 1;
            assert!(
                session
                    .prepare(
                        Ok(ctx),
                        Input::Digital(changed.clone(), changed.reply_to_utc),
                        session.stop_epoch()
                    )
                    .is_err()
            );
            assert!(!session.status().armed);
            let ctx = context(&radio, mode);
            session.arm(&ctx, true, session.stop_epoch()).unwrap();
            let other = if profile == Profile::Olivia8 {
                Profile::Olivia8Narrow
            } else {
                Profile::Olivia8
            };
            assert!(
                session
                    .prepare(Ok(ctx), reviewed(other), session.stop_epoch())
                    .is_err()
            );
            assert!(!session.status().armed);
            let ctx = context(&radio, mode);
            session.arm(&ctx, true, session.stop_epoch()).unwrap();
            let (id, _, _) = session
                .prepare(Ok(ctx), reviewed(profile), session.stop_epoch())
                .unwrap();
            assert!(!session.status().armed);
            session.finish(id);
        }
        assert!(!radio.is_keyed());
        assert!(radio.captured_audio().unwrap().is_empty());
    }

    #[test]
    #[ignore = "requires JS8Call, exercises two consecutive real-time JS8 Turbo slots with fake audio and PTT"]
    fn directed_js8_uses_native_dispatch_with_only_test_doubles() {
        let radio = LoopbackTx::default();
        let session = TxSession::default();
        session.set_hotkey_ready(true);
        let ctx = context(&radio, Mode::Js8Turbo);
        session.arm(&ctx, true, session.stop_epoch()).unwrap();
        let (id, cancel, request) = session
            .prepare(Ok(ctx), reviewed(Profile::Js8Turbo), session.stop_epoch())
            .unwrap();
        let starts = Mutex::new(Vec::new());
        session
            .run_with_audio(
                id,
                cancel,
                request,
                |device, samples, cancel| {
                    assert!(!cancel.is_cancelled());
                    assert_eq!(device, "fake usb");
                    assert_eq!(samples.len(), 79 * 600);
                    assert!(!radio.is_keyed());
                    radio.audio_sink(12000)
                },
                |sink, controller, samples, start| {
                    starts.lock().unwrap().push(start);
                    controller.transmit(sink, samples, start)?;
                    assert!(!radio.is_keyed());
                    Ok(())
                },
            )
            .unwrap();
        session.finish(id);
        assert_eq!(session.status().state, text::COMPLETE);
        let starts = starts.into_inner().unwrap();
        assert_eq!(starts.len(), 2);
        assert_eq!(starts[1] - starts[0], Duration::from_secs(6));
        assert_eq!(radio.captured_audio().unwrap().len(), 2 * 79 * 600);
        assert!(!radio.is_keyed());
    }
}
