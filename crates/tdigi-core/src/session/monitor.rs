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
        Arc, Mutex,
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
    pub pcm_write_drops: u64,
    pub intentional_discard_samples: u64,
    pub scope_view: ScopeView,
}

#[derive(Clone, Default)]
pub struct MonitorControl(Arc<Mutex<Requests>>);

#[derive(Default)]
struct Requests {
    band: Option<(CentreRetune, Option<std::path::PathBuf>)>,
    listen: Option<ListenCommand>,
    view: Option<(ScopeView, Option<u64>)>,
}

struct ListenCommand {
    revision: u64,
    enabled: bool,
    plan: VfoPlan,
    coordinates: Option<(u64, Option<u64>)>,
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
        self.0.lock().unwrap().band = Some((request, path));
    }
    pub fn listen(&self, revision: u64, enabled: bool, plan: VfoPlan) {
        self.0.lock().unwrap().listen = Some(ListenCommand {
            revision,
            enabled,
            plan,
            coordinates: None,
        });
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
        self.0.lock().unwrap().listen = Some(ListenCommand {
            revision,
            enabled,
            plan,
            coordinates: Some((epoch, view_revision)),
        });
    }
    pub fn view_at(&self, view: ScopeView, epoch: u64) {
        self.0.lock().unwrap().view = Some((view, Some(epoch)));
    }

    fn has_newer_listen(&self, revision: u64) -> bool {
        let requests = self.0.lock().unwrap();
        requests
            .listen
            .as_ref()
            .is_some_and(|request| request.revision > revision)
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
    pub fn initial(source: &dyn IqSource, session_id: u64, dial_hz: i64) -> Self {
        let info = source.info();
        Self {
            receiver_id: "default".into(),
            session_id,
            vfo_id: "listen".into(),
            revision: 0,
            rf_epoch: 0,
            enabled: false,
            plan: VfoPlan::new(dial_hz, ListenMode::Usb),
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

fn tap() -> (Tap, mpsc::Receiver<(u64, Stamped)>, Arc<AtomicU64>) {
    let (tx, rx) = mpsc::sync_channel(8);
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
        let (audio, audio_rx, audio_loss) = tap();
        let (zoom, zoom_rx, zoom_loss) = tap();
        let current = Arc::new(Mutex::new((config.state.clone(), config.view)));
        let audio_current = Arc::clone(&current);
        let audio_control = config.control.clone();
        let audio_zoom_loss = Arc::clone(&zoom_loss);
        let zoom_current = Arc::clone(&current);
        let audio_discards = Arc::new(AtomicU64::new(0));
        let discarded = Arc::clone(&audio_discards);
        let mut factory = config.sink;
        scope.spawn(move || {
            let mut sink: Option<Box<dyn AudioSink>> = None;
            let mut dsp: Option<Demodulator> = None;
            let mut previous = None;
            let mut pcm_epoch = 0;
            let mut failed_revision = None;
            let mut sink_drops = 0;
            let mut report_at = Instant::now();
            while !cancel.is_cancelled() {
                let received = match audio_rx.recv_timeout(Duration::from_millis(10)) {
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
                    continue;
                };
                if !state.enabled
                    || state.phase == "settling"
                    || generation != loss
                    || block.state.rf_epoch != state.rf_epoch
                    || block.state.revision != state.revision
                    || failed_revision == Some(state.revision)
                {
                    discarded.fetch_add(1, Relaxed);
                    continue;
                }
                let result = (|| -> Result<()> {
                    if sink.is_none() {
                        let mut opened = factory()?;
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
                        let mut applied = state.clone();
                        applied.phase = "listening";
                        applied.output_rate_hz = Some(sink.rate_hz());
                        applied.monitor_drops = loss + discarded.load(Relaxed);
                        applied.pcm_write_drops = sink_drops;
                        applied.audio_stats = Some(sink.stats());
                        applied.zoom_drops = audio_zoom_loss.load(Relaxed);
                        let _ = tx.send(SessionEvent::VfoState(applied));
                    }
                    let frames = dsp.as_mut().unwrap().push(&block.block.samples)?;
                    // Drop old-revision PCM before it reaches a device.
                    let latest = audio_current.lock().unwrap().0.clone();
                    if audio_loss.load(Relaxed) == loss
                        && latest.enabled
                        && latest.revision == state.revision
                        && latest.rf_epoch == state.rf_epoch
                    {
                        let report = sink.write_mono(pcm_epoch, &frames)?;
                        sink_drops += report.dropped as u64;
                        if Instant::now() >= report_at {
                            let mut applied = latest;
                            applied.phase = "listening";
                            applied.output_rate_hz = Some(sink.rate_hz());
                            applied.monitor_drops = loss + discarded.load(Relaxed);
                            applied.pcm_write_drops = sink_drops;
                            applied.zoom_drops = audio_zoom_loss.load(Relaxed);
                            applied.audio_stats = Some(sink.stats());
                            let _ = tx.send(SessionEvent::VfoState(applied));
                            report_at = Instant::now() + Duration::from_millis(250);
                        }
                    } else {
                        discarded.fetch_add(1, Relaxed);
                    }
                    Ok(())
                })();
                if let Err(error) = result {
                    failed_revision = Some(state.revision);
                    let mut failed = state;
                    failed.monitor_drops =
                        audio_loss.load(Relaxed) + discarded.fetch_add(1, Relaxed) + 1;
                    failed.phase = "audioUnavailable";
                    failed.error = Some(error.to_string());
                    failed.audio_stats = sink.as_ref().map(|s| s.stats());
                    let _ = tx.send(SessionEvent::VfoState(failed));
                    if let Some(mut sink) = sink.take() {
                        let _ = sink.finish();
                    }
                    dsp = None;
                }
            }
            if let Some(mut sink) = sink {
                // The tap may disconnect while the last sink write is in progress.
                let mut state = audio_current.lock().unwrap().0.clone();
                let loss = audio_loss.load(Relaxed);
                let key = (state.rf_epoch, state.revision, loss);
                let mut active = dsp.filter(|_| state.enabled && previous == Some(key));
                let tail = match &mut active {
                    Some(dsp) if !cancel.is_cancelled() => dsp.finish().and_then(|frames| {
                        if !cancel.is_cancelled() {
                            sink_drops += sink.write_mono(pcm_epoch, &frames)?.dropped as u64;
                        }
                        Ok(())
                    }),
                    _ => Ok(()),
                };
                if active.is_none() || cancel.is_cancelled() {
                    sink.invalidate(pcm_epoch + 1);
                }
                // Always close the sink, even if the tail failed. A newer Listen
                // request can arrive during the last source read or the drain.
                if let Err(error) = tail.and(sink.finish())
                    && active.is_some()
                    && !audio_control.has_newer_listen(state.revision)
                    && !cancel.is_cancelled()
                {
                    state.phase = "audioUnavailable";
                    state.error = Some(error.to_string());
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
        self.state.monitor_drops =
            self.audio.loss.load(Relaxed) + self.audio_discards.load(Relaxed);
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

    pub(super) fn take_band(&mut self) -> Option<(CentreRetune, Option<std::path::PathBuf>)> {
        self.control.0.lock().unwrap().band.take()
    }

    pub(super) fn reject_band(&mut self, error: String, tx: &EventSender<'_>) -> Result<()> {
        self.state.error = Some(error);
        self.publish(tx)
    }

    pub(super) fn begin_band(&mut self, center: i64, tx: &EventSender<'_>) -> Result<()> {
        let mut requests = self.control.0.lock().unwrap();
        if let Some(listen) = requests.listen.take() {
            self.state.revision = self.state.revision.max(listen.revision);
        }
        if let Some((view, _)) = requests.view.take() {
            self.view.revision = self.view.revision.max(view.revision);
        }
        self.state.revision += 1;
        drop(requests);
        self.state.error = None;
        self.state.requested_center_hz = Some(center);
        self.gap(tx)?;
        self.state.phase = "settling";
        self.publish(tx)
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
        self.state.intentional_discard_samples += outcome.discarded_samples;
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
        mut before_retune: impl FnMut(u64) -> Result<()>,
    ) -> Result<Option<CentreProvenance>> {
        let (view_request, listen_request) = {
            let mut queue = self.control.0.lock().unwrap();
            if queue.band.is_some() {
                return Ok(None);
            }
            (queue.view.take(), queue.listen.take())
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
        let Some(ListenCommand {
            revision,
            enabled,
            plan,
            coordinates,
        }) = listen_request
        else {
            return Ok(None);
        };
        if revision <= self.state.revision {
            return Ok(None);
        }
        self.state.revision = revision;
        if coordinates.is_some_and(|(epoch, view)| {
            epoch != self.state.rf_epoch || view.is_some_and(|view| view != self.view.revision)
        }) {
            self.state.error = Some("Scope viewport changed".into());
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
        self.gap(tx)?;
        before_retune(self.state.rf_epoch)?;
        let outcome = crate::radio::RadioControl::set_rx_center(source, center, cancel)?;
        self.state.phase = "tuning";
        self.state.intentional_discard_samples += outcome.discarded_samples;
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
