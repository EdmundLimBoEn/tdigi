//! Manual transmit coordination using independent PTT and audio handles.
use super::safety::{Event, Fault, Machine, State};
use crate::{
    Cancel, Result,
    radio::interfaces::{PttControl, PttKind, TxAudioSink, TxAudioStop},
};
use std::{
    sync::{Arc, Mutex, MutexGuard, mpsc},
    thread,
    time::{Duration, Instant},
};

const RELEASE_TIMEOUT: Duration = Duration::from_millis(500);
const KEY_LEAD: Duration = Duration::from_millis(200);
const MAX_LATENESS: Duration = Duration::from_millis(100);

/// The latest failed release, independent of the fault that started shutdown.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum UnconfirmedOutput {
    Ptt,
    /// PTT release was confirmed, but stopping audio was not.
    Audio,
}

struct Active {
    id: u64,
    cancel: Cancel,
}

#[derive(Default)]
struct Gate {
    unconfirmed: Option<UnconfirmedOutput>,
    machine: Machine,
    active: Option<Active>,
    pending_audio: Option<Arc<dyn TxAudioStop>>,
    generation: u64,
}

impl Gate {
    fn ready_generation(&self) -> Option<u64> {
        (self.machine.state() == State::Ready).then_some(self.generation)
    }
}

struct Shared {
    ptt: Arc<dyn PttControl>,
    gate: Mutex<Gate>,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Gate> {
        self.gate.lock().unwrap_or_else(|error| error.into_inner())
    }

    fn release(&self, gate: &mut Gate) -> Result<()> {
        self.release_with_watchdog(gate, None, Instant::now)
    }

    fn release_with_watchdog(
        &self,
        gate: &mut Gate,
        watchdog_deadline: Option<Instant>,
        now: impl FnOnce() -> Instant,
    ) -> Result<()> {
        let released = self.ptt.release(Instant::now() + RELEASE_TIMEOUT);
        // The watchdog cannot take the gate here. Check at PTT confirmation,
        // before the independent audio stop can consume its own timeout.
        let expired = watchdog_deadline.is_some_and(|deadline| now() >= deadline);
        let audio = match &gate.pending_audio {
            Some(stop) => stop.stop(Instant::now() + RELEASE_TIMEOUT),
            None => Ok(()),
        };
        gate.unconfirmed = match (&released, &audio) {
            (Err(_), _) => Some(UnconfirmedOutput::Ptt),
            (Ok(()), Err(_)) => Some(UnconfirmedOutput::Audio),
            (Ok(()), Ok(())) => None,
        };
        if audio.is_ok() {
            gate.pending_audio = None;
        } else if released.is_ok()
            && !matches!(
                gate.machine.state(),
                State::Releasing(super::safety::AfterRelease::Fault(_))
            )
        {
            gate.machine
                .transition(Event::Failure(Fault::Audio))
                .map_err(|_| "invalid audio failure transition")?;
        }
        let (event, result) = match released.and(audio) {
            Err(error) => (Event::ReleaseFailed, Err(error)),
            Ok(()) if expired => {
                gate.machine
                    .transition(Event::Failure(Fault::Watchdog))
                    .map_err(|_| "invalid release transition")?;
                (
                    Event::Released,
                    Err("The transmit watchdog expired before PTT release was confirmed.".into()),
                )
            }
            Ok(()) => (Event::Released, Ok(())),
        };
        gate.machine
            .transition(event)
            .map_err(|_| "invalid release transition")?;
        // A request preparing its sink outside the gate has no PTT permit
        // to revoke yet. It must not inherit a later enable.
        gate.generation = gate.generation.wrapping_add(1);
        gate.active = None;
        result
    }

    fn fail(&self, id: u64, reason: Fault) {
        let mut gate = self.lock();
        if !gate.active.as_ref().is_some_and(|active| active.id == id) {
            return;
        }
        gate.active.as_ref().unwrap().cancel.cancel();
        let _ = gate.machine.transition(Event::Failure(reason));
        let _ = self.release(&mut gate);
    }
}

pub struct Controller {
    shared: Arc<Shared>,
    watchdog: Duration,
}

impl Controller {
    pub fn new(ptt: Arc<dyn PttControl>, watchdog: Duration) -> Result<Self> {
        if ptt.kind() == PttKind::Vox {
            return Err("VOX requires an independently stoppable audio sink".into());
        }
        if watchdog.is_zero() || watchdog > Duration::from_secs(60) {
            return Err("invalid transmit watchdog".into());
        }
        ptt.release(Instant::now() + RELEASE_TIMEOUT)?;
        Ok(Self {
            shared: Arc::new(Shared {
                ptt,
                gate: Mutex::new(Gate::default()),
            }),
            watchdog,
        })
    }

    pub fn state(&self) -> State {
        self.output_status().0
    }

    /// Read the controller and its release result under one lock. A retry
    /// can change which device needs attention without changing the fault.
    pub fn output_status(&self) -> (State, Option<UnconfirmedOutput>) {
        let gate = self.shared.lock();
        let state = gate.machine.state();
        let warning = match state {
            State::Fault {
                output_stopped: false,
                ..
            } => Some(gate.unconfirmed.unwrap_or(UnconfirmedOutput::Ptt)),
            _ => None,
        };
        (state, warning)
    }

    pub fn enable(&self, settings: &crate::settings::Settings) -> Result<()> {
        if !settings.transmit.enabled {
            return Err("transmit is disabled in settings".into());
        }
        self.shared
            .lock()
            .machine
            .transition(Event::Enable {
                callsign: &settings.station.call,
            })
            .map_err(|_| "transmit cannot be enabled")?;
        Ok(())
    }

    pub fn reset_fault(&self) -> Result<()> {
        self.shared
            .lock()
            .machine
            .transition(Event::Reset)
            .map_err(|_| "transmit fault cannot be reset")?;
        Ok(())
    }

    pub fn stop(&self) -> Result<()> {
        let mut gate = self.shared.lock();
        if let Some(active) = &gate.active {
            active.cancel.cancel();
        }
        gate.machine
            .transition(Event::Stop)
            .map_err(|_| "invalid stop transition")?;
        self.shared.release(&mut gate)
    }

    /// Send one prepared 12 kHz waveform at the given monotonic start time.
    /// The caller maps the chosen UTC slot to `start_at` and must run this off the UI thread.
    pub fn transmit(
        &self,
        sink: &mut dyn TxAudioSink,
        samples: &[f32],
        start_at: Instant,
    ) -> Result<()> {
        self.transmit_with_start_clock(sink, samples, start_at, Instant::now)
    }

    // Only scheduling uses this clock. Transport deadlines, the watchdog
    // and emergency release always use elapsed real time.
    fn transmit_with_start_clock(
        &self,
        sink: &mut dyn TxAudioSink,
        samples: &[f32],
        start_at: Instant,
        now: impl Fn() -> Instant,
    ) -> Result<()> {
        let id = self
            .shared
            .lock()
            .ready_generation()
            .ok_or("transmit is not ready")?;
        if sink.rate_hz() != 12_000
            || samples.is_empty()
            || samples
                .iter()
                .any(|sample| !sample.is_finite() || sample.abs() > 1.0)
            || Duration::from_secs_f64(samples.len() as f64 / 12_000.0) + KEY_LEAD >= self.watchdog
            || start_at > now() + Duration::from_secs(60)
        {
            return Err("invalid transmit waveform or timing".into());
        }
        let audio_stop = sink.stop_handle();
        let (permit, cancel) = {
            let mut gate = self.shared.lock();
            if gate.ready_generation() != Some(id) {
                return Err("transmit cancelled".into());
            }
            let permit = self.shared.ptt.prepare_key()?;
            gate.machine
                .transition(Event::Schedule)
                .map_err(|_| "invalid transmit schedule")?;
            let cancel = Cancel::new();
            gate.active = Some(Active {
                id,
                cancel: cancel.clone(),
            });
            gate.pending_audio = Some(audio_stop);
            (permit, cancel)
        };
        let mut guard = TxGuard {
            shared: self.shared.clone(),
            id,
            sink,
            finished: false,
            reason: Fault::Transport,
        };
        let key_at = start_at.checked_sub(KEY_LEAD).unwrap_or(start_at);
        if !wait_until(key_at, &cancel, &now) || now() > start_at + MAX_LATENESS {
            self.shared.fail(id, Fault::Watchdog);
            return Err("transmit start missed or cancelled".into());
        }
        {
            let mut gate = self.shared.lock();
            if !gate.active.as_ref().is_some_and(|active| active.id == id) {
                return Err("transmit cancelled".into());
            }
            gate.machine
                .transition(Event::BeginKey)
                .map_err(|_| "invalid key transition")?;
        }
        let (done, watch) = mpsc::channel();
        let shared = self.shared.clone();
        let deadline = Instant::now() + self.watchdog;
        thread::spawn(move || {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if watch.recv_timeout(remaining).is_err() {
                shared.fail(id, Fault::Watchdog);
            }
        });
        let result = (|| -> Result<()> {
            self.shared
                .ptt
                .key(permit, deadline.min(Instant::now() + RELEASE_TIMEOUT))?;
            {
                let mut gate = self.shared.lock();
                if !gate.active.as_ref().is_some_and(|active| active.id == id) {
                    return Err("transmit cancelled".into());
                }
                gate.machine
                    .transition(Event::Keyed)
                    .map_err(|_| "invalid keyed transition")?;
            }
            guard.reason = Fault::Audio;
            if !wait_until(start_at, &cancel, &now) || now() > start_at + MAX_LATENESS {
                return Err("transmit start missed or cancelled".into());
            }
            guard.sink.write_audio(samples, &cancel, deadline)?;
            guard.sink.finish(&cancel, deadline)?;
            let mut gate = self.shared.lock();
            if !gate.active.as_ref().is_some_and(|active| active.id == id) {
                return Err("transmit cancelled".into());
            }
            gate.machine
                .transition(Event::AudioFinished)
                .map_err(|_| "invalid audio transition")?;
            self.shared
                .release_with_watchdog(&mut gate, Some(deadline), Instant::now)
        })();
        guard.finished = result.is_ok();
        if result.is_err() {
            self.shared.fail(id, guard.reason);
        }
        let _ = done.send(());
        drop(guard);
        result
    }
}

impl Drop for Controller {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

struct TxGuard<'a> {
    shared: Arc<Shared>,
    id: u64,
    sink: &'a mut dyn TxAudioSink,
    finished: bool,
    reason: Fault,
}

impl Drop for TxGuard<'_> {
    fn drop(&mut self) {
        if !self.finished {
            self.shared.fail(self.id, self.reason);
            let _ = self.sink.abort(Instant::now() + RELEASE_TIMEOUT);
        }
    }
}

fn wait_until(target: Instant, cancel: &Cancel, now: &impl Fn() -> Instant) -> bool {
    loop {
        if cancel.is_cancelled() {
            return false;
        }
        let remaining = target.saturating_duration_since(now());
        if remaining.is_zero() {
            return true;
        }
        thread::sleep(remaining.min(Duration::from_millis(5)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::radio::{
        interfaces::PttPermit,
        loopback::{LoopbackPtt, LoopbackTx},
    };
    use std::sync::atomic::{AtomicBool, Ordering};

    impl Controller {
        fn transmit_on_time(&self, sink: &mut dyn TxAudioSink, samples: &[f32]) -> Result<()> {
            let start = Instant::now();
            self.transmit_with_start_clock(sink, samples, start, || start)
        }
    }

    fn enabled_settings() -> crate::settings::Settings {
        let mut settings = crate::settings::Settings::default();
        settings.transmit.enabled = true;
        settings.station.call = "K0EDL".into();
        settings
    }

    fn simulated_ic7760() -> (
        crate::radio::ic7760::SharedRadio<crate::radio::ic7760::simulator::Simulator>,
        Arc<dyn PttControl>,
    ) {
        use crate::radio::{
            ic7760::{ADDRESS, Ic7760, Ic7760PttProvider, SharedRadio, simulator::Simulator},
            interfaces::PttProvider,
        };
        let radio = SharedRadio::new(Ic7760::new(Simulator::default(), ADDRESS));
        let ptt = Ic7760PttProvider::new(radio.clone(), PttKind::Cat)
            .acquire()
            .unwrap();
        (radio, ptt)
    }

    #[test]
    fn default_settings_cannot_key_ic7760_simulator() {
        let (radio, ptt) = simulated_ic7760();
        let controller = Controller::new(ptt, Duration::from_secs(2)).unwrap();
        let mut settings = crate::settings::Settings::default();
        settings.station.call = "K0EDL".into();
        assert!(controller.enable(&settings).is_err());
        let loopback = LoopbackTx::default();
        let mut sink = loopback.audio_sink(12_000).unwrap();
        assert!(
            controller
                .transmit(&mut sink, &[0.2; 120], Instant::now())
                .is_err()
        );
        assert!(!radio.with_radio(|radio| radio.tx_active()).unwrap());
        assert!(loopback.captured_audio().unwrap().is_empty());
    }

    #[test]
    fn ic7760_simulator_keys_and_unkeys_through_the_coordinator() {
        let (radio, ptt) = simulated_ic7760();
        let controller = Arc::new(Controller::new(ptt, Duration::from_secs(2)).unwrap());
        controller.enable(&enabled_settings()).unwrap();
        let (entered_tx, entered_rx) = mpsc::channel();
        let mut sink = BlockingSink {
            entered: entered_tx,
            aborted: Arc::new(AtomicBool::new(false)),
        };
        let worker = controller.clone();
        let handle = thread::spawn(move || worker.transmit_on_time(&mut sink, &[0.2; 120]));
        entered_rx.recv_timeout(Duration::from_secs(1)).unwrap();
        assert!(radio.with_radio(|radio| radio.tx_active()).unwrap());
        controller.stop().unwrap();
        assert!(!radio.with_radio(|radio| radio.tx_active()).unwrap());
        assert!(handle.join().unwrap().is_err());
    }

    #[test]
    fn ic7760_simulator_watchdog_unkeys_the_radio() {
        let (radio, ptt) = simulated_ic7760();
        let controller = Controller::new(ptt, Duration::from_millis(350)).unwrap();
        controller.enable(&enabled_settings()).unwrap();
        let (entered, _) = mpsc::channel();
        let mut sink = BlockingSink {
            entered,
            aborted: Arc::new(AtomicBool::new(false)),
        };
        assert!(controller.transmit_on_time(&mut sink, &[0.2; 120]).is_err());
        assert!(!radio.with_radio(|radio| radio.tx_active()).unwrap());
        assert_eq!(
            controller.state(),
            State::Fault {
                reason: Fault::Watchdog,
                output_stopped: true
            }
        );
    }

    #[test]
    fn ic7760_transport_error_after_key_sends_best_effort_off() {
        use crate::radio::ic7760::{
            ADDRESS, Ic7760, Ic7760PttProvider, PttTransport, SharedRadio, Transport,
            simulator::Simulator,
        };
        use crate::radio::interfaces::PttProvider;
        struct LostReply {
            simulator: Arc<Mutex<Simulator>>,
            fail_read: bool,
        }
        impl Transport for LostReply {
            fn write_frame(&mut self, bytes: &[u8], deadline: Instant) -> Result<()> {
                self.simulator
                    .lock()
                    .unwrap()
                    .write_frame(bytes, deadline)?;
                if bytes.windows(3).any(|window| window == [0x1c, 0x00, 0x01]) {
                    self.fail_read = true;
                }
                Ok(())
            }
            fn read_byte(&mut self, deadline: Instant) -> Result<Option<u8>> {
                if std::mem::take(&mut self.fail_read) {
                    return Err("simulated lost reply".into());
                }
                self.simulator.lock().unwrap().read_byte(deadline)
            }
        }
        impl PttTransport for LostReply {
            fn set_line(&mut self, kind: PttKind, enabled: bool) -> Result<()> {
                self.simulator.lock().unwrap().set_line(kind, enabled)
            }
        }
        let simulator = Arc::new(Mutex::new(Simulator::default()));
        let transport = LostReply {
            simulator: simulator.clone(),
            fail_read: false,
        };
        let shared = SharedRadio::new(Ic7760::new(transport, ADDRESS));
        let ptt = Ic7760PttProvider::new(shared, PttKind::Cat)
            .acquire()
            .unwrap();
        let controller = Controller::new(ptt, Duration::from_secs(2)).unwrap();
        controller.enable(&enabled_settings()).unwrap();
        let loopback = LoopbackTx::default();
        let mut sink = loopback.audio_sink(12_000).unwrap();
        assert!(controller.transmit_on_time(&mut sink, &[0.2; 120]).is_err());
        assert!(!simulator.lock().unwrap().tx());
        assert!(loopback.captured_audio().unwrap().is_empty());
        assert!(matches!(
            controller.state(),
            State::Fault {
                output_stopped: false,
                ..
            }
        ));
    }

    struct BlockingSink {
        entered: mpsc::Sender<()>,
        aborted: Arc<AtomicBool>,
    }

    struct TestAudioStop(Arc<AtomicBool>);

    impl TxAudioStop for TestAudioStop {
        fn stop(&self, _: Instant) -> Result<()> {
            self.0.store(true, Ordering::SeqCst);
            Ok(())
        }
    }

    struct FlakyAudioStop(AtomicBool);

    impl TxAudioStop for FlakyAudioStop {
        fn stop(&self, _: Instant) -> Result<()> {
            if self.0.load(Ordering::SeqCst) {
                return Err("audio output state unknown".into());
            }
            Ok(())
        }
    }

    struct StopFailureSink {
        entered: mpsc::Sender<()>,
        stop: Arc<FlakyAudioStop>,
    }

    struct UnresponsiveSink {
        entered: mpsc::Sender<()>,
        unblock: mpsc::Receiver<()>,
        stopped: Arc<AtomicBool>,
    }

    impl TxAudioSink for UnresponsiveSink {
        fn rate_hz(&self) -> u32 {
            12_000
        }
        fn stop_handle(&self) -> Arc<dyn TxAudioStop> {
            Arc::new(TestAudioStop(self.stopped.clone()))
        }
        fn write_audio(&mut self, _: &[f32], _: &Cancel, _: Instant) -> Result<()> {
            let _ = self.entered.send(());
            self.unblock.recv_timeout(Duration::from_secs(2))?;
            Err("late write".into())
        }
        fn finish(&mut self, _: &Cancel, _: Instant) -> Result<()> {
            Ok(())
        }
        fn abort(&mut self, _: Instant) -> Result<()> {
            Ok(())
        }
    }

    impl TxAudioSink for StopFailureSink {
        fn rate_hz(&self) -> u32 {
            12_000
        }
        fn stop_handle(&self) -> Arc<dyn TxAudioStop> {
            self.stop.clone()
        }
        fn write_audio(&mut self, _: &[f32], cancel: &Cancel, _: Instant) -> Result<()> {
            let _ = self.entered.send(());
            while !cancel.is_cancelled() {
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

    impl TxAudioSink for BlockingSink {
        fn rate_hz(&self) -> u32 {
            12_000
        }
        fn stop_handle(&self) -> Arc<dyn TxAudioStop> {
            Arc::new(TestAudioStop(self.aborted.clone()))
        }
        fn write_audio(&mut self, _: &[f32], cancel: &Cancel, deadline: Instant) -> Result<()> {
            let _ = self.entered.send(());
            while !cancel.is_cancelled() && Instant::now() < deadline + Duration::from_secs(1) {
                thread::sleep(Duration::from_millis(2));
            }
            Err("sink interrupted".into())
        }
        fn finish(&mut self, _: &Cancel, _: Instant) -> Result<()> {
            Ok(())
        }
        fn abort(&mut self, _: Instant) -> Result<()> {
            self.aborted.store(true, Ordering::SeqCst);
            Ok(())
        }
    }

    struct FailingRelease {
        ptt: LoopbackPtt,
        fail: AtomicBool,
    }

    struct FailingKey(LoopbackPtt);

    impl PttControl for FailingKey {
        fn kind(&self) -> PttKind {
            self.0.kind()
        }
        fn prepare_key(&self) -> Result<PttPermit> {
            self.0.prepare_key()
        }
        fn key(&self, permit: PttPermit, deadline: Instant) -> Result<()> {
            self.0.key(permit, deadline)?;
            Err("key response lost".into())
        }
        fn release(&self, deadline: Instant) -> Result<()> {
            self.0.release(deadline)
        }
    }

    impl PttControl for FailingRelease {
        fn kind(&self) -> PttKind {
            self.ptt.kind()
        }
        fn prepare_key(&self) -> Result<PttPermit> {
            self.ptt.prepare_key()
        }
        fn key(&self, permit: PttPermit, deadline: Instant) -> Result<()> {
            self.ptt.key(permit, deadline)
        }
        fn release(&self, deadline: Instant) -> Result<()> {
            self.ptt.release(deadline)?;
            if self.fail.load(Ordering::SeqCst) {
                return Err("unconfirmed release".into());
            }
            Ok(())
        }
    }

    struct PanicSink {
        radio: LoopbackTx,
        stopped: Arc<AtomicBool>,
        aborted: bool,
    }

    struct DelayedKey {
        ptt: LoopbackPtt,
        entered: mpsc::Sender<()>,
        proceed: Mutex<mpsc::Receiver<()>>,
    }

    impl PttControl for DelayedKey {
        fn kind(&self) -> PttKind {
            self.ptt.kind()
        }
        fn prepare_key(&self) -> Result<PttPermit> {
            self.ptt.prepare_key()
        }
        fn key(&self, permit: PttPermit, deadline: Instant) -> Result<()> {
            let _ = self.entered.send(());
            self.proceed
                .lock()
                .unwrap()
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))?;
            self.ptt.key(permit, deadline)
        }
        fn release(&self, deadline: Instant) -> Result<()> {
            self.ptt.release(deadline)
        }
    }

    impl TxAudioSink for PanicSink {
        fn rate_hz(&self) -> u32 {
            12_000
        }
        fn stop_handle(&self) -> Arc<dyn TxAudioStop> {
            Arc::new(TestAudioStop(self.stopped.clone()))
        }
        fn write_audio(&mut self, _: &[f32], _: &Cancel, _: Instant) -> Result<()> {
            assert!(self.radio.is_keyed());
            panic!("sink panic")
        }
        fn finish(&mut self, _: &Cancel, _: Instant) -> Result<()> {
            Ok(())
        }
        fn abort(&mut self, _: Instant) -> Result<()> {
            self.aborted = true;
            Ok(())
        }
    }

    #[test]
    fn default_config_cannot_key_or_deliver_audio() {
        let radio = LoopbackTx::default();
        let controller = Controller::new(Arc::new(radio.ptt()), Duration::from_secs(1)).unwrap();
        let mut settings = crate::settings::Settings::default();
        settings.station.call = "K0EDL".into();
        assert!(!settings.transmit.enabled);
        assert!(controller.enable(&settings).is_err());
        let mut sink = radio.audio_sink(12_000).unwrap();
        assert!(
            controller
                .transmit(&mut sink, &[0.2; 120], Instant::now())
                .is_err()
        );
        assert!(!radio.is_keyed());
        assert!(radio.captured_audio().unwrap().is_empty());
        assert_eq!(controller.state(), State::Disabled);
    }

    #[test]
    fn manual_transmission_requires_enable_and_releases_after_drain() {
        let radio = LoopbackTx::default();
        let controller = Controller::new(Arc::new(radio.ptt()), Duration::from_secs(1)).unwrap();
        let mut sink = radio.audio_sink(12_000).unwrap();
        let audio = [0.25; 120];
        assert!(
            controller
                .transmit(&mut sink, &audio, Instant::now())
                .is_err()
        );
        assert!(
            controller
                .enable(&crate::settings::Settings::default())
                .is_err()
        );
        let mut missing_call = enabled_settings();
        missing_call.station.call.clear();
        assert!(controller.enable(&missing_call).is_err());
        controller.enable(&enabled_settings()).unwrap();
        controller.transmit_on_time(&mut sink, &audio).unwrap();
        assert_eq!(radio.captured_audio().unwrap(), audio);
        assert!(!radio.is_keyed());
        assert_eq!(controller.state(), State::Ready);
    }

    #[test]
    fn stop_during_preparation_invalidates_the_request_even_after_reenable() {
        struct PreparingSink {
            inner: crate::radio::loopback::LoopbackAudioSink,
            entered: mpsc::Sender<()>,
            resume: mpsc::Receiver<()>,
            block_at_rate: bool,
        }
        impl PreparingSink {
            fn pause(&self) {
                self.entered.send(()).unwrap();
                self.resume.recv_timeout(Duration::from_secs(5)).unwrap();
            }
        }
        impl TxAudioSink for PreparingSink {
            fn rate_hz(&self) -> u32 {
                if self.block_at_rate {
                    self.pause();
                }
                self.inner.rate_hz()
            }
            fn stop_handle(&self) -> Arc<dyn TxAudioStop> {
                if !self.block_at_rate {
                    self.pause();
                }
                self.inner.stop_handle()
            }
            fn write_audio(
                &mut self,
                pcm: &[f32],
                cancel: &Cancel,
                deadline: Instant,
            ) -> Result<()> {
                self.inner.write_audio(pcm, cancel, deadline)
            }
            fn finish(&mut self, cancel: &Cancel, deadline: Instant) -> Result<()> {
                self.inner.finish(cancel, deadline)
            }
            fn abort(&mut self, deadline: Instant) -> Result<()> {
                self.inner.abort(deadline)
            }
        }
        for block_at_rate in [false, true] {
            let radio = LoopbackTx::default();
            let controller =
                Controller::new(Arc::new(radio.ptt()), Duration::from_secs(2)).unwrap();
            controller.enable(&enabled_settings()).unwrap();
            let (entered, wait) = mpsc::channel();
            let (proceed, resume) = mpsc::channel();
            let mut sink = PreparingSink {
                inner: radio.audio_sink(12_000).unwrap(),
                entered,
                resume,
                block_at_rate,
            };
            thread::scope(|scope| {
                let worker = scope.spawn(|| controller.transmit_on_time(&mut sink, &[0.1; 120]));
                wait.recv_timeout(Duration::from_secs(5)).unwrap();
                controller.stop().unwrap();
                controller.enable(&enabled_settings()).unwrap();
                let permit = radio.ptt().prepare_key().unwrap();
                proceed.send(()).unwrap();
                let error = worker.join().unwrap().unwrap_err();
                assert_eq!(error.to_string(), "transmit cancelled");
                assert!(radio.captured_audio().unwrap().is_empty());
                assert!(!radio.is_keyed());
                assert_eq!(radio.ptt().prepare_key().unwrap(), permit);
                assert_eq!(controller.state(), State::Ready);
            });

            let mut fresh = radio.audio_sink(12_000).unwrap();
            controller
                .transmit_on_time(&mut fresh, &[0.2; 120])
                .unwrap();
            assert_eq!(radio.captured_audio().unwrap(), [0.2; 120]);
            assert!(!radio.is_keyed());
            assert_eq!(controller.state(), State::Ready);
        }
    }

    #[test]
    fn stop_releases_while_audio_write_is_blocked() {
        let radio = LoopbackTx::default();
        let controller =
            Arc::new(Controller::new(Arc::new(radio.ptt()), Duration::from_secs(2)).unwrap());
        controller.enable(&enabled_settings()).unwrap();
        let (entered_tx, entered_rx) = mpsc::channel();
        let aborted = Arc::new(AtomicBool::new(false));
        let mut sink = BlockingSink {
            entered: entered_tx,
            aborted: aborted.clone(),
        };
        let worker = controller.clone();
        let handle = thread::spawn(move || worker.transmit_on_time(&mut sink, &[0.2; 120]));
        entered_rx.recv_timeout(Duration::from_secs(1)).unwrap();
        assert!(radio.is_keyed());
        controller.stop().unwrap();
        assert!(!radio.is_keyed());
        assert!(aborted.load(Ordering::SeqCst));
        assert!(handle.join().unwrap().is_err());
        assert_eq!(controller.state(), State::Disabled);
    }

    #[test]
    fn stop_mutes_audio_without_waiting_for_a_stalled_write() {
        let radio = LoopbackTx::default();
        let controller =
            Arc::new(Controller::new(Arc::new(radio.ptt()), Duration::from_secs(2)).unwrap());
        controller.enable(&enabled_settings()).unwrap();
        let (entered, ready) = mpsc::channel();
        let (unblock, wait) = mpsc::channel();
        let stopped = Arc::new(AtomicBool::new(false));
        let mut sink = UnresponsiveSink {
            entered,
            unblock: wait,
            stopped: stopped.clone(),
        };
        let worker = controller.clone();
        let handle = thread::spawn(move || worker.transmit_on_time(&mut sink, &[0.2; 120]));
        ready.recv_timeout(Duration::from_secs(1)).unwrap();
        assert!(radio.is_keyed());
        controller.stop().unwrap();
        assert!(!radio.is_keyed());
        assert!(stopped.load(Ordering::SeqCst));
        assert!(!handle.is_finished());
        unblock.send(()).unwrap();
        assert!(handle.join().unwrap().is_err());
    }

    #[test]
    fn watchdog_releases_stalled_audio_and_requires_fault_reset() {
        let radio = LoopbackTx::default();
        let controller =
            Controller::new(Arc::new(radio.ptt()), Duration::from_millis(350)).unwrap();
        controller.enable(&enabled_settings()).unwrap();
        let (entered, _) = mpsc::channel();
        let aborted = Arc::new(AtomicBool::new(false));
        let mut sink = BlockingSink {
            entered,
            aborted: aborted.clone(),
        };
        assert!(controller.transmit_on_time(&mut sink, &[0.1; 120]).is_err());
        assert!(!radio.is_keyed());
        assert!(aborted.load(Ordering::SeqCst));
        assert_eq!(
            controller.state(),
            State::Fault {
                reason: Fault::Watchdog,
                output_stopped: true
            }
        );
        assert!(controller.enable(&enabled_settings()).is_err());
        controller.reset_fault().unwrap();
        assert_eq!(controller.state(), State::Disabled);
    }

    #[test]
    fn failed_release_is_not_reported_as_safe() {
        let radio = LoopbackTx::default();
        let ptt = Arc::new(FailingRelease {
            ptt: radio.ptt(),
            fail: AtomicBool::new(false),
        });
        let controller = Controller::new(ptt.clone(), Duration::from_secs(1)).unwrap();
        controller.enable(&enabled_settings()).unwrap();
        ptt.fail.store(true, Ordering::SeqCst);
        assert!(controller.stop().is_err());
        assert_eq!(
            controller.state(),
            State::Fault {
                reason: Fault::Transport,
                output_stopped: false
            }
        );
        assert!(controller.reset_fault().is_err());
        ptt.fail.store(false, Ordering::SeqCst);
        controller.stop().unwrap();
        controller.reset_fault().unwrap();
        assert_eq!(controller.state(), State::Disabled);
    }

    fn drained_gate(controller: &Controller, stop: Arc<dyn TxAudioStop>) -> MutexGuard<'_, Gate> {
        controller.enable(&enabled_settings()).unwrap();
        let mut gate = controller.shared.lock();
        for event in [
            Event::Schedule,
            Event::BeginKey,
            Event::Keyed,
            Event::AudioFinished,
        ] {
            gate.machine.transition(event).unwrap();
        }
        gate.active = Some(Active {
            id: 1,
            cancel: Cancel::new(),
        });
        gate.pending_audio = Some(stop);
        gate
    }

    #[test]
    fn watchdog_checks_ptt_confirmation_before_audio_stop() {
        let watchdog = Duration::from_millis(250);
        let start = Instant::now();
        let deadline = start + watchdog;
        for elapsed in [
            watchdog - Duration::from_nanos(1),
            watchdog,
            Duration::from_millis(380),
        ] {
            let radio = LoopbackTx::default();
            let controller = Controller::new(Arc::new(radio.ptt()), watchdog).unwrap();
            let stopped = Arc::new(AtomicBool::new(false));
            let mut gate = drained_gate(&controller, Arc::new(TestAudioStop(stopped.clone())));
            let permit = radio.ptt().prepare_key().unwrap();
            let result = controller
                .shared
                .release_with_watchdog(&mut gate, Some(deadline), || {
                    assert_ne!(radio.ptt().prepare_key().unwrap(), permit);
                    assert!(!stopped.load(Ordering::SeqCst));
                    start + elapsed
                });
            assert!(stopped.load(Ordering::SeqCst));
            assert!(gate.active.is_none());
            assert!(gate.pending_audio.is_none());
            drop(gate);
            if elapsed < watchdog {
                result.unwrap();
                assert_eq!(controller.state(), State::Ready);
            } else {
                assert!(result.unwrap_err().to_string().contains("watchdog"));
                assert_eq!(
                    controller.state(),
                    State::Fault {
                        reason: Fault::Watchdog,
                        output_stopped: true
                    }
                );
                assert!(controller.enable(&enabled_settings()).is_err());
                controller.reset_fault().unwrap();
                assert_eq!(controller.state(), State::Disabled);
            }
        }
    }

    #[test]
    fn unconfirmed_output_takes_priority_over_watchdog_expiry() {
        for (fail_ptt, fail_audio) in [(true, false), (false, true), (true, true)] {
            let radio = LoopbackTx::default();
            let ptt = Arc::new(FailingRelease {
                ptt: radio.ptt(),
                fail: AtomicBool::new(false),
            });
            let controller = Controller::new(ptt.clone(), Duration::from_secs(1)).unwrap();
            let stop = Arc::new(FlakyAudioStop(AtomicBool::new(fail_audio)));
            let mut gate = drained_gate(&controller, stop);
            ptt.fail.store(fail_ptt, Ordering::SeqCst);
            let result = controller.shared.release_with_watchdog(
                &mut gate,
                Some(Instant::now()),
                Instant::now,
            );
            assert_eq!(gate.pending_audio.is_some(), fail_audio);
            drop(gate);
            let (reason, error) = if fail_ptt {
                (Fault::Transport, "unconfirmed release")
            } else {
                (Fault::Audio, "audio output state unknown")
            };
            assert_eq!(result.unwrap_err().to_string(), error);
            assert_eq!(
                controller.state(),
                State::Fault {
                    reason,
                    output_stopped: false
                }
            );
            assert!(controller.reset_fault().is_err());
        }
    }

    #[test]
    fn failed_audio_stop_is_not_reset_until_retry_succeeds() {
        let radio = LoopbackTx::default();
        let ptt = Arc::new(FailingRelease {
            ptt: radio.ptt(),
            fail: AtomicBool::new(false),
        });
        let controller = Arc::new(Controller::new(ptt.clone(), Duration::from_secs(2)).unwrap());
        controller.enable(&enabled_settings()).unwrap();
        let stop = Arc::new(FlakyAudioStop(AtomicBool::new(true)));
        let (entered, ready) = mpsc::channel();
        let mut sink = StopFailureSink {
            entered,
            stop: stop.clone(),
        };
        let worker = controller.clone();
        let handle = thread::spawn(move || worker.transmit_on_time(&mut sink, &[0.2; 120]));
        ready.recv_timeout(Duration::from_secs(1)).unwrap();
        assert!(controller.stop().is_err());
        assert!(!radio.is_keyed());
        assert_eq!(controller.output_status().1, Some(UnconfirmedOutput::Audio));
        assert_eq!(
            controller.state(),
            State::Fault {
                reason: Fault::Audio,
                output_stopped: false
            }
        );
        assert!(controller.reset_fault().is_err());
        assert!(handle.join().unwrap().is_err());
        let first_fault = controller.state();
        for (fail_ptt, output, error) in [
            (true, UnconfirmedOutput::Ptt, "unconfirmed release"),
            (
                false,
                UnconfirmedOutput::Audio,
                "audio output state unknown",
            ),
        ] {
            ptt.fail.store(fail_ptt, Ordering::SeqCst);
            assert_eq!(controller.stop().unwrap_err().to_string(), error);
            assert_eq!(controller.output_status().1, Some(output));
            assert_eq!(controller.state(), first_fault);
            assert!(controller.reset_fault().is_err());
        }
        stop.0.store(false, Ordering::SeqCst);
        controller.stop().unwrap();
        assert_eq!(controller.output_status().1, None);
        controller.reset_fault().unwrap();
        assert_eq!(controller.state(), State::Disabled);
    }

    #[test]
    fn key_failure_after_physical_key_still_releases() {
        let radio = LoopbackTx::default();
        let controller =
            Controller::new(Arc::new(FailingKey(radio.ptt())), Duration::from_secs(1)).unwrap();
        controller.enable(&enabled_settings()).unwrap();
        let mut sink = radio.audio_sink(12_000).unwrap();
        assert!(controller.transmit_on_time(&mut sink, &[0.2; 120]).is_err());
        assert!(!radio.is_keyed());
        assert!(radio.captured_audio().unwrap().is_empty());
        assert_eq!(
            controller.state(),
            State::Fault {
                reason: Fault::Transport,
                output_stopped: true
            }
        );
    }

    #[test]
    fn missing_the_start_after_keying_releases_without_audio() {
        let radio = LoopbackTx::default();
        let controller = Controller::new(Arc::new(radio.ptt()), Duration::from_secs(1)).unwrap();
        controller.enable(&enabled_settings()).unwrap();
        let mut sink = radio.audio_sink(12_000).unwrap();
        let start = Instant::now();
        let result = controller.transmit_with_start_clock(&mut sink, &[0.2; 120], start, || {
            if radio.is_keyed() {
                start + MAX_LATENESS + Duration::from_nanos(1)
            } else {
                start
            }
        });
        assert!(result.unwrap_err().to_string().contains("start missed"));
        assert!(!radio.is_keyed());
        assert!(radio.captured_audio().unwrap().is_empty());
        assert!(matches!(
            controller.state(),
            State::Fault {
                output_stopped: true,
                ..
            }
        ));
    }

    #[test]
    fn panic_releases_ptt_and_aborts_audio() {
        let radio = LoopbackTx::default();
        let controller = Controller::new(Arc::new(radio.ptt()), Duration::from_secs(1)).unwrap();
        controller.enable(&enabled_settings()).unwrap();
        let mut sink = PanicSink {
            radio: radio.clone(),
            stopped: Arc::default(),
            aborted: false,
        };
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            controller.transmit_on_time(&mut sink, &[0.2; 120])
        }));
        let panic = result.expect_err("audio sink did not panic");
        assert_eq!(panic.downcast_ref::<&str>(), Some(&"sink panic"));
        assert!(!radio.is_keyed());
        assert!(sink.stopped.load(Ordering::SeqCst));
        assert!(sink.aborted);
        assert!(matches!(
            controller.state(),
            State::Fault {
                output_stopped: true,
                ..
            }
        ));
    }

    #[test]
    fn stop_invalidates_a_delayed_key_before_it_can_reassert_ptt() {
        let radio = LoopbackTx::default();
        let (entered_tx, entered_rx) = mpsc::channel();
        let (proceed_tx, proceed_rx) = mpsc::channel();
        let ptt = DelayedKey {
            ptt: radio.ptt(),
            entered: entered_tx,
            proceed: Mutex::new(proceed_rx),
        };
        let controller = Arc::new(Controller::new(Arc::new(ptt), Duration::from_secs(1)).unwrap());
        controller.enable(&enabled_settings()).unwrap();
        let worker = controller.clone();
        let mut sink = radio.audio_sink(12_000).unwrap();
        let handle = thread::spawn(move || worker.transmit_on_time(&mut sink, &[0.2; 120]));
        entered_rx.recv_timeout(Duration::from_secs(1)).unwrap();
        controller.stop().unwrap();
        proceed_tx.send(()).unwrap();
        assert!(handle.join().unwrap().is_err());
        assert!(!radio.is_keyed());
        assert!(radio.captured_audio().unwrap().is_empty());
        assert_eq!(controller.state(), State::Disabled);
    }
}
