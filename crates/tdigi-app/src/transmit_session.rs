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
        Parity, StandardMessage, WaveEncoder, controller::Controller, rigctld::RigctldPtt,
        safety::State, schedule_slot,
    },
};
use time::OffsetDateTime;

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TxStatus {
    pub active: bool,
    pub armed: bool,
    pub hotkey_ready: bool,
    pub watchdog_armed: bool,
    pub state: &'static str,
}

struct Job {
    id: u64,
    cancel: Cancel,
    controller: Option<Arc<Controller>>,
    ptt: Option<Arc<dyn PttControl>>,
    ptt_unconfirmed: bool,
    running: bool,
}

struct Request {
    settings: Settings,
    target: TransmitTarget,
    message: StandardMessage,
    executable: PathBuf,
    ptt: PttTarget,
    receiver_cancel: Cancel,
}

enum PttTarget {
    Rigctld(std::net::SocketAddr, u64),
    Ic7760(Arc<dyn PttProvider>),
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
    stop_epoch: Arc<AtomicU64>,
}

impl TxSession {
    pub fn configuration_guard(&self) -> MutexGuard<'_, ()> {
        self.configuration
            .lock()
            .unwrap_or_else(|error| error.into_inner())
    }

    pub fn stop_epoch(&self) -> u64 {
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
        let inner = self.inner.lock().unwrap_or_else(|error| error.into_inner());
        let controller_state = inner
            .job
            .as_ref()
            .and_then(|job| job.controller.as_ref())
            .map(|controller| controller.state());
        let watchdog_armed = matches!(controller_state, Some(State::Keying | State::Transmitting));
        let state = if inner.state == tdigi_core::transmit::text::SCHEDULED && watchdog_armed {
            tdigi_core::transmit::text::TRANSMITTING
        } else if inner.state.is_empty() {
            tdigi_core::transmit::text::IDLE
        } else {
            inner.state
        };
        TxStatus {
            active: inner.job.is_some(),
            armed: inner
                .arm
                .as_ref()
                .is_some_and(|arm| arm.current(self.stop_epoch())),
            hotkey_ready: self.hotkey_ready.load(Ordering::Acquire),
            watchdog_armed,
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
            || !context.target.mode.is_jt9()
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
        inner.arm = Some(Arm {
            expiry: Instant::now() + Duration::from_secs(60),
            epoch: expected_epoch,
            target: context.target,
            receiver_cancel: context.receiver_cancel.clone(),
        });
        Ok(())
    }

    fn validate_request(&self, context: TransmitContext, text: &str) -> Result<Request> {
        let TransmitContext {
            mut settings,
            target,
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
        if settings.transmit.output_device.is_empty() {
            return Err(tdigi_core::transmit::text::NO_OUTPUT.into());
        }
        if receiver_cancel.is_cancelled() {
            return Err(tdigi_core::transmit::text::RECEIVER_UNAVAILABLE.into());
        }
        let ptt = match &settings.transmit.ptt {
            Some(TransmitPtt::Rigctld { address }) => {
                PttTarget::Rigctld(address.parse()?, target.dial_hz)
            }
            Some(TransmitPtt::Ic7760) => {
                PttTarget::Ic7760(provider.ok_or(tdigi_core::transmit::text::PTT_UNAVAILABLE)?)
            }
            _ => return Err(tdigi_core::transmit::text::PTT_UNAVAILABLE.into()),
        };
        if !matches!(target.mode, Mode::Ft8 | Mode::Ft4) {
            return Err(tdigi_core::transmit::text::UNSUPPORTED_MODE.into());
        }
        let message = StandardMessage::parse(text)
            .map_err(|_| tdigi_core::transmit::text::INVALID_MESSAGE)?;
        Ok(Request {
            settings,
            target,
            message,
            executable,
            ptt,
            receiver_cancel,
        })
    }

    fn prepare(
        &self,
        context: Result<TransmitContext>,
        text: &str,
        expected_epoch: u64,
    ) -> Result<(u64, Cancel, Request)> {
        let request = context.and_then(|context| self.validate_request(context, text));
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
        if !arm.is_some_and(|arm| arm.current(expected_epoch) && arm.target == request.target) {
            return Err(tdigi_core::transmit::text::ARM_REQUIRED.into());
        }
        inner.next_id = inner
            .next_id
            .checked_add(1)
            .ok_or(tdigi_core::transmit::text::BUSY)?;
        let id = inner.next_id;
        let cancel = Cancel::new();
        inner.job = Some(Job {
            id,
            cancel: cancel.clone(),
            controller: None,
            ptt: None,
            ptt_unconfirmed: false,
            running: true,
        });
        inner.state = tdigi_core::transmit::text::PREPARING;
        Ok((id, cancel, request))
    }

    pub fn queue(
        &self,
        context: Result<TransmitContext>,
        text: &str,
        expected_epoch: u64,
    ) -> Result<()> {
        let (id, cancel, request) = self.prepare(context, text, expected_epoch)?;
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
                thread::spawn(move || watch_receiver(observer, id, receiver_cancel, wait));
                let result = session.run(id, cancel, request);
                let _ = finished.send(());
                if result.is_err() {
                    session.set_state(id, tdigi_core::transmit::text::FAILED);
                }
                session.finish(id);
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
        let Request {
            settings,
            target,
            message,
            executable,
            ptt,
            receiver_cancel,
        } = request;
        let mode = target.mode;
        let encoder = WaveEncoder::new(&executable)?;
        let samples = encoder.encode(
            mode,
            &message,
            f32::from(settings.transmit.offset_hz),
            settings.transmit.level,
            &cancel,
        )?;
        if cancel.is_cancelled() {
            return Err(tdigi_core::transmit::text::STOPPED.into());
        }
        let mut sink = CpalTxSink::open(settings.transmit.output_device.clone(), samples.clone())?;
        if cancel.is_cancelled() {
            return Err(tdigi_core::transmit::text::STOPPED.into());
        }
        if receiver_cancel.is_cancelled() {
            return Err(tdigi_core::transmit::text::RECEIVER_UNAVAILABLE.into());
        }
        let ptt: Arc<dyn PttControl> = match ptt {
            PttTarget::Rigctld(address, dial) => Arc::new(RigctldPtt::for_dial(address, dial)?),
            PttTarget::Ic7760(provider) => provider.acquire()?,
        };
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
        let controller = Arc::new(Controller::new(
            ptt,
            Duration::from_secs(u64::from(settings.transmit.watchdog_seconds)),
        )?);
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
        let parity = match settings.transmit.parity {
            TransmitParity::Even => Parity::Even,
            TransmitParity::Odd => Parity::Odd,
        };
        let now = OffsetDateTime::now_utc();
        let schedule = schedule_slot(mode, parity, now, Instant::now())?;
        controller.transmit(&mut sink, &samples, schedule.audio_start)?;
        self.set_state(id, tdigi_core::transmit::text::COMPLETE);
        Ok(())
    }

    pub fn stop(&self) -> Result<()> {
        self.stop_matching(None)
    }

    fn stop_matching(&self, id: Option<u64>) -> Result<()> {
        if id.is_none() {
            self.invalidate_pending();
        }
        let controller = {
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
            job.cancel.cancel();
            let job_id = job.id;
            let controller = job.controller.clone();
            let ptt = job.ptt.clone();
            let running = job.running;
            inner.state = tdigi_core::transmit::text::STOPPED;
            (job_id, controller, running, ptt)
        };
        let result = if let Some(control) = controller.1 {
            control.stop()
        } else if let Some(ptt) = controller.3 {
            ptt.release(Instant::now() + Duration::from_millis(500))
        } else {
            Ok(())
        };
        if let Err(error) = result {
            let mut inner = self.inner.lock().unwrap_or_else(|error| error.into_inner());
            if let Some(job) = inner.job.as_mut().filter(|job| job.id == controller.0) {
                job.ptt_unconfirmed = true;
                inner.state = tdigi_core::transmit::text::RELEASE_UNCONFIRMED;
            }
            let _ = error;
            return Err(tdigi_core::transmit::text::RELEASE_UNCONFIRMED.into());
        }
        {
            let mut inner = self.inner.lock().unwrap_or_else(|error| error.into_inner());
            if let Some(job) = inner.job.as_mut().filter(|job| job.id == controller.0) {
                job.ptt_unconfirmed = false;
            }
        }
        if !controller.2 {
            self.finish(controller.0);
        }
        Ok(())
    }

    fn set_state(&self, id: u64, state: &'static str) {
        let mut inner = self.inner.lock().unwrap_or_else(|error| error.into_inner());
        if inner.job.as_ref().is_some_and(|job| job.id == id)
            && !matches!(
                inner.state,
                tdigi_core::transmit::text::STOPPED
                    | tdigi_core::transmit::text::RELEASE_UNCONFIRMED
            )
        {
            inner.state = state;
        }
    }

    fn finish(&self, id: u64) {
        let mut inner = self.inner.lock().unwrap_or_else(|error| error.into_inner());
        let mut removed = None;
        if let Some(job) = inner.job.as_mut().filter(|job| job.id == id) {
            let unknown = job.ptt_unconfirmed
                || job.controller.as_ref().is_some_and(|controller| {
                    matches!(
                        controller.state(),
                        State::Fault {
                            output_stopped: false,
                            ..
                        }
                    )
                });
            if unknown {
                job.running = false;
                inner.state = tdigi_core::transmit::text::RELEASE_UNCONFIRMED;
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
            let _ = session.stop_matching(Some(id));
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
        let _ = self.session.stop_matching(Some(self.id));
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

    struct UnconfirmedPtt {
        fail: AtomicBool,
        permit: PttPermit,
    }

    struct StopAudio(Arc<AtomicBool>);
    impl TxAudioStop for StopAudio {
        fn stop(&self, _: Instant) -> Result<()> {
            self.0.store(true, Ordering::Release);
            Ok(())
        }
    }
    struct HeldAudio {
        entered: mpsc::Sender<()>,
        stopped: Arc<AtomicBool>,
    }
    impl TxAudioSink for HeldAudio {
        fn rate_hz(&self) -> u32 {
            12_000
        }
        fn stop_handle(&self) -> Arc<dyn TxAudioStop> {
            Arc::new(StopAudio(self.stopped.clone()))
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
            Err("not used".into())
        }
        fn release(&self, _: Instant) -> Result<()> {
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
        }
    }

    fn context() -> TransmitContext {
        let radio = SharedRadio::new(Ic7760::new(Simulator::default(), ADDRESS));
        let mut settings = Settings::default();
        settings.station.call = "K0EDL".into();
        settings.transmit.enabled = true;
        settings.transmit.output_device = "simulated".into();
        settings.transmit.ptt = Some(TransmitPtt::Ic7760);
        TransmitContext {
            settings,
            target: TransmitTarget {
                mode: Mode::Ft8,
                dial_hz: 14_074_000,
                config_revision: 7,
                session_id: 2,
                rf_epoch: 1,
            },
            provider: Some(Arc::new(Ic7760PttProvider::new(radio, PttKind::Cat))),
            receiver_cancel: Cancel::new(),
            encoder: PathBuf::new(),
        }
    }

    #[test]
    fn disabled_or_missing_hotkey_never_starts_a_job() {
        use tdigi_core::transmit::text;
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
    fn arm_requires_consent_and_expires_without_starting_a_job() {
        let session = TxSession::default();
        session.set_hotkey_ready(true);
        let approved = context();
        assert!(session.arm(&approved, false, session.stop_epoch()).is_err());
        assert!(!session.status().armed);
        session.arm(&approved, true, session.stop_epoch()).unwrap();
        assert!(session.status().armed);
        session.inner.lock().unwrap().arm.as_mut().unwrap().expiry = Instant::now();
        assert!(!session.status().armed);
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
        assert!(session.status().armed);
        assert!(!session.status().active);
    }

    #[test]
    fn transmit_arm_rejects_changed_target_and_consumes_consent() {
        use tdigi_core::transmit::text::ARM_REQUIRED;
        let session = TxSession::default();
        session.set_hotkey_ready(true);
        let epoch = session.stop_epoch();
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
            session.arm(&approved, true, epoch).unwrap();
            let mut send = context();
            send.target = changed;
            let result = session.queue(Ok(send), "CQ K0EDL OJ11", epoch);
            assert_eq!(result.unwrap_err().to_string(), ARM_REQUIRED);
            assert!(!session.status().armed);
            let replay = session.queue(Ok(context()), "CQ K0EDL OJ11", epoch);
            assert_eq!(replay.unwrap_err().to_string(), ARM_REQUIRED);
            assert!(!session.status().active);
            assert_eq!(session.inner.lock().unwrap().next_id, 0);
        }
    }

    #[test]
    fn transmit_arm_prepares_only_one_matching_request() {
        let session = TxSession::default();
        session.set_hotkey_ready(true);
        let epoch = session.stop_epoch();
        let mut approved = context();
        approved.target.mode = Mode::Ft4;
        session.arm(&approved, true, epoch).unwrap();
        let (id, _, request) = session
            .prepare(Ok(approved), "CQ K0EDL OJ11", epoch)
            .unwrap();
        assert_eq!(request.target.mode, Mode::Ft4);
        assert_eq!(request.target.dial_hz, 14_074_000);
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
    fn failed_release_remains_blocked_until_a_successful_retry() {
        let session = TxSession::default();
        let ptt = Arc::new(UnconfirmedPtt {
            fail: AtomicBool::new(true),
            permit: PttPermit {
                controller_id: allocate_ptt_controller_id().unwrap(),
                generation: 0,
            },
        });
        let mut active = job(1);
        active.ptt = Some(ptt.clone());
        active.running = false;
        session.inner.lock().unwrap().job = Some(active);
        assert!(session.stop().is_err());
        assert_eq!(
            session.status().state,
            tdigi_core::transmit::text::RELEASE_UNCONFIRMED
        );
        assert!(session.status().active);
        ptt.fail.store(false, Ordering::SeqCst);
        session.stop().unwrap();
        assert!(!session.status().active);
    }

    #[test]
    fn stale_worker_guard_cannot_cancel_a_new_job() {
        let session = TxSession::default();
        let current = job(2);
        let cancel = current.cancel.clone();
        session.inner.lock().unwrap().job = Some(current);
        drop(JobGuard {
            session: session.clone(),
            id: 1,
        });
        assert!(!cancel.is_cancelled());
        assert!(session.status().active);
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
        let stopped = Arc::new(AtomicBool::new(false));
        let mut sink = HeldAudio {
            entered,
            stopped: stopped.clone(),
        };
        let worker = controller.clone();
        let send = thread::spawn(move || {
            worker.transmit(
                &mut sink,
                &[0.2; 120],
                Instant::now() + Duration::from_millis(20),
            )
        });
        ready.recv_timeout(Duration::from_secs(1)).unwrap();
        assert!(radio.with_radio(|radio| radio.tx_active()).unwrap());
        receiver_cancel.cancel();
        watch.join().unwrap();
        assert!(!radio.with_radio(|radio| radio.tx_active()).unwrap());
        assert!(stopped.load(Ordering::Acquire));
        assert!(send.join().unwrap().is_err());
        drop(finish);
    }
}
