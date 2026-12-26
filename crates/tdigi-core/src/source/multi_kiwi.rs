//! Independent Kiwi IQ sockets and decoder pipelines feeding one band session.
//! IQ from different receivers is never concatenated or mixed: each has its own
//! sample clock, centre, discontinuities and decoder state.
use super::kiwi::{KiwiIqConfig, KiwiIqSource, KiwiKick, receiver_url};
use crate::{
    Cancel, Result, Session, SessionStats,
    config::{Slice, Source, validate_slices},
    decoder::{Depth, Mode},
    session::{ReceiveRecord, RfContext, SessionEvent},
    source::{IqSource, SourceInfo},
    spectrum::BINS,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::VecDeque,
    path::Path,
    sync::{Arc, Mutex, mpsc},
    thread,
    time::{Duration, Instant},
};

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
    plans: Vec<SlicePlan>,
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
}

type SpectrumUpdate = (u64, SourceInfo, Box<[u8; BINS]>);

struct Latest {
    /// Every phase change in order. A worker can pass through Dropped and on
    /// to Reconnecting before the fan-in loop wakes, and the retry countdown
    /// must still reach the UI, so status changes are queued, not coalesced.
    /// They are rare (a few per connection attempt), unlike spectrum frames.
    statuses: Vec<KiwiSliceStatus>,
    spectra: Vec<Option<SpectrumUpdate>>,
}

impl Latest {
    fn take_statuses(&mut self) -> Vec<KiwiSliceStatus> {
        std::mem::take(&mut self.statuses)
    }
}

pub enum MultiKiwiEvent {
    Status(KiwiSliceStatus),
    Session(Box<SessionEvent>),
    Spectrum {
        id: usize,
        info: SourceInfo,
        bins: Box<[u8; BINS]>,
    },
}

impl MultiKiwiSource {
    pub fn new(mut plans: Vec<SlicePlan>, allow_shared_receiver: bool) -> Result<Self> {
        if plans.is_empty() || plans.len() > 3 {
            return Err("Choose one to three receiver slices.".into());
        }
        let mut hosts = Vec::new();
        for (id, plan) in plans.iter_mut().enumerate() {
            plan.receiver.url = receiver_url(&plan.receiver.url)?;
            plan.receiver.validate()?;
            let uri: tungstenite::http::Uri = plan.receiver.url.parse()?;
            let host = uri
                .host()
                .unwrap_or_default()
                .trim_end_matches('.')
                .to_ascii_lowercase();
            if hosts.contains(&host) && !allow_shared_receiver {
                return Err("Allow multiple slots on the same receiver, or choose a different receiver address.".into());
            }
            hosts.push(host);
            validate_slices(&plan.slices, 12_000, plan.receiver.dial_hz)?;
            for slice in &mut plan.slices {
                slice.name = format!("kiwi{}-{}", id + 1, slice.name);
            }
        }
        Ok(Self {
            plans,
            retry: RetryPolicy::default(),
        })
    }

    pub fn from_config(source: &Source, slices: &[Slice]) -> Result<Self> {
        let Source::WebSdr {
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
        Self::new(plans, *allow_shared_receiver)
    }

    pub fn plans(&self) -> &[SlicePlan] {
        &self.plans
    }

    /// Callbacks run on the caller thread. Decode delivery is bounded and applies
    /// backpressure only to delivery workers, never to another socket's capture.
    /// Spectrum/status are latest-wins, independently per socket.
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

    /// Supply the originating connection attempt alongside each event. A status
    /// update can overtake queued decodes, and one connection can span several
    /// periods of uninterrupted IQ.
    pub fn run_with_attempt(
        self,
        cancel: &Cancel,
        session_id: u64,
        decoder: &Path,
        depth: Depth,
        mut consume: impl FnMut(u64, MultiKiwiEvent),
    ) -> Result<SessionStats> {
        let (tx, rx) = mpsc::sync_channel(128);
        let latest = Arc::new(Mutex::new(Latest {
            statuses: Vec::new(),
            spectra: (0..self.plans.len()).map(|_| None).collect(),
        }));
        thread::scope(|scope| {
            let mut workers = Vec::new();
            for (id, plan) in self.plans.into_iter().enumerate() {
                let tx = tx.clone();
                let latest = latest.clone();
                let retry = self.retry;
                workers.push(scope.spawn(move || {
                    let mut status = KiwiSliceStatus {
                        id,
                        receiver: plan.receiver.url.clone(),
                        center_hz: plan.receiver.dial_hz,
                        rate_hz: 12_000,
                        phase: ConnectionPhase::Connecting,
                        attempt: 0,
                        retry_in_ms: None,
                        error: None,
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
                        latest.lock().unwrap().statuses.push(status.clone());
                        let attempt = cancel.child();
                        let started = Instant::now();
                        let result = (|| -> Result<()> {
                            let source = KiwiIqSource::connect(plan.receiver.clone(), &attempt)?;
                            status.center_hz = source.info().rf_center_hz;
                            status.rate_hz = source.info().rate_hz;
                            let mut session = Session::new_multi_with_depth(
                                Box::new(source),
                                &plan.slices,
                                decoder,
                                depth,
                            )?;
                            session.set_slot_origin(&receiver_id, session_id, epoch);
                            status.phase = ConnectionPhase::Connected;
                            status.error = None;
                            latest.lock().unwrap().statuses.push(status.clone());
                            let progress = session.progress();
                            let mut observer = |info, bins| {
                                if let Some(bins) = bins {
                                    latest.lock().unwrap().spectra[id] =
                                        Some((status.attempt, info, Box::new(bins)));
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
                                            if state.mode.period_nanos() == 0 {
                                                // Continuous modes use the connection and their own segment counter.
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
                                    let mut item = (id, status.attempt, event);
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
                                },
                                Some(&mut observer),
                            );
                            add_stats(&mut total, progress.snapshot());
                            result?;
                            Err("Receiver disconnected. Retrying this slice.".into())
                        })();
                        if cancel.is_cancelled() {
                            break;
                        }
                        if started.elapsed() >= retry.stable {
                            delay = retry.initial;
                        }
                        status.phase = if result
                            .as_ref()
                            .err()
                            .and_then(|e| e.downcast_ref::<KiwiKick>())
                            .is_some_and(|kick| {
                                matches!(kick, KiwiKick::TooBusy(_) | KiwiKick::Backoff(_))
                            }) {
                            ConnectionPhase::TooBusy
                        } else {
                            ConnectionPhase::Dropped
                        };
                        status.error = result.err().map(|error| error.to_string());
                        status.retry_in_ms = Some(delay.as_millis() as u64);
                        latest.lock().unwrap().statuses.push(status.clone());
                        let until = Instant::now() + delay;
                        while !cancel.is_cancelled() && Instant::now() < until {
                            thread::sleep(Duration::from_millis(20));
                        }
                        delay = delay.saturating_mul(2).min(retry.maximum);
                    }
                    status.phase = ConnectionPhase::Stopped;
                    status.retry_in_ms = None;
                    latest.lock().unwrap().statuses.push(status);
                    total
                }));
            }
            drop(tx);
            let mut dedup = Dedup::default();
            loop {
                // Release the lock before calling application code.
                let updates = {
                    let mut latest = latest.lock().unwrap();
                    (
                        latest.take_statuses(),
                        latest
                            .spectra
                            .iter_mut()
                            .enumerate()
                            .filter_map(|(id, frame)| {
                                frame
                                    .take()
                                    .map(|(attempt, info, bins)| (id, attempt, info, bins))
                            })
                            .collect::<Vec<_>>(),
                    )
                };
                for status in updates.0 {
                    consume(status.attempt, MultiKiwiEvent::Status(status));
                }
                for (id, attempt, info, bins) in updates.1 {
                    consume(attempt, MultiKiwiEvent::Spectrum { id, info, bins });
                }
                match rx.recv_timeout(Duration::from_millis(25)) {
                    Ok((id, attempt, event)) => {
                        let record = match &event {
                            SessionEvent::Decode(record)
                            | SessionEvent::DecodeInEpoch { record, .. } => Some(record),
                            _ => None,
                        };
                        if record.is_none_or(|record| dedup.accept(id, record)) {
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
            let statuses = latest.lock().unwrap().take_statuses();
            for status in statuses {
                consume(status.attempt, MultiKiwiEvent::Status(status));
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
struct Dedup(VecDeque<Seen>);
struct Seen {
    origins: u8,
    mode: Mode,
    hz: i64,
    utc: i128,
    text: String,
}
impl Dedup {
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
        if let Some(old) = self.0.iter_mut().find(|old| {
            old.origins & (1 << id) == 0
                && old.mode == mode
                && old.text == *text
                && (old.hz - hz).abs() <= 25
                && (old.utc - utc).abs() <= tolerance
        }) {
            old.origins |= 1 << id;
            return false;
        }
        if self.0.len() == 4096 {
            self.0.pop_front();
        }
        self.0.push_back(Seen {
            origins: 1 << id,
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
