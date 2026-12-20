//! Owns one manually requested desktop transmission at a time.
use crate::{controller::TransmitContext, transmit_audio::CpalTxSink};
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
    // A decimal string keeps the full generation intact across JavaScript IPC.
    pub request_epoch: String,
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
    mode: Mode,
    message: StandardMessage,
    executable: PathBuf,
    ptt: PttTarget,
    receiver_cancel: Cancel,
}

enum PttTarget {
    Rigctld(std::net::SocketAddr, u64),
    Ic7760(Arc<dyn PttProvider>),
}

#[derive(Default)]
struct Inner {
    next_id: u64,
    arm: Option<(Instant, u64)>,
    job: Option<Job>,
    state: &'static str,
}

#[derive(Clone, Default)]
pub struct TxSession {
    inner: Arc<Mutex<Inner>>,
    hotkey_ready: Arc<AtomicBool>,
    configuration: Arc<Mutex<()>>,
    request_epoch: Arc<AtomicU64>,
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
        let epoch = self.request_epoch();
        if epoch == u64::MAX || observed != epoch.to_string() {
            return Err(tdigi_core::transmit::text::STOPPED);
        }
        Ok((lock(), epoch))
    }

    fn request_epoch(&self) -> u64 {
        self.request_epoch.load(Ordering::Acquire)
    }

    fn invalidate_pending(&self) {
        let _ = self
            .request_epoch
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
        let epoch = self.request_epoch();
        TxStatus {
            request_epoch: epoch.to_string(),
            active: inner.job.is_some(),
            armed: inner
                .arm
                .is_some_and(|(expiry, armed_at)| expiry > Instant::now() && armed_at == epoch),
            hotkey_ready: self.hotkey_ready.load(Ordering::Acquire),
            watchdog_armed,
            state,
        }
    }

    pub fn arm(&self, settings: &Settings, licensed: bool, expected_epoch: u64) -> Result<()> {
        if !licensed
            || !settings.transmit.enabled
            || settings.station.call.trim().is_empty()
            || !self.hotkey_ready.load(Ordering::Acquire)
        {
            return Err(tdigi_core::transmit::text::ARM_REQUIRED.into());
        }
        let mut inner = self.inner.lock().unwrap_or_else(|error| error.into_inner());
        if expected_epoch == u64::MAX || self.request_epoch() != expected_epoch {
            return Err(tdigi_core::transmit::text::STOPPED.into());
        }
        if inner.job.is_some() {
            return Err(tdigi_core::transmit::text::BUSY.into());
        }
        // A retry must not renew consent, and a delayed Send must not use a
        // subsequent Arm even when the first one simply timed out.
        let next = expected_epoch + 1;
        if next == u64::MAX
            || self
                .request_epoch
                .compare_exchange(expected_epoch, next, Ordering::AcqRel, Ordering::Acquire)
                .is_err()
        {
            return Err(tdigi_core::transmit::text::STOPPED.into());
        }
        inner.arm = Some((Instant::now() + Duration::from_secs(60), next));
        Ok(())
    }

    pub fn queue(
        &self,
        context: TransmitContext,
        mode: Mode,
        text: &str,
        expected_epoch: u64,
    ) -> Result<()> {
        let TransmitContext {
            mut settings,
            dial_hz,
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
            Some(TransmitPtt::Rigctld { address }) => PttTarget::Rigctld(address.parse()?, dial_hz),
            Some(TransmitPtt::Ic7760) => {
                PttTarget::Ic7760(provider.ok_or(tdigi_core::transmit::text::PTT_UNAVAILABLE)?)
            }
            _ => return Err(tdigi_core::transmit::text::PTT_UNAVAILABLE.into()),
        };
        if !matches!(mode, Mode::Ft8 | Mode::Ft4) {
            return Err(tdigi_core::transmit::text::UNSUPPORTED_MODE.into());
        }
        let message = StandardMessage::parse(text)
            .map_err(|_| tdigi_core::transmit::text::INVALID_MESSAGE)?;
        let (id, cancel) =
            {
                let mut inner = self.inner.lock().unwrap_or_else(|error| error.into_inner());
                if expected_epoch == u64::MAX || self.request_epoch() != expected_epoch {
                    return Err(tdigi_core::transmit::text::STOPPED.into());
                }
                if inner.job.is_some() {
                    return Err(tdigi_core::transmit::text::BUSY.into());
                }
                if !inner.arm.take().is_some_and(|(expiry, epoch)| {
                    expiry > Instant::now() && epoch == expected_epoch
                }) {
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
                (id, cancel)
            };
        let session = self.clone();
        let request = Request {
            settings,
            mode,
            message,
            executable,
            ptt,
            receiver_cancel,
        };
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
            mode,
            message,
            executable,
            ptt,
            receiver_cancel,
        } = request;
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

    fn context(settings: Settings) -> TransmitContext {
        TransmitContext {
            settings,
            dial_hz: 14_074_000,
            provider: None,
            receiver_cancel: Cancel::new(),
            encoder: PathBuf::from("missing"),
        }
    }

    #[test]
    fn disabled_or_missing_hotkey_never_starts_a_job() {
        let session = TxSession::default();
        let mut settings = Settings::default();
        settings.station.call = "K0EDL".into();
        settings.transmit.enabled = true;
        settings.transmit.output_device = "default".into();
        settings.transmit.ptt = Some(TransmitPtt::Rigctld {
            address: "127.0.0.1:4532".into(),
        });
        assert!(
            session
                .queue(
                    context(settings.clone()),
                    Mode::Ft8,
                    "CQ K0EDL OJ11",
                    session.request_epoch(),
                )
                .is_err()
        );
        assert!(!session.status().active);
        session.set_hotkey_ready(true);
        settings.transmit.enabled = false;
        assert!(
            session
                .queue(
                    context(settings),
                    Mode::Ft8,
                    "CQ K0EDL OJ11",
                    session.request_epoch(),
                )
                .is_err()
        );
        assert!(!session.status().active);
    }

    #[test]
    fn arm_requires_consent_and_expires_without_starting_a_job() {
        let session = TxSession::default();
        session.set_hotkey_ready(true);
        let mut settings = Settings::default();
        settings.station.call = "K0EDL".into();
        settings.transmit.enabled = true;
        settings.transmit.output_device = "default".into();
        settings.transmit.ptt = Some(TransmitPtt::Rigctld {
            address: "127.0.0.1:4532".into(),
        });
        assert!(
            session
                .arm(&settings, false, session.request_epoch())
                .is_err()
        );
        assert!(!session.status().armed);
        session
            .arm(&settings, true, session.request_epoch())
            .unwrap();
        assert!(session.status().armed);
        session.inner.lock().unwrap().arm = Some((Instant::now(), session.request_epoch()));
        assert!(!session.status().armed);
        let result = session.queue(
            context(settings.clone()),
            Mode::Ft8,
            "CQ K0EDL OJ11",
            session.request_epoch(),
        );
        assert_eq!(
            result.unwrap_err().to_string(),
            tdigi_core::transmit::text::ARM_REQUIRED
        );
        assert!(!session.status().active);
        session
            .arm(&settings, true, session.request_epoch())
            .unwrap();
        session.stop().unwrap();
        assert!(!session.status().armed);
    }

    #[test]
    fn retried_arm_cannot_renew_expired_consent() {
        let session = TxSession::default();
        session.set_hotkey_ready(true);
        let mut settings = Settings::default();
        settings.transmit.enabled = true;
        settings.station.call = "K0EDL".into();
        let before_confirmation = session.request_epoch();
        session.arm(&settings, true, before_confirmation).unwrap();
        assert!(session.status().armed);
        session.inner.lock().unwrap().arm = Some((Instant::now(), session.request_epoch()));
        assert!(!session.status().armed);

        let retry = session.arm(&settings, true, before_confirmation);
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
        let mut settings = Settings::default();
        settings.station.call = "K0EDL".into();
        settings.transmit.enabled = true;
        settings.transmit.output_device = "default".into();
        settings.transmit.ptt = Some(TransmitPtt::Rigctld {
            address: "127.0.0.1:4532".into(),
        });
        session
            .arm(&settings, true, session.request_epoch())
            .unwrap();
        let first_arm = session.request_epoch();
        session.inner.lock().unwrap().arm = Some((Instant::now(), first_arm));
        assert!(!session.status().armed);
        session
            .arm(&settings, true, session.request_epoch())
            .unwrap();
        let stale = session.queue(context(settings), Mode::Ft8, "CQ K0EDL OJ11", first_arm);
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
        session
            .request_epoch
            .store((1 << 53) + 1, Ordering::Release);
        let before = serde_json::to_value(session.status()).unwrap();
        let observed = before["requestEpoch"].as_str().unwrap();
        assert_eq!(observed, "9007199254740993");
        let mut settings = Settings::default();
        settings.station.call = "K0EDL".into();
        settings.transmit.enabled = true;
        {
            let (_guard, first) = session.request_guard(observed).unwrap();
            session.arm(&settings, true, first).unwrap();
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
        session.arm(&settings, true, fresh).unwrap();
        assert!(session.status().armed);
    }

    #[test]
    fn stop_while_waiting_for_configuration_cancels_arm_and_send() {
        let session = TxSession::default();
        session.set_hotkey_ready(true);
        let mut settings = Settings::default();
        settings.station.call = "K0EDL".into();
        settings.transmit.enabled = true;
        settings.transmit.output_device = "default".into();
        settings.transmit.ptt = Some(TransmitPtt::Rigctld {
            address: "127.0.0.1:4532".into(),
        });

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
            session.arm(&settings, true, stale).unwrap_err().to_string(),
            tdigi_core::transmit::text::STOPPED
        );
        assert!(!session.status().armed);
        assert!(!session.status().active);

        let (_guard, fresh) = session
            .request_guard(&session.status().request_epoch)
            .unwrap();
        session.arm(&settings, true, fresh).unwrap();
        assert!(session.status().armed);
        let queued = session.queue(context(settings), Mode::Ft8, "CQ K0EDL OJ11", stale);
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
        let mut settings = Settings::default();
        settings.station.call = "K0EDL".into();
        settings.transmit.enabled = true;
        settings.transmit.output_device = "default".into();
        settings.transmit.ptt = Some(TransmitPtt::Rigctld {
            address: "127.0.0.1:4532".into(),
        });
        let stale = session.request_epoch();
        session.stop().unwrap();
        let result = session.queue(context(settings), Mode::Ft8, "CQ K0EDL OJ11", stale);
        assert_eq!(
            result.unwrap_err().to_string(),
            tdigi_core::transmit::text::STOPPED
        );
        assert!(!session.status().active);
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
