use super::{CentreRetune, EventSender, SessionEvent};
use crate::{
    Cancel, Result,
    listen::{AudioSink, AudioSinkStats, Demodulator, ListenMode, VfoPlan},
    radio::{
        CentreProvenance, RetuneOutcome, RfFootprint, TuningCapability, plan_center, slice_usable,
        usable_half_width,
    },
    source::{IqBlock, IqSource, SourceInfo},
    spectrum::{ScopeView, SpectrumMapping, ZoomSpectrum},
};
use serde::Serialize;
use std::{
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicU64, Ordering::Relaxed},
        mpsc,
    },
    time::{Duration, Instant},
};

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VfoState {
    pub receiver_id: String,
    pub session_id: u64,
    pub vfo_id: String,
    pub revision: u64,
    pub rf_epoch: u64,
    pub enabled: bool,
    pub plan: VfoPlan,
    pub phase: &'static str,
    pub error: Option<String>,
    pub tuning_capability: &'static str,
    pub center_hz: i64,
    pub rate_hz: u32,
    pub requested_center_hz: Option<i64>,
    pub centre_verified: bool,
    pub output_rate_hz: Option<u32>,
    pub audio_stats: Option<AudioSinkStats>,
    pub zoom_drops: u64,
    pub monitor_drops: u64,
    /// Full audio tap only, excluding stale blocks discarded on retune.
    pub monitor_overflows: u64,
    pub pcm_write_drops: u64,
    pub intentional_discard_samples: u64,
    pub scope_view: ScopeView,
}

#[derive(Clone, Default)]
pub struct MonitorControl(Arc<Mutex<Requests>>);

type Discover = Box<dyn FnOnce(&Cancel) -> Result<std::path::PathBuf> + Send>;

pub(super) enum BandDecoder {
    Selected(Option<std::path::PathBuf>),
    Discover(Discover),
}

#[derive(Default)]
struct Requests {
    band: Option<(CentreRetune, BandDecoder)>,
    listen: Option<ListenCommand>,
    view: Option<(ScopeView, Option<u64>)>,
}

#[derive(Clone, Copy)]
enum Silence {
    Off,
    Mute,
}

struct ListenCommand {
    revision: u64,
    enabled: bool,
    plan: VfoPlan,
    coordinates: Option<(u64, Option<u64>)>,
    last_off: u64,
    last_mute: u64,
}

impl Requests {
    fn queue_listen(
        &mut self,
        revision: u64,
        enabled: bool,
        plan: VfoPlan,
        coordinates: Option<(u64, Option<u64>)>,
    ) {
        let pending = self.listen.as_ref();
        if pending.is_some_and(|cmd| revision <= cmd.revision) {
            return;
        }
        // Coalesce tunes but preserve silence if the latest tune is rejected.
        self.listen = Some(ListenCommand {
            revision,
            enabled,
            plan,
            coordinates,
            last_off: if enabled {
                pending.map_or(0, |cmd| cmd.last_off)
            } else {
                revision
            },
            last_mute: if plan.volume == 0.0 {
                revision
            } else {
                pending.map_or(0, |cmd| cmd.last_mute)
            },
        });
    }

    fn take_listen(&mut self, seen: &mut u64) -> Option<(ListenCommand, Option<Silence>)> {
        let cmd = self.listen.take().filter(|cmd| cmd.revision > *seen)?;
        let silence = if cmd.last_off > *seen {
            Some(Silence::Off)
        } else if cmd.last_mute > *seen {
            Some(Silence::Mute)
        } else {
            None
        };
        *seen = cmd.revision;
        Some((cmd, silence))
    }
}

impl MonitorControl {
    pub fn retune_band(&self, request: CentreRetune) {
        self.retune_band_with_decoder(request, None);
    }
    pub fn retune_band_with_decoder(
        &self,
        request: CentreRetune,
        path: Option<std::path::PathBuf>,
    ) {
        self.0.lock().unwrap().band = Some((request, BandDecoder::Selected(path)));
    }

    /// Discover and launch-probe a decoder on the capture worker before retuning.
    /// The callback must return the qualified executable, or an error to reject the band.
    pub fn retune_band_with_discovery(
        &self,
        request: CentreRetune,
        discover: impl FnOnce(&Cancel) -> Result<std::path::PathBuf> + Send + 'static,
    ) {
        self.0.lock().unwrap().band = Some((request, BandDecoder::Discover(Box::new(discover))));
    }

    pub fn listen(&self, revision: u64, enabled: bool, plan: VfoPlan) {
        self.0
            .lock()
            .unwrap()
            .queue_listen(revision, enabled, plan, None);
    }
    pub fn view(&self, view: ScopeView) {
        self.0.lock().unwrap().view = Some((view, None));
    }
    pub fn listen_at(
        &self,
        revision: u64,
        enabled: bool,
        plan: VfoPlan,
        epoch: u64,
        view_revision: Option<u64>,
    ) {
        self.0
            .lock()
            .unwrap()
            .queue_listen(revision, enabled, plan, Some((epoch, view_revision)));
    }
    pub fn view_at(&self, view: ScopeView, epoch: u64) {
        self.0.lock().unwrap().view = Some((view, Some(epoch)));
    }
}

pub type SinkFactory = Box<dyn FnMut() -> Result<Box<dyn AudioSink>> + Send>;
pub type ViewObserver<'a> =
    dyn FnMut(SourceInfo, u64, ScopeView, SpectrumMapping, Vec<u8>) + Send + 'a;

pub struct Monitor<'a> {
    pub control: MonitorControl,
    pub state: VfoState,
    pub view: ScopeView,
    pub sink: SinkFactory,
    /// Deterministic offline null/WAV verification only; never enabled for speaker/live output.
    pub offline_drain: bool,
    pub observer: Box<ViewObserver<'a>>,
}

impl VfoState {
    // Obsolete coordinates can silence the current plan, never tune or enable it.
    fn apply_silence(&mut self, request: Silence) {
        match request {
            Silence::Off => {
                self.enabled = false;
                self.phase = "disabled";
            }
            Silence::Mute => {
                self.plan.volume = 0.0;
                self.phase = if self.enabled { "tuning" } else { "disabled" };
            }
        }
        self.error = None;
        self.audio_stats = None;
        self.output_rate_hz = None;
    }

    pub fn initial(source: &dyn IqSource, session_id: u64, dial_hz: i64) -> Self {
        let info = source.info();
        Self {
            receiver_id: "default".into(),
            session_id,
            vfo_id: "listen".into(),
            revision: 0,
            rf_epoch: 0,
            enabled: false,
            plan: VfoPlan::new(
                dial_hz,
                if source.lower_sideband() {
                    ListenMode::Lsb
                } else {
                    ListenMode::Usb
                },
            ),
            phase: "disabled",
            error: None,
            tuning_capability: match source.tuning_capability() {
                TuningCapability::Fixed => "fixed",
                TuningCapability::RequestedOnly(_) => "requestedOnly",
                TuningCapability::Verified(_) => "verified",
            },
            center_hz: info.rf_center_hz,
            rate_hz: info.rate_hz,
            requested_center_hz: None,
            centre_verified: source.centre_provenance() == CentreProvenance::Verified,
            output_rate_hz: None,
            audio_stats: None,
            zoom_drops: 0,
            monitor_drops: 0,
            monitor_overflows: 0,
            pcm_write_drops: 0,
            intentional_discard_samples: 0,
            scope_view: ScopeView::full(info.rf_center_hz, info.rate_hz),
        }
    }
}

#[derive(Clone)]
struct Stamped {
    block: Arc<IqBlock>,
    info: SourceInfo,
    state: VfoState,
    view: ScopeView,
}

struct Tap {
    tx: mpsc::SyncSender<(u64, Stamped)>,
    loss: Arc<AtomicU64>,
}
impl Tap {
    fn offer(&self, block: Stamped, offline: bool) {
        if offline {
            let _ = self.tx.send((self.loss.load(Relaxed), block));
            return;
        }
        let generation = self.loss.load(Relaxed);
        if matches!(
            self.tx.try_send((generation, block)),
            Err(mpsc::TrySendError::Full(_))
        ) {
            self.loss.fetch_add(1, Relaxed);
        }
    }
}

fn tap(capacity: usize) -> (Tap, mpsc::Receiver<(u64, Stamped)>, Arc<AtomicU64>) {
    let (tx, rx) = mpsc::sync_channel(capacity);
    let loss = Arc::new(AtomicU64::new(0));
    (
        Tap {
            tx,
            loss: Arc::clone(&loss),
        },
        rx,
        loss,
    )
}

pub(super) struct Runtime {
    control: MonitorControl,
    // Band changes advance the published VFO revision independently of operator input.
    listen_revision: u64,
    end_revision: Arc<OnceLock<u64>>,
    pub state: VfoState,
    view: ScopeView,
    audio: Tap,
    audio_discards: Arc<AtomicU64>,
    scope: Tap,
    // A revision invalidates queued data, even when no more IQ arrives.
    current: Arc<Mutex<(VfoState, ScopeView)>>,
    pace: Option<(Instant, u64)>,
    offline_drain: bool,
}

impl Runtime {
    pub(super) fn start<'scope, 'env>(
        config: Monitor<'env>,
        scope: &'scope std::thread::Scope<'scope, 'env>,
        tx: EventSender<'scope>,
        cancel: &'scope Cancel,
    ) -> Self {
        // A single RTL transfer can fill eight reads before the worker runs.
        // Allow a second transfer while the first is being demodulated.
        let (audio, audio_rx, audio_loss) = tap(16);
        let (zoom, zoom_rx, zoom_loss) = tap(8);
        let current = Arc::new(Mutex::new((config.state.clone(), config.view)));
        let audio_current = Arc::clone(&current);
        let audio_zoom_loss = Arc::clone(&zoom_loss);
        let zoom_current = Arc::clone(&current);
        let audio_discards = Arc::new(AtomicU64::new(0));
        let discarded = Arc::clone(&audio_discards);
        let end_revision = Arc::new(OnceLock::new());
        let audio_end = Arc::clone(&end_revision);
        let control = config.control.clone();
        let mut factory = config.sink;
        scope.spawn(move || {
            let _cancel_on_panic = crate::CancelOnPanic(cancel);
            let mut sink: Option<Box<dyn AudioSink>> = None;
            let mut dsp: Option<Demodulator> = None;
            let mut previous = None;
            let mut pcm_epoch = 0;
            let mut failure: Option<(u64, u64, String, Option<AudioSinkStats>)> = None;
            let report_failure = |mut state: VfoState, error: String, stats| {
                state.monitor_overflows = audio_loss.load(Relaxed);
                state.monitor_drops = state.monitor_overflows + discarded.fetch_add(1, Relaxed) + 1;
                state.phase = "audioUnavailable";
                state.error = Some(error);
                state.audio_stats = stats;
                let _ = tx.send(SessionEvent::VfoState(state));
            };
            let still_current = |previous| {
                let state = &audio_current.lock().unwrap().0;
                let key = (state.rf_epoch, state.revision, audio_loss.load(Relaxed));
                state.enabled && previous == Some(key)
            };
            let report_listening = |mut state: VfoState, sink: &dyn AudioSink, loss, sink_drops| {
                state.phase = "listening";
                state.output_rate_hz = Some(sink.rate_hz());
                state.monitor_overflows = loss;
                state.monitor_drops = loss + discarded.load(Relaxed);
                state.pcm_write_drops = sink_drops;
                state.zoom_drops = audio_zoom_loss.load(Relaxed);
                state.audio_stats = Some(sink.stats());
                let _ = tx.send(SessionEvent::VfoState(state));
            };
            let mut sink_drops = 0;
            let mut report_at = Instant::now();
            // Once reading ends only this worker consumes listen requests.
            // A later enable cannot make the old audio current again.
            let mut seen = None;
            let mut silenced = false;
            let mut stop_audio = || {
                if let Some(&revision) = audio_end.get() {
                    let seen = seen.get_or_insert(revision);
                    let pending = control.0.lock().unwrap().take_listen(seen);
                    silenced |= matches!(pending, Some((_, Some(_))));
                }
                silenced || cancel.is_cancelled()
            };
            while !cancel.is_cancelled() {
                let received = audio_rx.recv_timeout(Duration::from_millis(10));
                if stop_audio() {
                    break;
                }
                let received = match received {
                    Ok(msg) => Some(msg),
                    Err(mpsc::RecvTimeoutError::Timeout) => None,
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                };
                let state = audio_current.lock().unwrap().0.clone();
                let loss = audio_loss.load(Relaxed);
                let key = (state.rf_epoch, state.revision, loss);
                if previous != Some(key) {
                    dsp = None;
                    pcm_epoch += 1;
                    if let Some(sink) = &mut sink {
                        sink.invalidate(pcm_epoch);
                    }
                    if !state.enabled
                        && let Some(mut sink) = sink.take()
                    {
                        let _ = sink.finish();
                    }
                    previous = Some(key);
                }
                let Some((generation, block)) = received else {
                    // A stalled source can starve the device without another write.
                    if dsp.is_some()
                        && Instant::now() >= report_at
                        && let Some(sink) = &sink
                    {
                        report_listening(state, &**sink, loss, sink_drops);
                        report_at = Instant::now() + Duration::from_millis(250);
                    }
                    continue;
                };
                if !state.enabled
                    || state.phase == "settling"
                    || generation != loss
                    || block.state.rf_epoch != state.rf_epoch
                    || block.state.revision != state.revision
                {
                    discarded.fetch_add(1, Relaxed);
                    continue;
                }
                if let Some((revision, reported_epoch, error, stats)) = &mut failure
                    && *revision == state.revision
                {
                    // A gap publishes settling, but only a new listen revision retries audio.
                    if *reported_epoch != state.rf_epoch {
                        *reported_epoch = state.rf_epoch;
                        report_failure(state, error.clone(), stats.clone());
                    } else {
                        discarded.fetch_add(1, Relaxed);
                    }
                    continue;
                }
                let result = (|| -> Result<()> {
                    if sink.is_none() {
                        let mut opened = factory()?;
                        failure = None;
                        opened.invalidate(pcm_epoch);
                        sink = Some(opened);
                    }
                    let sink = sink.as_mut().unwrap();
                    if dsp.is_none() {
                        dsp = Some(Demodulator::new(
                            block.info.rate_hz,
                            block.info.rf_center_hz,
                            state.plan,
                            sink.rate_hz(),
                        )?);
                        report_listening(state.clone(), &**sink, loss, sink_drops);
                    }
                    let frames = dsp.as_mut().unwrap().push(&block.block.samples)?;
                    // Drop old-revision PCM before it reaches a device.
                    let latest = audio_current.lock().unwrap().0.clone();
                    if audio_loss.load(Relaxed) == loss
                        && latest.enabled
                        && latest.revision == state.revision
                        && latest.rf_epoch == state.rf_epoch
                        && !stop_audio()
                    {
                        let report = sink.write_mono(pcm_epoch, &frames)?;
                        sink_drops += report.dropped as u64;
                        if Instant::now() >= report_at {
                            report_listening(latest, &**sink, loss, sink_drops);
                            report_at = Instant::now() + Duration::from_millis(250);
                        }
                    } else {
                        discarded.fetch_add(1, Relaxed);
                    }
                    Ok(())
                })();
                if let Err(error) = result {
                    let error = error.to_string();
                    let stats = sink.as_ref().map(|s| s.stats());
                    failure = Some((state.revision, state.rf_epoch, error.clone(), stats.clone()));
                    report_failure(state, error, stats);
                    if let Some(mut sink) = sink.take() {
                        // A failed write may already have queued part of the block.
                        let mut discard = || !still_current(previous) || stop_audio();
                        if discard() {
                            sink.invalidate(pcm_epoch + 1);
                        }
                        let _ = sink.finish_interruptible(&mut discard);
                    }
                    dsp = None;
                }
            }
            if let Some(mut sink) = sink {
                // The tap may disconnect while the last sink write is in progress.
                let active = dsp.is_some() && still_current(previous);
                let result = if let Some(mut dsp) = dsp.filter(|_| active && !stop_audio()) {
                    match dsp.finish() {
                        Ok(frames) => {
                            sink.finish_with_tail_interruptible(pcm_epoch, &frames, &mut stop_audio)
                        }
                        Err(error) => {
                            let _ = sink.finish_interruptible(&mut stop_audio);
                            Err(error)
                        }
                    }
                } else {
                    sink.invalidate(pcm_epoch + 1);
                    sink.finish_interruptible(&mut stop_audio)
                };
                // The worker consumes late Listen requests while draining. Do not
                // attach an error from this sink to a subsequent operator request.
                let stopped = stop_audio();
                if let Err(error) = result
                    && active
                    && !stopped
                    && seen == audio_end.get().copied()
                {
                    let mut state = audio_current.lock().unwrap().0.clone();
                    let loss = audio_loss.load(Relaxed);
                    state.phase = "audioUnavailable";
                    state.error = Some(error.to_string());
                    state.monitor_overflows = loss;
                    state.monitor_drops = loss + discarded.load(Relaxed);
                    state.pcm_write_drops = sink_drops;
                    state.zoom_drops = audio_zoom_loss.load(Relaxed);
                    state.output_rate_hz = Some(sink.rate_hz());
                    state.audio_stats = Some(sink.stats());
                    let _ = tx.send(SessionEvent::VfoState(state));
                }
            }
        });
        let mut observer = config.observer;
        scope.spawn(move || {
            let _cancel_on_panic = crate::CancelOnPanic(cancel);
            let mut spectrum: Option<ZoomSpectrum> = None;
            let mut previous = None;
            while !cancel.is_cancelled() {
                let (generation, block) = match zoom_rx.recv_timeout(Duration::from_millis(10)) {
                    Ok(msg) => msg,
                    Err(mpsc::RecvTimeoutError::Timeout) => continue,
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                };
                let loss = zoom_loss.load(Relaxed);
                let (state, view) = zoom_current.lock().unwrap().clone();
                if generation != loss
                    || block.state.rf_epoch != state.rf_epoch
                    || block.view.revision != view.revision
                {
                    continue;
                }
                let key = (state.rf_epoch, view.revision, loss);
                if previous != Some(key) {
                    spectrum = Some(ZoomSpectrum::new(
                        block.info.rf_center_hz,
                        block.info.rate_hz,
                        view,
                    ));
                    previous = Some(key);
                }
                let spectrum = spectrum.as_mut().unwrap();
                let mapping = spectrum.mapping();
                spectrum.push(&block.block.samples, |bins| {
                    if zoom_loss.load(Relaxed) != loss {
                        return;
                    }
                    let current = zoom_current.lock().unwrap();
                    if current.0.rf_epoch != state.rf_epoch || current.1.revision != view.revision {
                        return;
                    }
                    drop(current);
                    observer(block.info, state.rf_epoch, view, mapping, bins)
                });
            }
        });
        Self {
            control: config.control,
            listen_revision: config.state.revision,
            end_revision,
            state: config.state,
            view: config.view,
            audio,
            audio_discards,
            scope: zoom,
            current,
            pace: None,
            offline_drain: config.offline_drain,
        }
    }

    fn publish(&mut self, tx: &EventSender<'_>) -> Result<()> {
        self.state.scope_view = self.view;
        self.state.monitor_overflows = self.audio.loss.load(Relaxed);
        self.state.monitor_drops = self.state.monitor_overflows + self.audio_discards.load(Relaxed);
        self.state.zoom_drops = self.scope.loss.load(Relaxed);
        *self.current.lock().unwrap() = (self.state.clone(), self.view);
        tx.send(SessionEvent::VfoState(self.state.clone()))?;
        Ok(())
    }

    pub(super) fn gap(&mut self, tx: &EventSender<'_>) -> Result<()> {
        self.state.rf_epoch += 1;
        self.state.output_rate_hz = None;
        self.state.audio_stats = None;
        self.state.phase = if self.state.enabled {
            "settling"
        } else {
            "disabled"
        };
        self.pace = None;
        self.publish(tx)
    }

    pub(super) fn take_band(&mut self) -> Option<(CentreRetune, BandDecoder)> {
        self.control.0.lock().unwrap().band.take()
    }

    pub(super) fn begin_band(&mut self, center: i64, tx: &EventSender<'_>) -> Result<()> {
        let mut requests = self.control.0.lock().unwrap();
        if let Some((listen, silence)) = requests.take_listen(&mut self.listen_revision) {
            self.state.revision = self.state.revision.max(listen.revision);
            if let Some(request) = silence {
                self.state.apply_silence(request);
            }
        }
        if let Some((view, _)) = requests.view.take() {
            self.view.revision = self.view.revision.max(view.revision);
        }
        self.state.revision = self.state.revision.saturating_add(1);
        drop(requests);
        self.state.error = None;
        self.state.requested_center_hz = Some(center);
        self.gap(tx)?;
        self.state.phase = "settling";
        self.publish(tx)
    }

    pub(super) fn follow_dial(&mut self, dial: i64, lower: bool) {
        let plan = VfoPlan::new(
            dial,
            if lower {
                ListenMode::Lsb
            } else {
                ListenMode::Usb
            },
        );
        self.state.plan.dial_hz = dial;
        self.state.plan.mode = plan.mode;
        self.state.plan.low_hz = plan.low_hz;
        self.state.plan.high_hz = plan.high_hz;
    }

    pub(super) fn finish_band(
        &mut self,
        outcome: RetuneOutcome,
        preferred_dial: i64,
        tx: &EventSender<'_>,
    ) -> Result<()> {
        let info = outcome.info;
        let fits = |plan: &VfoPlan| {
            plan.validate(info.rate_hz).is_ok()
                && plan.footprint().is_ok_and(|(low_hz, high_hz)| {
                    slice_usable(
                        info.rf_center_hz,
                        usable_half_width(info.rate_hz),
                        RfFootprint { low_hz, high_hz },
                    )
                })
        };
        if !fits(&self.state.plan) {
            self.state.plan.dial_hz = preferred_dial;
            if !fits(&self.state.plan) {
                self.state.plan.dial_hz = info.rf_center_hz;
                if !fits(&self.state.plan) {
                    self.state.enabled = false;
                }
            }
        }
        self.state.phase = if self.state.enabled {
            "tuning"
        } else {
            "disabled"
        };
        super::record_retune_discard(
            &mut self.state.intentional_discard_samples,
            outcome.discarded_samples,
        )?;
        self.state.center_hz = info.rf_center_hz;
        self.state.rate_hz = info.rate_hz;
        self.state.centre_verified = outcome.provenance == CentreProvenance::Verified;
        self.state.requested_center_hz = if self.state.centre_verified {
            None
        } else {
            Some(info.rf_center_hz)
        };
        let revision = self.view.revision + 1;
        self.view = ScopeView::full(info.rf_center_hz, info.rate_hz);
        self.view.revision = revision;
        self.publish(tx)
    }

    pub(super) fn commands(
        &mut self,
        source: &mut dyn IqSource,
        slices: &[RfFootprint],
        cancel: &Cancel,
        tx: &EventSender<'_>,
        begin_retune: impl FnOnce(&mut Self) -> Result<()>,
    ) -> Result<Option<CentreProvenance>> {
        let (view_request, listen_request) = {
            let mut queue = self.control.0.lock().unwrap();
            if queue.band.is_some() {
                return Ok(None);
            }
            (
                queue.view.take(),
                queue.take_listen(&mut self.listen_revision),
            )
        };
        if let Some((view, expected_epoch)) = view_request {
            if expected_epoch.is_none_or(|epoch| epoch == self.state.rf_epoch) {
                self.view = view.clamped(source.info().rf_center_hz, source.info().rate_hz);
            } else {
                self.view.revision = self.view.revision.max(view.revision);
            }
            self.state.scope_view = self.view;
            *self.current.lock().unwrap() = (self.state.clone(), self.view);
        }
        let Some((command, silence)) = listen_request else {
            return Ok(None);
        };
        let ListenCommand {
            revision,
            enabled,
            plan,
            coordinates,
            ..
        } = command;
        let stale = revision <= self.state.revision
            || coordinates.is_some_and(|(epoch, view)| {
                epoch != self.state.rf_epoch || view.is_some_and(|view| view != self.view.revision)
            });
        if revision <= self.state.revision && silence.is_none() {
            return Ok(None);
        }
        self.state.revision = revision.max(self.state.revision.saturating_add(1));
        if let Some(request) = silence {
            self.state.apply_silence(request);
            self.pace = None;
        }
        if stale {
            if enabled && plan.volume != 0.0 {
                self.state.error = Some("Scope viewport changed".into());
            }
            self.publish(tx)?;
            return Ok(None);
        }
        self.state.error = None;
        self.state.audio_stats = None;
        self.state.output_rate_hz = None;
        let info = source.info();
        let center: Result<i64> = (|| {
            if !enabled {
                return Ok(info.rf_center_hz);
            }
            plan.validate(info.rate_hz)?;
            let (low_hz, high_hz) = plan.footprint()?;
            plan_center(
                &source.tuning_capability(),
                info.rf_center_hz,
                usable_half_width(info.rate_hz),
                RfFootprint { low_hz, high_hz },
                slices,
            )
        })();
        let center = match center {
            Ok(center) => center,
            Err(error) => {
                self.state.error = Some(error.to_string());
                self.publish(tx)?;
                return Ok(None);
            }
        };
        self.state.enabled = enabled;
        self.state.plan = plan;
        self.state.phase = if enabled { "tuning" } else { "disabled" };
        self.pace = None;
        if center == info.rf_center_hz {
            self.publish(tx)?;
            return Ok(None);
        }
        self.state.requested_center_hz = Some(center);
        begin_retune(self)?;
        let outcome = crate::radio::RadioControl::set_rx_center(source, center, cancel)?;
        self.state.phase = "tuning";
        super::record_retune_discard(
            &mut self.state.intentional_discard_samples,
            outcome.discarded_samples,
        )?;
        self.state.center_hz = outcome.info.rf_center_hz;
        self.state.rate_hz = outcome.info.rate_hz;
        self.state.centre_verified = outcome.provenance == CentreProvenance::Verified;
        self.state.requested_center_hz = if self.state.centre_verified {
            None
        } else {
            Some(center)
        };
        self.view = self
            .view
            .clamped(outcome.info.rf_center_hz, outcome.info.rate_hz);
        self.view.revision += 1;
        self.publish(tx)?;
        Ok(Some(outcome.provenance))
    }

    pub(super) fn end_input(&self) {
        // A decoder may still be running long after the final source read.
        let _ = self.end_revision.set(self.listen_revision);
    }

    pub(super) fn block(
        &mut self,
        block: Arc<IqBlock>,
        info: SourceInfo,
        live: bool,
        cancel: &Cancel,
    ) {
        if self.state.enabled && !live && !self.offline_drain {
            let (start, first) = *self
                .pace
                .get_or_insert_with(|| (Instant::now(), block.first_index));
            let target = start
                + Duration::from_secs_f64(
                    block.first_index.saturating_sub(first) as f64 / f64::from(info.rate_hz),
                );
            while !cancel.is_cancelled() && Instant::now() < target {
                std::thread::sleep(
                    target
                        .saturating_duration_since(Instant::now())
                        .min(Duration::from_millis(8)),
                );
            }
        }
        if self.state.phase == "settling" {
            self.state.phase = "tuning";
            *self.current.lock().unwrap() = (self.state.clone(), self.view);
        }
        let stamped = Stamped {
            block,
            info,
            state: self.state.clone(),
            view: self.view,
        };
        if self.state.enabled {
            self.audio
                .offer(stamped.clone(), !live && self.offline_drain);
        }
        self.scope.offer(stamped, !live && self.offline_drain);
    }
}
