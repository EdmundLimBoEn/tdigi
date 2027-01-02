//! Independent Kiwi IQ sockets and decoder pipelines feeding one band session.
//! IQ from different receivers is never concatenated or mixed: each has its own
//! sample clock, centre, discontinuities and decoder state.
use super::kiwi::{KiwiIqConfig, KiwiIqSource, KiwiKick, receiver_url};
use crate::{
    Cancel, Result, Session, SessionStats,
    config::{Config, Slice, Source, validate_slices},
    decoder::{Depth, Mode},
    session::{CaptureWatch, ReceiveRecord, RfContext, SessionEvent, SlicePhase},
    settings::KiwiPreset,
    source::{IqSource, SourceInfo},
    spectrum::BINS,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, VecDeque},
    net::IpAddr,
    path::Path,
    sync::{Arc, Mutex, mpsc},
    thread,
    time::{Duration, Instant},
};

const DEFAULT_RATE_HZ: u32 = 12_000;

/// An additional socket. Offsets are relative to this socket's centre.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct KiwiSliceConfig {
    pub url: String,
    pub center_hz: i64,
    pub slices: Vec<Slice>,
}

#[derive(Clone, Debug)]
pub struct SlicePlan {
    pub receiver: KiwiIqConfig,
    pub slices: Vec<Slice>,
}

/// Validated, normalized plan; use distinct public receivers by default.
pub struct MultiKiwiSource {
    cw_control: crate::session::CwControl,
    callsigns: crate::callsigns::Callsigns,
    plans: Vec<SlicePlan>,
    primary_capture: CaptureWatch,
    preset: Option<Box<KiwiPreset>>,
    retry: RetryPolicy,
}

#[derive(Clone, Copy)]
struct RetryPolicy {
    initial: Duration,
    maximum: Duration,
    stable: Duration,
}
impl Default for RetryPolicy {
    fn default() -> Self {
        Self {
            initial: Duration::from_secs(2),
            maximum: Duration::from_secs(60),
            stable: Duration::from_secs(30),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ConnectionPhase {
    Connecting,
    Connected,
    TooBusy,
    Dropped,
    Reconnecting,
    Stopped,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KiwiSliceStatus {
    pub id: usize,
    pub receiver: String,
    pub center_hz: i64,
    pub rate_hz: u32,
    pub phase: ConnectionPhase,
    pub attempt: u64,
    pub retry_in_ms: Option<u64>,
    pub error: Option<String>,
    /// Slices confirmed for this connection, with their receiver prefixes.
    #[serde(skip)]
    pub negotiated_slices: Vec<Slice>,
}

#[derive(Default)]
struct Latest {
    // Keep each receiver's newest row in arrival order relative to all phase
    // changes. A slow consumer can miss an entire disconnect and reconnect.
    pending: Vec<(u64, MultiKiwiEvent)>,
}

impl Latest {
    fn status(&mut self, status: KiwiSliceStatus) {
        self.pending
            .push((status.attempt, MultiKiwiEvent::Status(status)));
    }

    fn spectrum(&mut self, id: usize, attempt: u64, info: SourceInfo, bins: [u8; BINS]) {
        self.pending.retain(
            |(_, event)| !matches!(event, MultiKiwiEvent::Spectrum { id: old, .. } if *old == id),
        );
        self.pending.push((
            attempt,
            MultiKiwiEvent::Spectrum {
                id,
                info,
                bins: Box::new(bins),
            },
        ));
    }
}

pub enum MultiKiwiEvent {
    Status(KiwiSliceStatus),
    Session(Box<SessionEvent>),
    /// Follows the last Session event of a connection, before any from a retry.
    /// Whole-run cancellation may skip this boundary. Status can arrive earlier.
    ReceiverEnded {
        id: usize,
    },
    Spectrum {
        id: usize,
        info: SourceInfo,
        bins: Box<[u8; BINS]>,
    },
}

// System resolvers also accept the legacy one- to four-part IPv4 notation.
// Only the sharing check needs these aliases. Never rewrite a connection URL.
fn legacy_ipv4(host: &str) -> Option<std::net::Ipv4Addr> {
    fn number(field: &str) -> Option<u32> {
        if let Some(hex) = field
            .strip_prefix("0x")
            .or_else(|| field.strip_prefix("0X"))
        {
            u32::from_str_radix(hex, 16).ok()
        } else if field.starts_with('0') {
            u32::from_str_radix(field, 8).ok()
        } else {
            field.parse().ok()
        }
    }

    // Every leading field is one octet. The last fills the remaining bits.
    let mut fields = host.split('.');
    let tail = number(fields.next_back()?)?;
    let mut prefix = 0u32;
    let mut bits = 32;
    for field in fields {
        if bits == 8 {
            return None;
        }
        bits -= 8;
        let byte = u8::try_from(number(field)?).ok()?;
        prefix |= u32::from(byte) << bits;
    }
    (u64::from(tail) < 1u64 << bits).then(|| (prefix | tail).into())
}

fn prefix_slices(id: usize, slices: &mut [Slice]) {
    for slice in slices {
        slice.name = format!("kiwi{}-{}", id + 1, slice.name);
    }
}

impl MultiKiwiSource {
    pub fn with_cw_control(mut self, control: crate::session::CwControl) -> Self {
        self.cw_control = control;
        self
    }

    pub fn with_callsigns(mut self, callsigns: crate::callsigns::Callsigns) -> Self {
        self.callsigns = callsigns;
        self
    }

    pub fn new(plans: Vec<SlicePlan>, allow_shared_receiver: bool) -> Result<Self> {
        Self::with_primary_rate(plans, allow_shared_receiver, DEFAULT_RATE_HZ)
    }

    fn with_primary_rate(
        mut plans: Vec<SlicePlan>,
        allow_shared_receiver: bool,
        primary_rate: u32,
    ) -> Result<Self> {
        if plans.is_empty() || plans.len() > 3 {
            return Err("Choose one to three receiver slices.".into());
        }
        let mut hosts = Vec::new();
        for (id, plan) in plans.iter_mut().enumerate() {
            plan.receiver.url = receiver_url(&plan.receiver.url)?;
            plan.receiver.validate()?;
            let uri: tungstenite::http::Uri = plan.receiver.url.parse()?;
            let host = uri.host().unwrap_or_default().trim_end_matches('.');
            let host = match host.trim_matches(['[', ']']).parse::<IpAddr>() {
                Ok(ip) => ip.to_canonical().to_string(),
                Err(_) => {
                    legacy_ipv4(host).map_or_else(|| host.to_ascii_lowercase(), |ip| ip.to_string())
                }
            };
            if hosts.contains(&host) && !allow_shared_receiver {
                return Err("Allow multiple slots on the same receiver, or choose a different receiver address.".into());
            }
            hosts.push(host);
            // Only the primary has a configured rate. Each session rechecks its negotiated rate.
            let rate = if id == 0 {
                primary_rate
            } else {
                DEFAULT_RATE_HZ
            };
            validate_slices(&plan.slices, rate, plan.receiver.dial_hz)?;
            prefix_slices(id, &mut plan.slices);
        }
        Ok(Self {
            cw_control: Default::default(),
            callsigns: Default::default(),
            plans,
            primary_capture: CaptureWatch::default(),
            preset: None,
            retry: RetryPolicy::default(),
        })
    }

    pub fn from_config(source: &Source, slices: &[Slice]) -> Result<Self> {
        let Source::WebSdr {
            rate,
            extra_slices,
            allow_shared_receiver,
            ..
        } = source
        else {
            return Err("Choose a KiwiSDR source for this plan.".into());
        };
        let receiver = source.kiwi_config()?;
        let mut plans = vec![SlicePlan {
            receiver: receiver.clone(),
            slices: slices.to_vec(),
        }];
        for extra in extra_slices {
            let mut config = receiver.clone();
            config.url = extra.url.clone();
            config.dial_hz = extra.center_hz;
            // Never send the primary receiver's secret to a different server.
            if receiver_url(&config.url)? != receiver_url(&receiver.url)? {
                config.password = None;
            }
            plans.push(SlicePlan {
                receiver: config,
                slices: extra.slices.clone(),
            });
        }
        Self::with_primary_rate(plans, *allow_shared_receiver, *rate)
    }

    /// Preserve automatic tuning on each handshake, including reconnects.
    pub fn from_runtime(config: &Config) -> Result<Self> {
        let mut source = Self::from_config(&config.source, &config.slices)?;
        source.preset = config.kiwi_preset.clone();
        Ok(source)
    }

    pub fn plans(&self) -> &[SlicePlan] {
        &self.plans
    }

    pub fn primary_capture(&self) -> CaptureWatch {
        self.primary_capture.clone()
    }

    /// Callbacks run on the caller thread. Decode delivery is bounded and applies
    /// backpressure only to delivery workers, never to another socket's capture.
    /// Spectrum rows coalesce independently per socket. All phase changes are delivered.
    pub fn run(
        self,
        cancel: &Cancel,
        session_id: u64,
        decoder: &Path,
        depth: Depth,
        mut consume: impl FnMut(MultiKiwiEvent),
    ) -> Result<SessionStats> {
        self.run_with_attempt(cancel, session_id, decoder, depth, |_, event| {
            consume(event)
        })
    }

    /// A status update can overtake queued decodes. Return the original connection
    /// attempt separately because a socket can span several RF epochs.
    pub fn run_with_attempt(
        self,
        cancel: &Cancel,
        session_id: u64,
        decoder: &Path,
        depth: Depth,
        consume: impl FnMut(u64, MultiKiwiEvent),
    ) -> Result<SessionStats> {
        self.run_with_stability_clock(cancel, session_id, decoder, depth, Instant::now, consume)
    }

    fn run_with_stability_clock(
        self,
        cancel: &Cancel,
        session_id: u64,
        decoder: &Path,
        depth: Depth,
        now: impl Fn() -> Instant + Copy + Send,
        mut consume: impl FnMut(u64, MultiKiwiEvent),
    ) -> Result<SessionStats> {
        let (tx, rx) = mpsc::sync_channel(128);
        let latest = Arc::new(Mutex::new(Latest::default()));
        thread::scope(|scope| {
            let _cancel_on_panic = crate::CancelOnPanic(cancel);
            let mut workers = Vec::new();
            let preset = self.preset.as_deref();
            for (id, plan) in self.plans.into_iter().enumerate() {
                let tx = tx.clone();
                let latest = latest.clone();
                let cw_control = self.cw_control.clone();
                let callsigns = self.callsigns.clone();
                let retry = self.retry;
                let capture = (id == 0).then(|| self.primary_capture.clone());
                workers.push(scope.spawn(move || {
                    let _cancel_on_panic = crate::CancelOnPanic(cancel);
                    let forward = |attempt, event| {
                        let mut item = (id, attempt, event);
                        while !cancel.is_cancelled() {
                            match tx.try_send(item) {
                                Ok(()) => break,
                                Err(mpsc::TrySendError::Full(value)) => {
                                    item = value;
                                    thread::sleep(Duration::from_millis(5));
                                }
                                Err(mpsc::TrySendError::Disconnected(_)) => break,
                            }
                        }
                    };
                    let mut status = KiwiSliceStatus {
                        id,
                        receiver: plan.receiver.url.clone(),
                        center_hz: plan.receiver.dial_hz,
                        rate_hz: DEFAULT_RATE_HZ,
                        phase: ConnectionPhase::Connecting,
                        attempt: 0,
                        retry_in_ms: None,
                        error: None,
                        negotiated_slices: Vec::new(),
                    };
                    let receiver_id = format!("kiwi{}", id + 1);
                    let mut epoch = 0;
                    let mut delay = retry.initial;
                    let mut total = SessionStats::default();
                    while !cancel.is_cancelled() {
                        status.attempt += 1;
                        epoch += 1;
                        status.phase = if status.attempt == 1 {
                            ConnectionPhase::Connecting
                        } else {
                            ConnectionPhase::Reconnecting
                        };
                        status.retry_in_ms = None;
                        latest.lock().unwrap().status(status.clone());
                        let attempt = cancel.child();
                        let mut connected_for = None;
                        let result = (|| -> Result<()> {
                            let mut source =
                                KiwiIqSource::connect(plan.receiver.clone(), &attempt)?;
                            let mut resolved;
                            let slices = if let Some(preset) = preset {
                                resolved = preset.apply(
                                    id,
                                    &mut source,
                                    &plan.slices,
                                    decoder,
                                    &attempt,
                                )?;
                                prefix_slices(id, &mut resolved);
                                &resolved
                            } else {
                                &plan.slices
                            };
                            status.center_hz = source.info().rf_center_hz;
                            status.rate_hz = source.info().rate_hz;
                            let mut session = Session::new_multi_cancellable(
                                Box::new(source),
                                slices,
                                decoder,
                                depth,
                                &attempt,
                            )?
                            .with_cw_control(cw_control.clone())
                            .with_callsigns(callsigns.clone());
                            session.set_slot_origin(&receiver_id, session_id, epoch);
                            let connected_at = now();
                            if let Some(capture) = &capture {
                                session.capture = capture.clone();
                            }
                            status.phase = ConnectionPhase::Connected;
                            status.error = None;
                            let mut connected = status.clone();
                            if preset.is_some() {
                                connected.negotiated_slices.clone_from(slices);
                            }
                            latest.lock().unwrap().status(connected);
                            let progress = session.progress();
                            let mut observer = |info, bins| {
                                if let Some(bins) = bins {
                                    latest
                                        .lock()
                                        .unwrap()
                                        .spectrum(id, status.attempt, info, bins);
                                }
                            };
                            let result = session.run_events(
                                &attempt,
                                |event| {
                                    let event = match event {
                                        SessionEvent::DecodeInEpoch { ref context, .. } => {
                                            epoch = epoch.max(context.rf_epoch);
                                            event
                                        }
                                        SessionEvent::Decode(record) => {
                                            let slice_id = match &record {
                                                ReceiveRecord::Digital(d) => &d.slice,
                                                ReceiveRecord::Cw(d) => &d.slice,
                                                ReceiveRecord::Text(d) => &d.slice,
                                            }
                                            .clone();
                                            SessionEvent::DecodeInEpoch {
                                                context: RfContext {
                                                    receiver_id: receiver_id.clone(),
                                                    session_id,
                                                    rf_epoch: status.attempt,
                                                    slice_id,
                                                },
                                                record,
                                            }
                                        }
                                        SessionEvent::SliceState(mut state) => {
                                            // Decoder workers can still be draining after
                                            // capture stops. Count the connection only once.
                                            if state.phase == SlicePhase::CaptureEnded {
                                                connected_for.get_or_insert_with(|| {
                                                    now().duration_since(connected_at)
                                                });
                                            }
                                            if state.mode.period_nanos() == 0 {
                                                // Continuous modes have a separate segment counter.
                                                state.receiver_id = receiver_id.clone();
                                                state.session_id = session_id;
                                                state.rf_epoch = status.attempt;
                                            } else {
                                                epoch = epoch.max(state.rf_epoch);
                                            }
                                            SessionEvent::SliceState(state)
                                        }
                                        other => other,
                                    };
                                    forward(status.attempt, Some(event));
                                },
                                Some(&mut observer),
                            );
                            forward(status.attempt, None);
                            add_stats(&mut total, progress.snapshot());
                            result?;
                            Err("Receiver disconnected. Retrying this slice.".into())
                        })();
                        if cancel.is_cancelled() {
                            break;
                        }
                        if connected_for.is_some_and(|elapsed| elapsed >= retry.stable) {
                            delay = retry.initial;
                        }
                        let error = result.err();
                        status.error = error.as_ref().map(ToString::to_string);
                        status.phase = match error.as_ref().and_then(|e| {
                            e.downcast_ref::<KiwiKick>()
                                .or_else(|| e.source()?.downcast_ref())
                        }) {
                            Some(KiwiKick::IpLimit | KiwiKick::OperatorKick) => break,
                            Some(KiwiKick::TooBusy(_) | KiwiKick::Backoff(_)) => {
                                ConnectionPhase::TooBusy
                            }
                            _ => ConnectionPhase::Dropped,
                        };
                        status.retry_in_ms = Some(delay.as_millis() as u64);
                        latest.lock().unwrap().status(status.clone());
                        let until = Instant::now() + delay;
                        while !cancel.is_cancelled() && Instant::now() < until {
                            thread::sleep(Duration::from_millis(20));
                        }
                        delay = delay.saturating_mul(2).min(retry.maximum);
                    }
                    status.phase = ConnectionPhase::Stopped;
                    status.retry_in_ms = None;
                    latest.lock().unwrap().status(status);
                    total
                }));
            }
            drop(tx);
            let mut dedup = Dedup::default();
            let mut updates = Vec::new();
            loop {
                // Release the lock before calling application code.
                std::mem::swap(&mut latest.lock().unwrap().pending, &mut updates);
                for (attempt, event) in updates.drain(..) {
                    consume(attempt, event);
                }
                match rx.recv_timeout(Duration::from_millis(25)) {
                    Ok((id, attempt, None)) => {
                        consume(attempt, MultiKiwiEvent::ReceiverEnded { id })
                    }
                    Ok((id, attempt, Some(mut event))) => {
                        if dedup.accept_event(id, &mut event) {
                            consume(attempt, MultiKiwiEvent::Session(Box::new(event)));
                        }
                    }
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                }
            }
            let mut total = SessionStats::default();
            for worker in workers {
                add_stats(
                    &mut total,
                    worker.join().map_err(|_| "Receiver worker failed.")?,
                );
            }
            let remaining = std::mem::take(&mut latest.lock().unwrap().pending);
            for (attempt, event) in remaining {
                consume(attempt, event);
            }
            // A worker only exits on cancellation or a terminal refusal.
            if !cancel.is_cancelled() {
                return Err(
                    "All receivers refused access. Choose another receiver or try later.".into(),
                );
            }
            Ok(total)
        })
    }
}

fn add_stats(total: &mut SessionStats, stats: SessionStats) {
    total.captured_samples += stats.captured_samples;
    total.dropped_samples += stats.dropped_samples;
    total.overflows += stats.overflows;
    total.unknown_gaps += stats.unknown_gaps;
    total.slots_decoded += stats.slots_decoded;
    total.slots_dropped += stats.slots_dropped;
    total.clipped_samples += stats.clipped_samples;
    for (target, source) in [
        (
            &mut total.slots_dropped_by_slice,
            stats.slots_dropped_by_slice,
        ),
        (
            &mut total.slots_failed_by_slice,
            stats.slots_failed_by_slice,
        ),
        (&mut total.cw_events_dropped, stats.cw_events_dropped),
        (
            &mut total.audio_blocks_dropped_by_slice,
            stats.audio_blocks_dropped_by_slice,
        ),
        (&mut total.text_events_dropped, stats.text_events_dropped),
        (
            &mut total.digital_events_dropped,
            stats.digital_events_dropped,
        ),
    ] {
        for (key, count) in source {
            *target.entry(key).or_default() += count;
        }
    }
}

#[derive(Default)]
struct Dedup {
    seen: VecDeque<Seen>,
    skipped_cw: BTreeMap<String, u64>,
}

struct Seen {
    origins: u8,
    low_confidence: bool,
    mode: Mode,
    hz: i64,
    utc: i128,
    text: String,
}
impl Dedup {
    fn accept_event(&mut self, id: usize, event: &mut SessionEvent) -> bool {
        let (SessionEvent::Decode(record) | SessionEvent::DecodeInEpoch { record, .. }) = event
        else {
            return true;
        };
        let keep = self.accept(id, record);
        if let ReceiveRecord::Cw(cw) = record {
            // Slice names are unique across sockets. Break the line on the
            // receiver that lost a character, even when its IQ was contiguous.
            if keep {
                cw.segment += self.skipped_cw.get(&cw.slice).copied().unwrap_or(0);
            } else {
                *self.skipped_cw.entry(cw.slice.clone()).or_default() += 1;
            }
        }
        keep
    }

    fn accept(&mut self, id: usize, record: &ReceiveRecord) -> bool {
        let (mode, hz, utc, text, tolerance) = match record {
            ReceiveRecord::Digital(d) => (
                d.mode,
                d.dial_hz + i64::from(d.df_hz),
                d.slot_utc,
                &d.message,
                1_000_000_000,
            ),
            ReceiveRecord::Cw(d) => (
                Mode::Cw,
                d.dial_hz + d.event.tone_hz.round() as i64,
                d.event.mark_start_utc,
                &d.event.text,
                150_000_000,
            ),
            ReceiveRecord::Text(d) => (
                d.mode,
                d.dial_hz + i64::from(d.event.audio_hz),
                d.event.utc,
                &d.event.text,
                150_000_000,
            ),
        };
        let utc = utc.unix_timestamp_nanos();
        let low_confidence = matches!(record, ReceiveRecord::Digital(d) if d.low_confidence);
        if let Some(old) = self.seen.iter_mut().find(|old| {
            old.origins & (1 << id) == 0
                && old.mode == mode
                && old.text == *text
                && (old.hz - hz).abs() <= 25
                && (old.utc - utc).abs() <= tolerance
        }) {
            old.origins |= 1 << id;
            // An incomplete JS8 message can have the same text as the
            // completed message. Keep the confident copy as the reference.
            if old.low_confidence && !low_confidence {
                old.low_confidence = false;
                old.hz = hz;
                old.utc = utc;
                return true;
            }
            return false;
        }
        if self.seen.len() == 4096 {
            self.seen.pop_front();
        }
        self.seen.push_back(Seen {
            origins: 1 << id,
            low_confidence,
            mode,
            hz,
            utc,
            text: text.clone(),
        });
        true
    }
}

#[cfg(test)]
mod tests;
