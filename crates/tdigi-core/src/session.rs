mod monitor;
#[cfg(test)]
mod monitor_tests;
use crate::{
    Cancel, Decode, Result,
    config::{Slice, checked_slice_frequencies},
    cw::{CwDecoder, CwEvent},
    decoder::{Depth, Jt9Backend, Mode, Provenance, probe_executable_cancellable},
    radio::RfFootprint,
    slice::{AudioBlock, UsbSlice},
    slot::{Slot, SlotFramer},
    source::{GapKind, IqSource, ReadOutcome, SourceInfo},
    spectrum::{BINS, Spectrum},
    text::{TextDecoder, TextEvent},
};
pub use monitor::{Monitor, MonitorControl, VfoState};
use std::{
    collections::{BTreeMap, VecDeque},
    fmt,
    path::Path,
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicU64, Ordering::Relaxed},
        mpsc,
    },
    thread,
};

#[derive(Debug, Default, Clone)]
pub struct SessionStats {
    pub captured_samples: u64,
    /// Measured loss only. An overflow with unknown length never adds samples.
    pub dropped_samples: u64,
    pub overflows: u64,
    pub unknown_gaps: u64,
    pub slots_decoded: u64,
    pub slots_dropped: u64,
    pub slots_dropped_by_slice: BTreeMap<String, u64>,
    pub slots_failed_by_slice: BTreeMap<String, u64>,
    pub clipped_samples: u64,
    /// Live CW records discarded when the consumer cannot keep up, by slice name.
    pub cw_events_dropped: BTreeMap<String, u64>,
    pub audio_blocks_dropped_by_slice: BTreeMap<String, u64>,
    pub text_events_dropped: BTreeMap<String, u64>,
    pub digital_events_dropped: BTreeMap<String, u64>,
}

#[derive(Debug, Default)]
pub struct SessionProgress {
    captured_samples: AtomicU64,
    dropped_samples: AtomicU64,
    overflows: AtomicU64,
    unknown_gaps: AtomicU64,
    slots_decoded: AtomicU64,
    slots_dropped_by_slice: Mutex<BTreeMap<String, u64>>,
    slots_failed_by_slice: Mutex<BTreeMap<String, u64>>,
    clipped_samples: AtomicU64,
    cw_events_dropped: Mutex<BTreeMap<String, u64>>,
    audio_blocks_dropped_by_slice: Mutex<BTreeMap<String, u64>>,
    text_events_dropped: Mutex<BTreeMap<String, u64>>,
    digital_events_dropped: Mutex<BTreeMap<String, u64>>,
    /// Continuous-mode (CW, text) audio blocks queued for their decoder and
    /// not yet picked up. A live source never waits on a decoder, so a source
    /// that can outrun real time (a test fixture) polls this to avoid
    /// overflowing the bounded queue and having its oldest audio dropped.
    audio_blocks_pending: AtomicU64,
}

impl SessionProgress {
    fn new(slices: &[Slice]) -> Self {
        let progress = Self::default();
        progress.register_slices(slices);
        progress
    }

    fn register_slices(&self, slices: &[Slice]) {
        for counters in [&self.slots_dropped_by_slice, &self.slots_failed_by_slice] {
            let mut counters = counters.lock().unwrap();
            for slice in slices {
                counters.entry(slice.name.clone()).or_default();
            }
        }
        for (counters, keep) in [
            (
                &self.digital_events_dropped,
                (|m: Mode| m.period_nanos() > 0) as fn(Mode) -> bool,
            ),
            (&self.cw_events_dropped, |m: Mode| m == Mode::Cw),
            (&self.audio_blocks_dropped_by_slice, |m: Mode| {
                m.period_nanos() == 0
            }),
            (&self.text_events_dropped, |m: Mode| {
                m.period_nanos() == 0 && !matches!(m, Mode::Cw | Mode::Sstv)
            }),
        ] {
            let mut counters = counters.lock().unwrap();
            for slice in slices.iter().filter(|slice| keep(slice.mode)) {
                counters.entry(slice.name.clone()).or_default();
            }
        }
    }

    fn count(counters: &Mutex<BTreeMap<String, u64>>, slice: &str, count: u64) {
        *counters
            .lock()
            .unwrap()
            .get_mut(slice)
            .expect("registered slice") += count;
    }

    /// Audio blocks waiting for a continuous decoder, across all such slices.
    pub fn audio_blocks_pending(&self) -> u64 {
        self.audio_blocks_pending.load(Relaxed)
    }

    pub fn snapshot(&self) -> SessionStats {
        let snapshot = |counters: &Mutex<BTreeMap<String, u64>>| counters.lock().unwrap().clone();
        let slots_dropped_by_slice = snapshot(&self.slots_dropped_by_slice);
        SessionStats {
            captured_samples: self.captured_samples.load(Relaxed),
            dropped_samples: self.dropped_samples.load(Relaxed),
            overflows: self.overflows.load(Relaxed),
            unknown_gaps: self.unknown_gaps.load(Relaxed),
            slots_decoded: self.slots_decoded.load(Relaxed),
            slots_dropped: slots_dropped_by_slice.values().sum(),
            slots_dropped_by_slice,
            slots_failed_by_slice: snapshot(&self.slots_failed_by_slice),
            clipped_samples: self.clipped_samples.load(Relaxed),
            cw_events_dropped: snapshot(&self.cw_events_dropped),
            audio_blocks_dropped_by_slice: snapshot(&self.audio_blocks_dropped_by_slice),
            text_events_dropped: snapshot(&self.text_events_dropped),
            digital_events_dropped: snapshot(&self.digital_events_dropped),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Diagnostic {
    DroppedSlot {
        slice: String,
        mode: Mode,
        utc: time::OffsetDateTime,
    },
    ChecksumRejected {
        slice: String,
        utc: time::OffsetDateTime,
        df_hz: u32,
    },
    ContinuousFailed {
        slice: String,
        mode: Mode,
        error: String,
    },
    DecoderFailed {
        slice: String,
        mode: Mode,
        utc: time::OffsetDateTime,
        error: String,
    },
}

impl fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::DroppedSlot { slice, mode, utc } => {
                write!(
                    f,
                    "slice {slice} ({mode}): dropped overloaded live slot {utc}"
                )
            }
            Self::ChecksumRejected { slice, utc, df_hz } => write!(
                f,
                "slice {slice}: rejected JS8 checksum at {utc}, {df_hz} Hz"
            ),
            Self::ContinuousFailed { slice, mode, error } => write!(
                f,
                "slice {slice} ({mode}): continuous receiver failed: {error}; resetting"
            ),
            Self::DecoderFailed {
                slice,
                mode,
                utc,
                error,
            } => {
                write!(
                    f,
                    "slice {slice} ({mode}): decoder failed for live slot {utc}: {error}; retrying on next slot"
                )
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct CwRecord {
    pub lower_sideband: bool,
    /// Groups contiguous characters within the same slice and RF context.
    /// Both missing audio and dropped live events break continuity.
    pub segment: u64,
    pub slice: String,
    pub dial_hz: i64,
    pub provenance: Provenance,
    pub event: CwEvent,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TextRecord {
    pub lower_sideband: bool,
    pub mode: Mode,
    pub slice: String,
    pub dial_hz: i64,
    pub provenance: Provenance,
    pub segment: u64,
    pub event: TextEvent,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ReceiveRecord {
    Digital(Decode),
    Cw(CwRecord),
    Text(TextRecord),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub enum SlicePhase {
    Capturing,
    Gap,
    CaptureEnded,
    OutsideUsableSpan,
    CentreUnverified,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SliceState {
    pub slice: String,
    pub mode: Mode,
    pub phase: SlicePhase,
    pub receiver_id: String,
    pub session_id: u64,
    pub rf_epoch: u64,
    pub dial_hz: i64,
    pub offset_hz: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RfContext {
    pub receiver_id: String,
    pub session_id: u64,
    pub rf_epoch: u64,
    pub slice_id: String,
}

/// Session-scoped event bus. Slice names are unique within this source session.
#[derive(Clone, Debug, PartialEq)]
pub enum SessionEvent {
    Sstv(Box<crate::sstv::Scan>),
    Decode(ReceiveRecord),
    DecodeInEpoch {
        context: RfContext,
        record: ReceiveRecord,
    },
    SliceState(SliceState),
    VfoState(VfoState),
    BandRetuned(crate::radio::RetuneOutcome),
    BandRetuneRejected(String),
    Diagnostic(Diagnostic),
}

fn decode_event(context: Option<RfContext>, record: ReceiveRecord) -> SessionEvent {
    match context {
        Some(context) => SessionEvent::DecodeInEpoch { context, record },
        None => SessionEvent::Decode(record),
    }
}

const EVENT_CAPACITY: usize = 32;

// A live queue has independent allowances for CW, diagnostics and each digital
// slice. A slot's records occupy one entry regardless of record count (jt9
// output itself is bounded). No callback runs under the lock.
const DIGITAL_BATCH_CAPACITY: usize = 2;

// Keep bounded live events inline so capture does not allocate a box per update.
#[allow(clippy::large_enum_variant)]
enum DeliveryItem {
    Event(SessionEvent),
    StateBeforeBatch(SessionEvent),
    Digital {
        slice: String,
        context: Option<RfContext>,
        records: Vec<Decode>,
    },
    Wake,
}

#[derive(Default)]
struct LiveDelivery {
    pending: Mutex<VecDeque<DeliveryItem>>,
}

impl LiveDelivery {
    fn push(&self, mut item: DeliveryItem, progress: &SessionProgress) {
        let mut pending = self.pending.lock().unwrap();
        match &mut item {
            DeliveryItem::Event(SessionEvent::SliceState(state)) => {
                pending.retain(|entry| {
                    !matches!(entry,
                    DeliveryItem::Event(SessionEvent::SliceState(old)) if old.slice == state.slice)
                });
            }
            DeliveryItem::Event(SessionEvent::VfoState(state)) => {
                let same_vfo = |old: &VfoState| {
                    old.receiver_id == state.receiver_id && old.vfo_id == state.vfo_id
                };
                if pending.iter().any(|item| matches!(item,
                    DeliveryItem::Event(SessionEvent::VfoState(old))
                    | DeliveryItem::StateBeforeBatch(SessionEvent::VfoState(old))
                    if same_vfo(old) && (old.rf_epoch, old.revision) > (state.rf_epoch, state.revision))) {
                    return;
                }
                pending.retain(|item| !matches!(item, DeliveryItem::Event(SessionEvent::VfoState(old)) if same_vfo(old)));
            }
            DeliveryItem::Event(
                SessionEvent::BandRetuned(_) | SessionEvent::BandRetuneRejected(_),
            ) => {}
            DeliveryItem::Event(
                SessionEvent::Decode(ReceiveRecord::Cw(record))
                | SessionEvent::DecodeInEpoch {
                    record: ReceiveRecord::Cw(record),
                    ..
                },
            ) => {
                if pending
                    .iter()
                    .filter(|entry| {
                        matches!(
                            entry,
                            DeliveryItem::Event(
                                SessionEvent::Decode(ReceiveRecord::Cw(_))
                                    | SessionEvent::DecodeInEpoch {
                                        record: ReceiveRecord::Cw(_),
                                        ..
                                    }
                            )
                        )
                    })
                    .count()
                    >= EVENT_CAPACITY
                {
                    SessionProgress::count(&progress.cw_events_dropped, &record.slice, 1);
                    return;
                }
                // CW has no fragment index. Apply losses at enqueue time so
                // characters already waiting keep their original segment.
                record.segment += progress.cw_events_dropped.lock().unwrap()[&record.slice];
            }
            DeliveryItem::Event(
                SessionEvent::Decode(ReceiveRecord::Text(record))
                | SessionEvent::DecodeInEpoch {
                    record: ReceiveRecord::Text(record),
                    ..
                },
            ) => {
                if pending
                    .iter()
                    .filter(|entry| {
                        matches!(
                            entry,
                            DeliveryItem::Event(
                                SessionEvent::Decode(ReceiveRecord::Text(old))
                                    | SessionEvent::DecodeInEpoch {
                                        record: ReceiveRecord::Text(old),
                                        ..
                                    }
                            ) if old.slice == record.slice
                        )
                    })
                    .count()
                    >= EVENT_CAPACITY
                {
                    SessionProgress::count(&progress.text_events_dropped, &record.slice, 1);
                    return;
                }
            }
            DeliveryItem::Digital {
                slice,
                context,
                records,
            } => {
                if records.is_empty() {
                    return;
                }
                if pending
                    .iter()
                    .filter(|entry| {
                        matches!(entry,
                    DeliveryItem::Digital { slice: old, .. } if old == slice)
                    })
                    .count()
                    >= DIGITAL_BATCH_CAPACITY
                {
                    SessionProgress::count(
                        &progress.digital_events_dropped,
                        slice,
                        records.len() as u64,
                    );
                    return;
                }
                // A busy consumer must see the capture state before the batch it
                // governs. A sibling slice or the VFO can signal a gap first.
                // Protect at most one state per accepted batch from coalescing.
                if let Some(context) = context {
                    for entry in pending.iter_mut().rev() {
                        let DeliveryItem::Event(event) = entry else {
                            continue;
                        };
                        let relevant = match event {
                            SessionEvent::SliceState(s) => {
                                s.session_id == context.session_id
                                    && s.receiver_id == context.receiver_id
                                    && (s.slice == *slice || s.rf_epoch > context.rf_epoch)
                            }
                            SessionEvent::VfoState(v) => {
                                v.session_id == context.session_id
                                    && v.receiver_id == context.receiver_id
                                    && v.rf_epoch > context.rf_epoch
                            }
                            _ => false,
                        };
                        if relevant {
                            *entry = DeliveryItem::StateBeforeBatch(event.clone());
                            break;
                        }
                    }
                }
            }
            DeliveryItem::Event(SessionEvent::Sstv(scan)) => {
                // A completed picture carries all its pixels even if a slow
                // live consumer missed preview rows.
                let limit = if scan.complete.is_some() { 2 } else { 32 };
                let mut indices = pending
                    .iter()
                    .enumerate()
                    .filter_map(|(i, item)| match item {
                        DeliveryItem::Event(SessionEvent::Sstv(old))
                            if old.slice == scan.slice
                                && old.complete.is_some() == scan.complete.is_some() =>
                        {
                            Some(i)
                        }
                        _ => None,
                    });
                if let Some(i) = indices.next()
                    && indices.count() + 1 >= limit
                {
                    pending.remove(i);
                }
            }
            DeliveryItem::Event(SessionEvent::Diagnostic(_)) => {
                if pending
                    .iter()
                    .filter(|entry| {
                        matches!(entry, DeliveryItem::Event(SessionEvent::Diagnostic(_)))
                    })
                    .count()
                    >= EVENT_CAPACITY
                {
                    return;
                }
            }
            _ => unreachable!("only live events and slot batches enter the live queue"),
        }
        pending.push_back(item);
    }

    fn pop(&self) -> Option<DeliveryItem> {
        self.pending.lock().unwrap().pop_front()
    }
}

#[derive(Clone)]
struct EventSender<'a> {
    lower: bool,
    tx: mpsc::SyncSender<DeliveryItem>,
    live: Option<&'a LiveDelivery>,
    progress: &'a SessionProgress,
}

impl EventSender<'_> {
    fn publish(&self, item: DeliveryItem) -> Result<()> {
        if let Some(live) = self.live {
            live.push(item, self.progress);
            // A single outstanding wake is enough: the receiver drains the
            // queue before waiting again, and a full wake channel never blocks.
            match self.tx.try_send(DeliveryItem::Wake) {
                Ok(()) | Err(mpsc::TrySendError::Full(_)) => Ok(()),
                Err(mpsc::TrySendError::Disconnected(_)) => {
                    Err("event receiver disconnected".into())
                }
            }
        } else {
            self.tx
                .send(item)
                .map_err(|_| "event receiver disconnected".into())
        }
    }

    fn send(&self, event: SessionEvent) -> Result<()> {
        if let SessionEvent::Decode(record) | SessionEvent::DecodeInEpoch { record, .. } = &event {
            crate::recording::decode(record);
        }
        self.publish(DeliveryItem::Event(event))
    }

    fn digital(
        &self,
        slice: String,
        context: Option<RfContext>,
        mut records: Vec<Decode>,
    ) -> Result<()> {
        for record in &mut records {
            record.lower_sideband = self.lower;
            if self.live.is_some() {
                record.provenance = Provenance::Live;
            }
        }
        if self.live.is_some() {
            for record in &records {
                crate::recording::digital(record);
            }
            self.publish(DeliveryItem::Digital {
                slice,
                context,
                records,
            })
        } else {
            for record in records {
                self.send(decode_event(
                    context.clone(),
                    ReceiveRecord::Digital(record),
                ))?;
            }
            Ok(())
        }
    }
}

fn dispatch(item: DeliveryItem, consume: &mut impl FnMut(SessionEvent)) {
    match item {
        DeliveryItem::Event(event) | DeliveryItem::StateBeforeBatch(event) => consume(event),
        DeliveryItem::Digital {
            records, context, ..
        } => {
            for record in records {
                consume(decode_event(
                    context.clone(),
                    ReceiveRecord::Digital(record),
                ));
            }
        }
        DeliveryItem::Wake => unreachable!("wake is not a session event"),
    }
}

#[derive(Default)]
struct Pending {
    slots: VecDeque<(Slot, Option<RfContext>, u64)>,
    // A segment ends at the gap, but the next one starts only on reanchor.
    ended_through: Option<u64>,
    audio: VecDeque<AudioWork>,
    closed: bool,
}

type Queue = (Mutex<Pending>, Condvar);

enum SlotBackend {
    Jt9(Jt9Backend),
    Js8(crate::js8::Js8Backend),
}

impl SlotBackend {
    #[cfg(all(test, unix))]
    fn set_timeout(&mut self, timeout: std::time::Duration) {
        match self {
            Self::Jt9(decoder) => decoder.set_timeout(timeout),
            Self::Js8(_) => unreachable!(),
        }
    }

    fn finish_segment(&mut self) -> Vec<Decode> {
        match self {
            Self::Jt9(_) => Vec::new(),
            Self::Js8(decoder) => decoder.finish_segment(),
        }
    }

    fn decode_slot(
        &mut self,
        slot: Slot,
        cancel: &Cancel,
        rejections: &mut Vec<crate::js8::Js8ChecksumRejection>,
    ) -> Result<Vec<Decode>> {
        match self {
            Self::Jt9(decoder) => decoder.decode_slot(slot, cancel),
            Self::Js8(decoder) => decoder.decode_with_rejections(slot, cancel, rejections),
        }
    }
}

enum CaptureDecoder {
    Slotted(SlotFramer),
    Continuous(time::OffsetDateTime),
}

impl CaptureDecoder {
    fn new(
        mode: Mode,
        start: time::OffsetDateTime,
        slice: &mut UsbSlice,
        is_audio: bool,
    ) -> Result<Self> {
        Ok(if mode.period_nanos() == 0 {
            Self::Continuous(start)
        } else {
            slice.align_to_slot_clock(start);
            Self::Slotted(SlotFramer::for_source(start, mode, is_audio)?)
        })
    }
}

struct AudioWork {
    block: AudioBlock,
    anchor: time::OffsetDateTime,
    segment: u64,
    context: Option<RfContext>,
    replay_eof: bool,
}

const AUDIO_QUEUE_CAPACITY: usize = 8;

enum ContinuousReceiver {
    Sstv(Box<crate::sstv::Decoder>),
    Cw(Box<CwDecoder>),
    Text(Box<TextDecoder>),
}

impl ContinuousReceiver {
    fn new(
        mode: Mode,
        anchor: time::OffsetDateTime,
        manual: Option<crate::sstv::Format>,
    ) -> Result<Self> {
        if mode == Mode::Sstv {
            Ok(Self::Sstv(Box::new(crate::sstv::Decoder::new(
                anchor, manual,
            ))))
        } else if mode == Mode::Cw {
            Ok(Self::Cw(Box::new(CwDecoder::new(anchor))))
        } else {
            Ok(Self::Text(Box::new(TextDecoder::new(mode, anchor)?)))
        }
    }
}

fn continuous_worker(
    queue: &Queue,
    cancel: &Cancel,
    tx: &EventSender<'_>,
    identity: (String, Mode, i64, Option<crate::sstv::Format>),
    live: bool,
) -> Result<()> {
    let (slice, mode, dial_hz, manual) = identity;
    let provenance = if live {
        Provenance::Live
    } else {
        Provenance::Replay
    };
    let mut receiver = None;
    let mut previous = None;
    let mut origin = 0;
    let mut segment = 0;
    loop {
        let AudioWork {
            mut block,
            anchor,
            segment: source_segment,
            context,
            replay_eof,
        } = {
            let mut state = queue.0.lock().unwrap();
            while state.audio.is_empty() && !state.closed && !cancel.is_cancelled() {
                state = queue
                    .1
                    .wait_timeout(state, std::time::Duration::from_millis(100))
                    .unwrap()
                    .0;
            }
            if cancel.is_cancelled() {
                break;
            }
            let Some(work) = state.audio.pop_front() else {
                break;
            };
            tx.progress.audio_blocks_pending.fetch_sub(1, Relaxed);
            queue.1.notify_all();
            work
        };
        let result = (|| -> Result<()> {
            if receiver.is_none() || previous != Some((source_segment, block.first_index)) {
                origin = block.first_index;
                segment += 1;
                let utc = anchor
                    + time::Duration::nanoseconds(
                        (i128::from(origin) * 1_000_000_000 / i128::from(block.rate_hz)) as i64,
                    );
                receiver = Some(ContinuousReceiver::new(mode, utc, manual)?);
            }
            previous = Some((source_segment, block.first_index + block.mono.len() as u64));
            block.first_index -= origin;
            match receiver.as_mut().unwrap() {
                ContinuousReceiver::Sstv(decoder) => {
                    let mut result = Ok(());
                    decoder.push(&block.mono, &slice, dial_hz, |scan| {
                        if !scan.rows.is_empty() {
                            result = tx.send(SessionEvent::Sstv(Box::new(scan)));
                        }
                    });
                    result?;
                }
                ContinuousReceiver::Cw(decoder) => {
                    let mut events = decoder.push(block)?;
                    if replay_eof && !cancel.is_cancelled() {
                        decoder.finish_replay(&mut events);
                    }
                    for event in events {
                        tx.send(decode_event(
                            context.clone(),
                            ReceiveRecord::Cw(CwRecord {
                                lower_sideband: tx.lower,
                                segment,
                                slice: slice.clone(),
                                dial_hz,
                                provenance,
                                event,
                            }),
                        ))?;
                    }
                }
                ContinuousReceiver::Text(decoder) => {
                    for event in decoder.push(block)? {
                        tx.send(decode_event(
                            context.clone(),
                            ReceiveRecord::Text(TextRecord {
                                lower_sideband: tx.lower,
                                mode,
                                slice: slice.clone(),
                                dial_hz,
                                provenance,
                                segment,
                                event,
                            }),
                        ))?;
                    }
                }
            }
            Ok(())
        })();
        if let Err(error) = result {
            receiver = None;
            tx.send(SessionEvent::Diagnostic(Diagnostic::ContinuousFailed {
                slice: slice.clone(),
                mode,
                error: error.to_string(),
            }))?;
        }
    }
    Ok(())
}

struct SliceCapture {
    origin: time::OffsetDateTime,
    name: String,
    dial_hz: i64,
    footprint: RfFootprint,
    offset_hz: i64,
    mode: Mode,
    slice: UsbSlice,
    capture_decoder: CaptureDecoder,
    last_slot: Option<time::OffsetDateTime>,
    paused: Option<SlicePhase>,
    receiver_id: Option<String>,
    session_id: u64,
    rf_epoch: u64,
    segment: u64,
}

impl SliceCapture {
    fn state(&self, phase: SlicePhase) -> SliceState {
        SliceState {
            slice: self.name.clone(),
            mode: self.mode,
            phase: if phase == SlicePhase::Capturing {
                self.paused.unwrap_or(phase)
            } else {
                phase
            },
            receiver_id: self.receiver_id.clone().unwrap_or_else(|| "default".into()),
            session_id: self.session_id,
            rf_epoch: self.rf_epoch,
            dial_hz: self.dial_hz,
            offset_hz: self.paused.is_none().then_some(self.offset_hz),
        }
    }

    fn context(&self) -> Option<RfContext> {
        Some(RfContext {
            receiver_id: self.receiver_id.clone()?,
            session_id: self.session_id,
            rf_epoch: self.rf_epoch,
            slice_id: self.name.clone(),
        })
    }

    fn notify_gap(
        &self,
        queue: &Queue,
        send_state: impl FnOnce(&Self, SlicePhase) -> Result<()>,
    ) -> Result<()> {
        // Publish the gap before waking the JS8 worker to flush the old segment.
        send_state(self, SlicePhase::Gap)?;
        if self.mode.js8_speed().is_some() {
            queue.0.lock().unwrap().ended_through = Some(self.segment);
            queue.1.notify_one();
        }
        Ok(())
    }

    fn reanchor(&mut self, info: SourceInfo, lower: bool, is_audio: bool) -> Result<()> {
        self.origin = info.start_utc;
        self.offset_hz = self.dial_hz - info.rf_center_hz;
        self.segment += 1;
        if self.paused.is_some() {
            return Ok(());
        }
        self.slice = UsbSlice::for_receive(
            info.rate_hz,
            self.offset_hz,
            lower,
            self.mode,
            self.dial_hz,
            is_audio,
        )?;
        self.capture_decoder =
            CaptureDecoder::new(self.mode, info.start_utc, &mut self.slice, is_audio)?;
        Ok(())
    }

    fn audio(
        &mut self,
        audio: AudioBlock,
        queue: &Queue,
        live: bool,
        cancel: &Cancel,
        progress: &SessionProgress,
    ) -> Result<Vec<Slot>> {
        crate::recording::audio(&self.name, self.origin, self.dial_hz, &audio);
        match &mut self.capture_decoder {
            CaptureDecoder::Slotted(framer) => framer.push(audio),
            CaptureDecoder::Continuous(anchor) => {
                let mut state = queue.0.lock().unwrap();
                while state.audio.len() == AUDIO_QUEUE_CAPACITY && !live && !cancel.is_cancelled() {
                    state = queue
                        .1
                        .wait_timeout(state, std::time::Duration::from_millis(100))
                        .unwrap()
                        .0;
                }
                if cancel.is_cancelled() {
                    return Ok(Vec::new());
                }
                if state.audio.len() == AUDIO_QUEUE_CAPACITY {
                    // A filter tail is part of the last input block. It must
                    // not evict a full block or cross a discontinuity.
                    if self.mode != Mode::Cw && self.slice.is_finished() {
                        if let Some(last) = state.audio.back_mut()
                            && last.segment == self.segment
                            && last.block.rate_hz == audio.rate_hz
                            && last
                                .block
                                .first_index
                                .checked_add(last.block.mono.len() as u64)
                                == Some(audio.first_index)
                        {
                            last.block.mono.extend(audio.mono);
                        } else {
                            SessionProgress::count(
                                &progress.audio_blocks_dropped_by_slice,
                                &self.name,
                                1,
                            );
                        }
                        return Ok(Vec::new());
                    }
                    state.audio.pop_front();
                    progress.audio_blocks_pending.fetch_sub(1, Relaxed);
                    SessionProgress::count(&progress.audio_blocks_dropped_by_slice, &self.name, 1);
                }
                progress.audio_blocks_pending.fetch_add(1, Relaxed);
                state.audio.push_back(AudioWork {
                    block: audio,
                    anchor: *anchor,
                    segment: self.segment,
                    context: self.context(),
                    // Queue closure alone can also mean a failure or retune.
                    replay_eof: !live && self.slice.is_finished(),
                });
                queue.1.notify_all();
                Ok(Vec::new())
            }
        }
    }

    // The filter can hold the end of a full slot at the old dial. A retune
    // does not terminate a continuous text stream like EOF does.
    fn finish_slot(
        &mut self,
        queue: &Queue,
        live: bool,
        cancel: &Cancel,
        progress: &SessionProgress,
        tx: &EventSender<'_>,
    ) -> Result<()> {
        if self.paused.is_none()
            && matches!(self.capture_decoder, CaptureDecoder::Slotted(_))
            && !cancel.is_cancelled()
            && let Some(audio) = self.slice.finish()?
        {
            let slots = self.audio(audio, queue, live, cancel, progress)?;
            self.enqueue(slots, queue, live, cancel, progress, tx);
        }
        Ok(())
    }

    fn enqueue(
        &mut self,
        slots: Vec<Slot>,
        queue: &Queue,
        live: bool,
        cancel: &Cancel,
        progress: &SessionProgress,
        tx: &EventSender<'_>,
    ) {
        for slot in slots {
            // A fresh receipt-time anchor can overlap a completed UTC slot.
            if self.last_slot.is_some_and(|utc| slot.utc <= utc) {
                continue;
            }
            self.last_slot = Some(slot.utc);
            let mut state = queue.0.lock().unwrap();
            while state.slots.len() == 2 && !live && !cancel.is_cancelled() {
                state = queue
                    .1
                    .wait_timeout(state, std::time::Duration::from_millis(100))
                    .unwrap()
                    .0;
            }
            if cancel.is_cancelled() {
                break;
            }
            // Live capture cannot wait for any decoder. Only this slice loses its oldest slot.
            let dropped = if state.slots.len() == 2 {
                SessionProgress::count(&progress.slots_dropped_by_slice, &self.name, 1);
                state.slots.pop_front()
            } else {
                None
            };
            progress.clipped_samples.fetch_add(slot.clipped, Relaxed);
            state.slots.push_back((slot, self.context(), self.segment));
            queue.1.notify_all();
            drop(state);
            if let Some((dropped, _, _)) = dropped {
                let _ = tx.send(SessionEvent::Diagnostic(Diagnostic::DroppedSlot {
                    slice: self.name.clone(),
                    mode: self.mode,
                    utc: dropped.utc,
                }));
            }
        }
    }
}

/// Receives an FFT row, or None on an IQ discontinuity.
pub type SpectrumObserver<'a> = dyn FnMut(SourceInfo, Option<[u8; BINS]>) + Send + 'a;

/// Replace configured decoder slices when selecting a new live RX band.
pub struct CentreRetune {
    pub center_hz: i64,
    pub slices: Vec<Slice>,
}

type DecoderSlices = Vec<(SliceCapture, Option<SlotBackend>)>;

fn record_retune_discard(total: &mut u64, samples: u64) -> Result<()> {
    *total = total
        .checked_add(samples)
        .ok_or("The retune sample count is too large.")?;
    Ok(())
}

struct PreparedBand {
    external: Option<crate::radio::RetuneOutcome>,
    request: CentreRetune,
    slices: DecoderSlices,
}

#[cfg(test)]
enum GateEvent {
    CaptureProgress,
    Release,
}

#[cfg(test)]
struct CaptureGate {
    events: mpsc::Receiver<GateEvent>,
    timeout: std::time::Duration,
}

#[cfg(test)]
impl CaptureGate {
    fn new(timeout: std::time::Duration) -> (mpsc::Sender<GateEvent>, Self) {
        let (sender, events) = mpsc::channel();
        (sender, Self { events, timeout })
    }

    fn wait(&self) -> Result<()> {
        // Debug DSP can be slow. Only a lack of progress should trip this timeout.
        loop {
            match self.events.recv_timeout(self.timeout)? {
                GateEvent::CaptureProgress => {}
                GateEvent::Release => return Ok(()),
            }
        }
    }
}

/// Tracks continuous capture with at least one active slice, independently of event delivery.
#[derive(Clone, Default)]
pub struct CaptureWatch(Arc<Mutex<Option<Cancel>>>);

impl CaptureWatch {
    /// A fresh child of the current segment. Recovery never revives an old child.
    pub fn current(&self) -> Option<Cancel> {
        self.0
            .lock()
            .unwrap()
            .as_ref()
            .filter(|cancel| !cancel.is_cancelled())
            .map(Cancel::child)
    }

    fn begin(
        &self,
        parent: &Cancel,
        decoding: bool,
        losses: Vec<crate::CaptureLoss>,
    ) -> CaptureSegment {
        // A driver can fail while this thread is blocked in a read or a dial
        // check. Revoke transmit permission without cancelling error delivery.
        let cancel = parent.child_with_capture_losses(losses);
        *self.0.lock().unwrap() = decoding.then(|| cancel.clone());
        CaptureSegment(cancel)
    }
}

struct CaptureSegment(Cancel);

impl Drop for CaptureSegment {
    fn drop(&mut self) {
        self.0.cancel();
    }
}

/// A single-use decoding session. Running it consumes the source and DSP state.
pub struct Session {
    callsigns: crate::callsigns::Callsigns,
    progress: Arc<SessionProgress>,
    pub(crate) capture: CaptureWatch,
    source: Box<dyn IqSource>,
    jt9: std::path::PathBuf,
    depth: Depth,
    slices: DecoderSlices,
    configs: Vec<Slice>,
    #[cfg(test)]
    continuous_gate: Option<CaptureGate>,
}

impl Session {
    pub fn with_callsigns(mut self, callsigns: crate::callsigns::Callsigns) -> Self {
        self.callsigns = callsigns;
        self
    }

    pub fn new(
        source: Box<dyn IqSource>,
        slice_name: String,
        offset_hz: i64,
        jt9: &Path,
    ) -> Result<Self> {
        Self::new_multi(
            source,
            &[Slice {
                name: slice_name,
                offset_hz,
                mode: Mode::Ft8,
                decoder: "jt9".into(),
            }],
            jt9,
        )
    }

    pub fn new_multi(source: Box<dyn IqSource>, slices: &[Slice], jt9: &Path) -> Result<Self> {
        Self::new_multi_with_depth(source, slices, jt9, Depth::Normal)
    }

    pub fn new_multi_with_depth(
        source: Box<dyn IqSource>,
        slices: &[Slice],
        jt9: &Path,
        depth: Depth,
    ) -> Result<Self> {
        Self::new_multi_cancellable(source, slices, jt9, depth, &Cancel::new())
    }

    /// Allows cancellation while qualifying JS8 helpers during session setup.
    pub fn new_multi_cancellable(
        source: Box<dyn IqSource>,
        slices: &[Slice],
        jt9: &Path,
        depth: Depth,
        cancel: &Cancel,
    ) -> Result<Self> {
        let is_audio = source.is_audio();
        if is_audio && slices.iter().any(|slice| slice.offset_hz != 0) {
            return Err("Audio input requires zero offset. Tune on the radio.".into());
        }
        let progress = Arc::new(SessionProgress::new(slices));
        let configs = slices.to_vec();
        let mut slices = Self::build_slices(
            source.info(),
            source.lower_sideband(),
            is_audio,
            slices,
            jt9,
            depth,
            cancel,
        )?;
        if source.has_unverified_retune() {
            for (slice, _) in &mut slices {
                slice.paused = Some(SlicePhase::CentreUnverified);
            }
        }
        Ok(Self {
            callsigns: Default::default(),
            progress,
            configs,
            capture: CaptureWatch::default(),
            source,
            jt9: jt9.into(),
            depth,
            slices,
            #[cfg(test)]
            continuous_gate: None,
        })
    }

    fn build_slices(
        info: SourceInfo,
        lower: bool,
        is_audio: bool,
        slices: &[Slice],
        jt9: &Path,
        depth: Depth,
        cancel: &Cancel,
    ) -> Result<Vec<(SliceCapture, Option<SlotBackend>)>> {
        let frequencies =
            checked_slice_frequencies(slices, info.rate_hz, info.rf_center_hz, lower, is_audio)?;
        slices
            .iter()
            .zip(frequencies)
            .map(|(config, (dial, footprint))| {
                let mut slice = UsbSlice::for_receive(
                    info.rate_hz,
                    config.offset_hz,
                    lower,
                    config.mode,
                    dial,
                    is_audio,
                )?;
                Ok((
                    SliceCapture {
                        origin: info.start_utc,
                        name: config.name.clone(),
                        dial_hz: dial,
                        footprint,
                        offset_hz: config.offset_hz,
                        mode: config.mode,
                        capture_decoder: CaptureDecoder::new(
                            config.mode,
                            info.start_utc,
                            &mut slice,
                            is_audio,
                        )?,
                        slice,
                        last_slot: None,
                        paused: None,
                        receiver_id: None,
                        session_id: 0,
                        rf_epoch: 0,
                        segment: 0,
                    },
                    if config.mode.period_nanos() == 0 {
                        None
                    } else if config.mode.js8_speed().is_some() {
                        Some(SlotBackend::Js8(crate::js8::Js8Backend::with_cancel(
                            config.mode,
                            config.name.clone(),
                            dial,
                            cancel,
                        )?))
                    } else {
                        Some(SlotBackend::Jt9(Jt9Backend::with_depth(
                            jt9,
                            config.name.clone(),
                            dial,
                            config.mode,
                            depth,
                        )?))
                    },
                ))
            })
            .collect::<Result<Vec<_>>>()
    }

    /// May be polled while capture or decoding is in flight, and after failure.
    pub fn progress(&self) -> Arc<SessionProgress> {
        Arc::clone(&self.progress)
    }

    pub fn capture_watch(&self) -> CaptureWatch {
        self.capture.clone()
    }

    pub fn run(self, cancel: &Cancel, consume: impl FnMut(Decode)) -> Result<SessionStats> {
        self.run_with_diagnostics(cancel, consume, |_| {})
    }

    pub fn run_with_diagnostics(
        self,
        cancel: &Cancel,
        consume: impl FnMut(Decode),
        diagnostic: impl FnMut(Diagnostic),
    ) -> Result<SessionStats> {
        self.run_observed(cancel, consume, diagnostic, None)
    }

    pub fn run_observed(
        self,
        cancel: &Cancel,
        mut consume: impl FnMut(Decode),
        diagnostic: impl FnMut(Diagnostic),
        observer: Option<&mut SpectrumObserver<'_>>,
    ) -> Result<SessionStats> {
        if self
            .slices
            .iter()
            .any(|(slice, _)| slice.mode.period_nanos() == 0)
        {
            return Err("streaming reception requires the receive-record callback".into());
        }
        self.run_received(
            cancel,
            |record| {
                if let ReceiveRecord::Digital(decode) = record {
                    consume(decode);
                }
            },
            diagnostic,
            observer,
        )
    }

    pub fn run_received(
        self,
        cancel: &Cancel,
        mut consume: impl FnMut(ReceiveRecord),
        mut diagnostic: impl FnMut(Diagnostic),
        observer: Option<&mut SpectrumObserver<'_>>,
    ) -> Result<SessionStats> {
        self.run_events(
            cancel,
            |event| match event {
                SessionEvent::Decode(record) | SessionEvent::DecodeInEpoch { record, .. } => {
                    consume(record)
                }
                SessionEvent::Diagnostic(message) => diagnostic(message),
                SessionEvent::Sstv(_)
                | SessionEvent::SliceState(_)
                | SessionEvent::VfoState(_)
                | SessionEvent::BandRetuned(_)
                | SessionEvent::BandRetuneRejected(_) => {}
            },
            observer,
        )
    }

    // Stamp queued slots at capture time because decoding can finish after IQ resumes.
    pub(crate) fn set_slot_origin(&mut self, receiver: &str, session_id: u64, epoch: u64) {
        for (slice, decoder) in &mut self.slices {
            if decoder.is_some() {
                slice.receiver_id = Some(receiver.to_owned());
                slice.session_id = session_id;
                slice.rf_epoch = epoch;
            }
        }
    }

    pub fn run_events(
        self,
        cancel: &Cancel,
        consume: impl FnMut(SessionEvent),
        observer: Option<&mut SpectrumObserver<'_>>,
    ) -> Result<SessionStats> {
        self.run_internal(cancel, consume, observer, None, None)
    }

    /// Fixed-tuning session with capture-time RF context for slotted decodes.
    /// Replays keep their untagged records and never call the state observer.
    /// Continuous modes retain their normal records and segment counters.
    /// For live sources, `on_state` runs on the capture thread before state
    /// updates are coalesced for `consume`. It must not wait for that consumer.
    /// CaptureEnded precedes any final decoder work on buffered samples.
    /// A live receiver panic still notifies the observer of capture end.
    /// An observer panic cancels the session without calling the observer again.
    pub fn run_with_slot_epochs(
        self,
        cancel: &Cancel,
        on_state: impl Fn(&SliceState) + Sync,
        consume: impl FnMut(SessionEvent),
    ) -> Result<SessionStats> {
        self.run_with_slot_epochs_and_spectrum(cancel, on_state, consume, None)
    }

    /// Like [`Self::run_with_slot_epochs`], with an optional full-band spectrum observer.
    pub fn run_with_slot_epochs_and_spectrum(
        mut self,
        cancel: &Cancel,
        on_state: impl Fn(&SliceState) + Sync,
        consume: impl FnMut(SessionEvent),
        observer: Option<&mut SpectrumObserver<'_>>,
    ) -> Result<SessionStats> {
        if !self.source.is_live() {
            return self.run_events(cancel, consume, observer);
        }
        for (slice, decoder) in &mut self.slices {
            if decoder.is_some() {
                slice.receiver_id = Some("default".into());
            }
        }
        self.run_internal(cancel, consume, observer, None, Some(&on_state))
    }

    pub fn run_monitored(
        self,
        cancel: &Cancel,
        consume: impl FnMut(SessionEvent),
        monitor: Monitor<'_>,
    ) -> Result<SessionStats> {
        self.run_internal(cancel, consume, None, Some(monitor), None)
    }

    fn run_internal(
        self,
        cancel: &Cancel,
        mut consume: impl FnMut(SessionEvent),
        mut observer: Option<&mut SpectrumObserver<'_>>,
        monitor: Option<Monitor<'_>>,
        on_state: Option<&(dyn Fn(&SliceState) + Sync)>,
    ) -> Result<SessionStats> {
        let live_delivery = self.source.is_live().then(LiveDelivery::default);
        let (tx, rx) = mpsc::sync_channel(if live_delivery.is_some() {
            1
        } else {
            EVENT_CAPACITY
        });
        let Self {
            callsigns,
            progress,
            capture: capture_watch,
            mut source,
            mut configs,
            jt9,
            depth,
            mut slices,
            #[cfg(test)]
            mut continuous_gate,
        } = self;
        thread::scope(|scope| {
            let _cancel_on_panic = crate::CancelOnPanic(cancel);
            let tx = EventSender {
                lower: false,
                tx,
                live: live_delivery.as_ref(),
                progress: &progress,
            };
            let mut monitor =
                monitor.map(|monitor| monitor::Runtime::start(monitor, scope, tx.clone(), cancel));
            let progress = &*progress;
            let capture_tx = tx.clone();
            let capture = scope.spawn(move || -> Result<()> {
                if monitor.is_some() {
                    source.set_interactive(true);
                }
                loop {
                    for (_, backend) in &mut slices {
                        if let Some(SlotBackend::Jt9(decoder)) = backend {
                            decoder.callsigns = callsigns.clone();
                        }
                    }
                    if let Some(runtime) = &monitor {
                        for (slice, _) in &mut slices {
                            slice.session_id = runtime.state.session_id;
                            slice.receiver_id = Some(runtime.state.receiver_id.clone());
                            slice.rf_epoch = runtime.state.rf_epoch;
                        }
                    }
                    // A TCI read can change the sideband before poll_dial reports a retune.
                    let was_lower = source.lower_sideband();
                    let Some(prepared) = Self::run_capture_epoch(
                        &mut *source,
                        slices,
                        (&jt9, depth, &configs),
                        cancel,
                        &capture_watch,
                        &capture_tx,
                        on_state,
                        &mut observer,
                        &mut monitor,
                        #[cfg(test)]
                        &mut continuous_gate,
                    )?
                    else {
                        break;
                    };
                    if cancel.is_cancelled() {
                        break;
                    }
                    let request = prepared.request;
                    let old = source.info();
                    let outcome = if let Some(outcome) = prepared.external {
                        outcome
                    } else {
                        crate::radio::RadioControl::set_rx_center(
                            &mut *source,
                            request.center_hz,
                            cancel,
                        )?
                    };
                    if outcome.info.rf_center_hz != request.center_hz
                        || outcome.info.rate_hz != old.rate_hz
                    {
                        return Err("receiver settings differ from retune request".into());
                    }
                    progress.register_slices(&request.slices);
                    configs = request.slices;
                    slices = prepared.slices;
                    for (slice, _) in &mut slices {
                        slice.capture_decoder = CaptureDecoder::new(
                            slice.mode,
                            outcome.info.start_utc,
                            &mut slice.slice,
                            source.is_audio(),
                        )?;
                        if outcome.provenance != crate::radio::CentreProvenance::Verified {
                            slice.paused = Some(SlicePhase::CentreUnverified);
                        }
                    }
                    let preferred = slices
                        .first()
                        .map_or(outcome.info.rf_center_hz, |(slice, _)| slice.dial_hz);
                    capture_tx.send(SessionEvent::BandRetuned(outcome))?;
                    if let Some(runtime) = &mut monitor {
                        if prepared.external.is_some() {
                            let lower = source.lower_sideband();
                            if lower == was_lower {
                                runtime.state.plan.dial_hz = preferred;
                            } else {
                                runtime.follow_dial(preferred, lower);
                            }
                        }
                        runtime.finish_band(outcome, preferred, &capture_tx)?;
                    }
                    if let Some(observer) = &mut observer {
                        observer(outcome.info, None);
                    }
                }
                Ok(())
            });
            drop(tx);
            for event in rx {
                if let Some(delivery) = &live_delivery {
                    while let Some(item) = delivery.pop() {
                        dispatch(item, &mut consume);
                    }
                } else {
                    dispatch(event, &mut consume);
                }
            }
            capture.join().map_err(|_| "capture worker panicked")??;
            Ok(progress.snapshot())
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn run_capture_epoch(
        source: &mut dyn IqSource,
        slices: Vec<(SliceCapture, Option<SlotBackend>)>,
        (jt9, depth, configs): (&Path, Depth, &[Slice]),
        cancel: &Cancel,
        capture: &CaptureWatch,
        capture_tx: &EventSender<'_>,
        on_state: Option<&(dyn Fn(&SliceState) + Sync)>,
        observer: &mut Option<&mut SpectrumObserver<'_>>,
        monitor: &mut Option<monitor::Runtime>,
        #[cfg(test)] continuous_gate: &mut Option<CaptureGate>,
    ) -> Result<Option<PreparedBand>> {
        let progress = capture_tx.progress;
        // Earlier epochs' workers have been joined; whatever they left queued is gone.
        progress.audio_blocks_pending.store(0, Relaxed);
        let live = source.is_live();
        let (mut slices, decoders): (Vec<_>, Vec<_>) = slices.into_iter().unzip();
        let lower = source.lower_sideband();
        let sender = EventSender {
            lower,
            ..capture_tx.clone()
        };
        let capture_tx = &sender;
        let on_state = std::cell::Cell::new(on_state.filter(|_| live));
        let send_state = |slice: &SliceCapture, phase| {
            let state = slice.state(phase);
            // The consumer may still be handling old decodes when the live queue
            // replaces a gap with the next capture state.
            // Leave a panicking observer disarmed so shutdown cannot re-enter it.
            if let Some(observe) = on_state.take() {
                observe(&state);
                on_state.set(Some(observe));
            }
            capture_tx.send(SessionEvent::SliceState(state))
        };
        // Revoke live eligibility before the filter can finish another slot.
        // The queued end event still follows the drain for ordinary consumers.
        let end_capture = |slices: &[SliceCapture]| {
            if let Some(observe) = on_state.take() {
                for slice in slices {
                    observe(&slice.state(SlicePhase::CaptureEnded));
                }
            }
        };
        let identities: Vec<_> = slices
            .iter()
            .zip(configs)
            .map(|(slice, config)| {
                (
                    slice.name.clone(),
                    slice.mode,
                    slice.dial_hz,
                    config.sstv_format(),
                )
            })
            .collect();
        let footprints: Vec<_> = slices.iter().map(|slice| slice.footprint).collect();
        let queues: Vec<_> = (0..slices.len())
            .map(|_| (Mutex::new(Pending::default()), Condvar::new()))
            .collect();
        thread::scope(|scope| {
            let _cancel_on_panic = crate::CancelOnPanic(cancel);
            let workers: Vec<_> = decoders
                .into_iter()
                .zip(&queues)
                .zip(identities)
                .map(|((decoder, queue), (slice, mode, dial_hz,manual))| {
                    let tx = capture_tx.clone();
                    #[cfg(test)]
                    let gate = decoder.is_none().then(|| continuous_gate.take()).flatten();
                    scope.spawn(move || -> Result<()> {
                        let _cancel_on_panic = crate::CancelOnPanic(cancel);
                        let Some(mut decoder) = decoder else {
                            #[cfg(test)]
                            if let Some(gate) = gate { gate.wait()?; }
                            return continuous_worker(queue, cancel, &tx, (slice, mode, dial_hz,manual), live);
                        };
                        let result = (|| {
                            let mut last_segment = None;
                            let mut context: Option<RfContext> = None;
                            'worker: loop {
                                let (slot, slot_context, segment) = {
                                    let mut state = queue.0.lock().unwrap();
                                    while state.slots.is_empty() && !state.closed && !cancel.is_cancelled() {
                                        // Queued slots already carry their segment and must drain first.
                                        if let Some(last) = last_segment
                                            && state.ended_through.is_some_and(|end| last <= end)
                                        {
                                            drop(state);
                                            last_segment = None;
                                            tx.digital(slice.clone(), context.take(), decoder.finish_segment())?;
                                            continue 'worker;
                                        }
                                        state = queue.1.wait_timeout(state, std::time::Duration::from_millis(100)).unwrap().0;
                                    }
                                    if cancel.is_cancelled() { break; }
                                    let Some(slot) = state.slots.pop_front() else { break; };
                                    queue.1.notify_all();
                                    slot
                                };
                                if last_segment.is_some_and(|previous| previous != segment) {
                                    tx.digital(slice.clone(), context.take(), decoder.finish_segment())?;
                                }
                                let utc = slot.utc;
                                let mut rejections = Vec::new();
                                let decoded = decoder.decode_slot(slot, cancel, &mut rejections);
                                if cancel.is_cancelled() {
                                    break;
                                }
                                for rejection in rejections {
                                    capture_tx.send(SessionEvent::Diagnostic(Diagnostic::ChecksumRejected {
                                        slice: rejection.slice,
                                        utc: rejection.slot_utc,
                                        df_hz: rejection.df_hz,
                                    }))?;
                                }
                                let records = match decoded {
                                    Ok(records) => records,
                                    Err(error) => {
                                        SessionProgress::count(&progress.slots_failed_by_slice, &slice, 1);
                                        if !live {
                                            return Err(format!("slice {slice} ({mode}): decoder failed for replay slot {utc}: {error}").into());
                                        }
                                        // Only earlier accepted slots contribute to this partial.
                                        last_segment = None;
                                        tx.digital(slice.clone(), context.take(), decoder.finish_segment())?;
                                        capture_tx.send(SessionEvent::Diagnostic(Diagnostic::DecoderFailed {
                                            slice: slice.clone(), mode, utc, error: error.to_string(),
                                        }))?;
                                        continue;
                                    }
                                };
                                last_segment = Some(segment);
                                context = slot_context;
                                capture_tx.digital(slice.clone(), context.clone(), records)?;
                                progress.slots_decoded.fetch_add(1, Relaxed);
                            }
                            if !cancel.is_cancelled() {
                                tx.digital(slice.clone(), context, decoder.finish_segment())?;
                            }
                            Ok(())
                        })();
                        if result.is_err() {
                            cancel.cancel();
                            queue.1.notify_all();
                        }
                        result
                    })
                }).collect();

            let mut read_error = None;
            let mut capture_loop = || -> Result<Option<PreparedBand>> {
                let mut spectrum = if !source.has_spectrum() {
                    None
                } else {
                    observer
                        .as_ref()
                        .map(|_| Spectrum::new(source.info().rate_hz))
                };
                let initial_start = source.info().start_utc;
                let mut reanchor = false;
                let mut segment = None;
                let mut segment_first = 0;
                let external = loop {
                    if cancel.is_cancelled() {
                        return Ok(None);
                    }
                    if let Some(outcome) = source.poll_dial()? {
                        break Some(outcome);
                    }
                    if let Some(runtime) = monitor.as_mut()
                        && let Some((request, decoder)) = runtime.take_band()
                    {
                        let info = source.info();
                        let prepared = if source.tuning_capability().can_tune(request.center_hz) {
                            (|| {
                                let launchable =
                                    if request.slices.iter().any(|slice| slice.mode.is_jt9()) {
                                        match decoder {
                                            monitor::BandDecoder::Discover(find) => find(cancel)?,
                                            monitor::BandDecoder::Selected(path) => {
                                                probe_executable_cancellable(
                                                    path.as_deref().unwrap_or(jt9),
                                                    cancel,
                                                )?
                                            }
                                        }
                                    } else {
                                        std::path::PathBuf::new()
                                    };
                                Self::build_slices(
                                    SourceInfo {
                                        rf_center_hz: request.center_hz,
                                        ..info
                                    },
                                    source.lower_sideband(),
                                    source.is_audio(),
                                    &request.slices,
                                    &launchable,
                                    depth,
                                    cancel,
                                )
                            })()
                        } else {
                            Err("fixed or unsupported receiver centre".into())
                        };
                        if cancel.is_cancelled() {
                            return Ok(None);
                        }
                        match prepared {
                            Err(error) => {
                                // The receiver did not move. Republishing the capture
                                // state would overwrite the audio worker's status.
                                capture_tx
                                    .send(SessionEvent::BandRetuneRejected(error.to_string()))?;
                            }
                            Ok(prepared) => {
                                drop(segment);
                                runtime.begin_band(request.center_hz, capture_tx)?;
                                for (slice, queue) in slices.iter_mut().zip(&queues) {
                                    slice.rf_epoch = runtime.state.rf_epoch;
                                    send_state(slice, SlicePhase::Gap)?;
                                    let mut pending = queue.0.lock().unwrap();
                                    SessionProgress::count(
                                        &progress.slots_dropped_by_slice,
                                        &slice.name,
                                        pending.slots.len() as u64,
                                    );
                                    pending.slots.clear();
                                }
                                return Ok(Some(PreparedBand {
                                    request,
                                    external: None,
                                    slices: prepared,
                                }));
                            }
                        }
                    }
                    let finish_slots = segment.is_some()
                        && monitor
                            .as_ref()
                            .is_some_and(|monitor| monitor.state.centre_verified);
                    if let Some(monitor) = monitor.as_mut()
                        && let Some(provenance) =
                            monitor.commands(source, &footprints, cancel, capture_tx, |vfo| {
                                segment = None;
                                vfo.gap(capture_tx)?;
                                for (slice, queue) in slices.iter_mut().zip(&queues) {
                                    // Queue the last complete slot under the old RF epoch before
                                    // notify_gap lets JS8 flush the segment, even if tuning fails.
                                    if finish_slots {
                                        slice.finish_slot(
                                            queue, live, cancel, progress, capture_tx,
                                        )?;
                                    }
                                    slice.rf_epoch = vfo.state.rf_epoch;
                                    slice.notify_gap(queue, send_state)?;
                                }
                                Ok(())
                            })?
                    {
                        let info = source.info();
                        for (slice, footprint) in slices.iter_mut().zip(&footprints) {
                            slice.paused = if provenance != crate::radio::CentreProvenance::Verified
                            {
                                Some(SlicePhase::CentreUnverified)
                            } else if !crate::radio::slice_usable(
                                info.rf_center_hz,
                                crate::radio::usable_half_width(info.rate_hz),
                                *footprint,
                            ) {
                                Some(SlicePhase::OutsideUsableSpan)
                            } else {
                                None
                            };
                        }
                        reanchor = true;
                    }
                    let read = source.read_next(cancel);
                    if let Some(runtime) = monitor.as_ref()
                        && matches!(read, Ok(ReadOutcome::End) | Err(_))
                    {
                        runtime.end_input();
                    }
                    let outcome = match read {
                        Ok(outcome) => outcome,
                        Err(error)
                            if error.is::<crate::Cancelled>()
                                || error.is::<crate::source::CaptureInvalidated>() =>
                        {
                            return Err(error);
                        }
                        Err(error) => {
                            read_error = Some(error);
                            ReadOutcome::End
                        }
                    };
                    if matches!(outcome, ReadOutcome::End) {
                        end_capture(&slices);
                    }
                    if matches!(outcome, ReadOutcome::Gap { .. } | ReadOutcome::End)
                        && segment.take().is_some()
                        && !cancel.is_cancelled()
                    {
                        // A slot or character can end inside the USB filter's delay.
                        // Drain only captured time, still under the original epoch.
                        let eof = read_error.is_none() && matches!(outcome, ReadOutcome::End);
                        for (slice, queue) in slices.iter_mut().zip(&queues) {
                            if slice.paused.is_some() {
                                continue;
                            }
                            // Preserve the existing interruption behavior for CW
                            // and for live text tied to a monitored RF epoch.
                            if !eof
                                && matches!(slice.capture_decoder, CaptureDecoder::Continuous(_))
                                && (slice.mode == Mode::Cw || (live && slice.receiver_id.is_some()))
                            {
                                continue;
                            }
                            if let Some(audio) = slice.slice.finish()? {
                                let slots = slice.audio(audio, queue, live, cancel, progress)?;
                                slice.enqueue(slots, queue, live, cancel, progress, capture_tx);
                            }
                        }
                    }
                    match outcome {
                        ReadOutcome::Block(mut block) => {
                            if source.tracks_dial() {
                                if cancel.is_cancelled() {
                                    return Ok(None);
                                }
                                if let Some(mut outcome) = source.poll_dial()? {
                                    // This read straddled an observed dial change. Its
                                    // samples already advanced the source clock.
                                    record_retune_discard(
                                        &mut outcome.discarded_samples,
                                        block.samples.len() as u64,
                                    )?;
                                    break Some(outcome);
                                }
                            }
                            if reanchor
                                || (segment.is_none() && source.info().start_utc != initial_start)
                            {
                                let info = source.info();
                                for slice in &mut slices {
                                    slice.reanchor(info, lower, source.is_audio())?;
                                }
                                if let Some(spectrum) = &mut spectrum {
                                    spectrum.reset(info.rate_hz);
                                }
                                segment_first = block.first_index;
                                reanchor = false;
                            }
                            if segment.is_none() && !block.samples.is_empty() {
                                let decoding = slices.iter().any(|slice| slice.paused.is_none());
                                segment =
                                    Some(capture.begin(cancel, decoding, source.capture_losses()));
                                for slice in &slices {
                                    send_state(slice, SlicePhase::Capturing)?;
                                }
                            }
                            block.first_index = block
                                .first_index
                                .checked_sub(segment_first)
                                .ok_or("IQ index precedes the current continuous segment")?;
                            progress
                                .captured_samples
                                .fetch_add(block.samples.len() as u64, Relaxed);
                            if let (Some(spectrum), Some(observer)) =
                                (&mut spectrum, &mut *observer)
                            {
                                let info = source.info();
                                spectrum.push(&block.samples, |row| observer(info, Some(row)));
                            }
                            let block = Arc::new(block);
                            if !source.is_audio() {
                                crate::recording::iq(&slices[0].name, source.info(), &block);
                            }
                            if source.has_spectrum()
                                && let Some(monitor) = monitor.as_mut()
                            {
                                monitor.block(Arc::clone(&block), source.info(), live, cancel);
                            }
                            for (slice, queue) in slices.iter_mut().zip(&queues) {
                                if slice.paused.is_some() {
                                    continue;
                                }
                                let Some(audio) = slice.slice.push(&block)? else {
                                    continue;
                                };
                                let slots = slice.audio(audio, queue, live, cancel, progress)?;
                                slice.enqueue(slots, queue, live, cancel, progress, capture_tx);
                            }
                        }
                        ReadOutcome::Gap {
                            kind,
                            missing_samples,
                        } => {
                            reanchor = true;
                            if let Some(monitor) = monitor.as_mut() {
                                monitor.gap(capture_tx)?;
                            }
                            // Multi-Kiwi continuous slices carry only the connection
                            // attempt. Publish a slotted slice's new epoch first.
                            for tagged in [true, false] {
                                for (slice, queue) in slices
                                    .iter_mut()
                                    .zip(&queues)
                                    .filter(|(s, _)| s.receiver_id.is_some() == tagged)
                                {
                                    if let Some(monitor) = monitor.as_ref() {
                                        slice.rf_epoch = monitor.state.rf_epoch;
                                    } else if tagged {
                                        slice.rf_epoch += 1;
                                    }
                                    slice.notify_gap(queue, send_state)?;
                                }
                            }
                            if let (Some(spectrum), Some(observer)) =
                                (&mut spectrum, &mut *observer)
                            {
                                let info = source.info();
                                spectrum.reset(info.rate_hz);
                                observer(info, None);
                            }
                            if kind == GapKind::Overflow {
                                progress.overflows.fetch_add(1, Relaxed);
                            }
                            if let Some(count) = missing_samples {
                                progress
                                    .dropped_samples
                                    .try_update(Relaxed, Relaxed, |total| total.checked_add(count))
                                    .map_err(|_| "dropped sample count overflow")?;
                            } else {
                                progress.unknown_gaps.fetch_add(1, Relaxed);
                            }
                        }
                        ReadOutcome::End => break None,
                    }
                };
                end_capture(&slices);
                if let Some(outcome) = external {
                    if segment.take().is_some()
                        && monitor.as_ref().is_none_or(|m| m.state.centre_verified)
                    {
                        for (slice, queue) in slices.iter_mut().zip(&queues) {
                            slice.finish_slot(queue, live, cancel, progress, capture_tx)?;
                        }
                    }
                    if cancel.is_cancelled() {
                        return Ok(None);
                    }
                    let center_hz = outcome.info.rf_center_hz;
                    let prepared = Self::build_slices(
                        outcome.info,
                        source.lower_sideband(),
                        source.is_audio(),
                        configs,
                        jt9,
                        depth,
                        cancel,
                    );
                    if cancel.is_cancelled() {
                        return Ok(None);
                    }
                    let prepared = prepared?;
                    if let Some(runtime) = monitor.as_mut() {
                        runtime.begin_band(center_hz, capture_tx)?;
                    }
                    return Ok(Some(PreparedBand {
                        external: Some(outcome),
                        request: CentreRetune {
                            center_hz,
                            slices: configs.to_vec(),
                        },
                        slices: prepared,
                    }));
                }
                if live && read_error.is_none() && !cancel.is_cancelled() {
                    return Err("live IQ source disconnected".into());
                }
                Ok(None)
            };
            let result = if on_state.get().is_some() {
                use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};

                // A stalled consumer cannot revoke reporting for us. End capture
                // even on a receiver panic, before waiting for scoped decoders.
                let outcome = catch_unwind(AssertUnwindSafe(capture_loop));
                let ended = catch_unwind(AssertUnwindSafe(|| end_capture(&slices)));
                match (outcome, ended) {
                    (Ok(result), Ok(())) => result,
                    (Err(payload), _) | (_, Err(payload)) => resume_unwind(payload),
                }
            } else {
                capture_loop()
            };
            // Processing a block can also end capture before the next read.
            if result.is_err()
                && let Some(runtime) = monitor.as_ref()
            {
                runtime.end_input();
            }
            let end_states = slices.iter().try_for_each(|slice| {
                capture_tx
                    .send(SessionEvent::SliceState(
                        slice.state(SlicePhase::CaptureEnded),
                    ))
                    .map_err(|_| "Session event subscriber closed")
            });
            for queue in &queues {
                let mut state = queue.0.lock().unwrap();
                state.closed = true;
                queue.1.notify_all();
            }
            let mut decoded = Ok(());
            for worker in workers {
                let outcome = worker.join().map_err(|_| "decoder worker panicked")?;
                decoded = decoded.and(outcome);
            }
            let result = decoded.and_then(|_| {
                end_states?;
                result
            });
            match (read_error, result) {
                // Live reconnect policy depends on the original error type.
                (Some(read), Err(other)) if !live => Err(format!("{read}\n{other}").into()),
                (Some(read), _) => Err(read),
                (None, result) => result,
            }
        })
    }
}

#[cfg(test)]
mod delivery_tests {
    use super::*;
    use time::OffsetDateTime;

    fn digital_record(name: &str) -> Decode {
        Decode {
            lower_sideband: false,
            slot_utc: OffsetDateTime::UNIX_EPOCH,
            snr_db: -12,
            dt_s: 0.2,
            df_hz: 1200,
            mode: Mode::Ft8,
            message: "CQ K1ABC FN42".into(),
            slice: name.into(),
            dial_hz: 14_074_000,
            low_confidence: false,
            off_air: None,
            provenance: Provenance::Replay,
            js8: None,
        }
    }

    #[test]
    fn delayed_slot_cannot_pass_a_coalesced_gap() {
        use crate::reporter::Reporter;

        struct Input;
        impl IqSource for Input {
            fn info(&self) -> SourceInfo {
                SourceInfo {
                    rate_hz: 12_000,
                    rf_center_hz: 14_074_000,
                    start_utc: OffsetDateTime::UNIX_EPOCH,
                }
            }
            fn read_block(&mut self, _: &Cancel) -> Result<Option<crate::source::IqBlock>> {
                Ok(None)
            }
        }

        for (gap_slice, vfo_first) in [("ft8", false), ("sibling", false), ("ft8", true)] {
            let (reporter, utc) = Reporter::for_admission_test();
            let mut session = Session::new(
                Box::new(Input),
                "ft8".into(),
                0,
                &std::env::current_exe().unwrap(),
            )
            .unwrap();
            session.set_slot_origin("kiwi1", 42, 1);
            let progress = session.progress();
            let slice = &mut session.slices[0].0;
            reporter.on_event(&SessionEvent::SliceState(
                slice.state(SlicePhase::Capturing),
            ));
            let delivery = LiveDelivery::default();
            let (tx, _rx) = mpsc::sync_channel(1);
            let tx = EventSender {
                lower: false,
                tx,
                live: Some(&delivery),
                progress: &progress,
            };
            let queue = (Mutex::new(Pending::default()), Condvar::new());
            slice.enqueue(
                vec![Slot {
                    utc,
                    pcm: Vec::new(),
                    clipped: 0,
                }],
                &queue,
                true,
                &Cancel::new(),
                &progress,
                &tx,
            );
            slice.rf_epoch = 2;
            let (_, old_context, _) = queue.0.lock().unwrap().slots.pop_front().unwrap();
            let batch = |context, call| {
                let mut record = digital_record("ft8");
                record.slot_utc = utc;
                record.message = format!("CQ {call} FN42");
                tx.digital("ft8".into(), context, vec![record]).unwrap();
            };

            let gap_state = |phase| {
                let mut state = slice.state(phase);
                state.slice = gap_slice.into();
                SessionEvent::SliceState(state)
            };
            // The decoder can finish between notifications for the same gap.
            if vfo_first {
                let mut vfo = VfoState::initial(&Input, 42, 14_074_000);
                vfo.receiver_id = "kiwi1".into();
                vfo.rf_epoch = 2;
                tx.send(SessionEvent::VfoState(vfo.clone())).unwrap();
                batch(old_context, "K1ABC");
                vfo.phase = "settling";
                tx.send(SessionEvent::VfoState(vfo)).unwrap();
                tx.send(SessionEvent::SliceState(slice.state(SlicePhase::Gap)))
                    .unwrap();
            } else {
                tx.send(gap_state(SlicePhase::Gap)).unwrap();
                batch(old_context, "K1ABC");
            }
            tx.send(gap_state(SlicePhase::Capturing)).unwrap();
            tx.send(SessionEvent::SliceState(slice.state(SlicePhase::Capturing)))
                .unwrap();
            batch(slice.context(), "K2ABC");

            // Rejected batches must not pin additional states in a full queue.
            for epoch in 3..=130 {
                slice.rf_epoch = epoch;
                tx.send(SessionEvent::SliceState(slice.state(SlicePhase::Gap)))
                    .unwrap();
                tx.send(SessionEvent::SliceState(slice.state(SlicePhase::Capturing)))
                    .unwrap();
                batch(slice.context(), "K3ABC");
            }
            tx.send(SessionEvent::SliceState(
                slice.state(SlicePhase::CaptureEnded),
            ))
            .unwrap();
            assert_eq!(progress.snapshot().digital_events_dropped["ft8"], 128);

            let mut observations = Vec::new();
            let mut delivered = 0;
            while let Some(item) = delivery.pop() {
                dispatch(item, &mut |event| {
                    delivered += 1;
                    reporter.on_event(&event);
                    if let SessionEvent::DecodeInEpoch { context, .. } = event {
                        observations.push((context.rf_epoch, reporter.status().queued));
                    }
                });
            }
            assert_eq!(
                observations,
                [(1, 0), (2, 1)],
                "{gap_slice} vfo={vfo_first}"
            );
            assert!(delivered <= 6, "unexpected backlog of {delivered} events");
        }
    }

    #[test]
    fn fractional_frame_start_keeps_exactly_the_captured_ft4_slots() {
        use crate::source::IqBlock;
        use num_complex::Complex32;

        let boundary = OffsetDateTime::UNIX_EPOCH;
        let decode = |rate_hz, lead_ns, samples, reanchor| {
            let mut info = SourceInfo {
                rate_hz,
                rf_center_hz: 14_080_000,
                start_utc: boundary - time::Duration::nanoseconds(lead_ns),
            };
            let config = Slice {
                name: "ft4".into(),
                mode: Mode::Ft4,
                decoder: "jt9".into(),
                offset_hz: 0,
            };
            let mut slices = Session::build_slices(
                info,
                false,
                false,
                &[config],
                &std::env::current_exe().unwrap(),
                Depth::Normal,
                &Cancel::new(),
            )
            .unwrap();
            let capture = &mut slices[0].0;
            if let Some(new_lead) = reanchor {
                info.start_utc = boundary - time::Duration::nanoseconds(new_lead);
                capture.reanchor(info, false, false).unwrap();
            }
            let CaptureDecoder::Slotted(framer) = &mut capture.capture_decoder else {
                panic!("expected FT4 slot framing");
            };
            let block = IqBlock {
                first_index: 0,
                samples,
            };
            let mut slots = Vec::new();
            if let Some(audio) = capture.slice.push(&block).unwrap() {
                slots.extend(framer.push(audio).unwrap());
            }
            if let Some(audio) = capture.slice.finish().unwrap() {
                slots.extend(framer.push(audio).unwrap());
            }
            slots
        };

        // Three 24 kHz pairs lead the boundary by 125 µs, or 1.5 audio frames.
        let mut iq = (0..180_003)
            .map(|i| Complex32::from_polar(0.5, std::f32::consts::TAU * (i % 16) as f32 / 16.0))
            .collect::<Vec<_>>();
        assert!(decode(24_000, 125_000, iq[1..].to_vec(), None).is_empty());
        assert!(decode(24_000, 125_000, iq.clone(), Some(125_001)).is_empty());
        let exact = decode(24_000, 0, iq.clone(), Some(125_000));
        assert_eq!(exact.len(), 1);
        assert_eq!(exact[0].utc, boundary);

        // At 12,050 Hz the required 7.500125 seconds span 90,376.50625 IQ pairs.
        assert!(decode(12_050, 125_000, iq[..90_376].to_vec(), None).is_empty());
        let fractional = decode(12_050, 125_000, iq[..90_377].to_vec(), None);
        assert_eq!(fractional.len(), 1);
        assert_eq!(fractional[0].utc, boundary);

        // A longer recording containing actual silence after the tone gives
        // an independent reference for the final filtered sample.
        iq.resize(192_000, Complex32::default());
        let longer = decode(24_000, 125_000, iq, None);
        assert_eq!(longer.len(), 1);
        assert_ne!(longer[0].pcm.last(), Some(&0));
        assert_eq!(exact[0].pcm, longer[0].pcm);
    }

    #[test]
    fn checks_the_active_sideband_at_startup_and_after_a_dial_update() {
        use crate::radio::{CentreProvenance, RetuneOutcome};

        struct Dial {
            hz: i64,
            lower: bool,
        }
        impl IqSource for Dial {
            fn info(&self) -> SourceInfo {
                SourceInfo {
                    rate_hz: 12_000,
                    rf_center_hz: self.hz,
                    start_utc: OffsetDateTime::UNIX_EPOCH,
                }
            }
            fn lower_sideband(&self) -> bool {
                self.lower
            }
            fn poll_dial(&mut self) -> Result<Option<RetuneOutcome>> {
                if self.lower {
                    return Ok(None);
                }
                self.lower = true;
                Ok(Some(RetuneOutcome {
                    info: self.info(),
                    provenance: CentreProvenance::Verified,
                    discarded_samples: 0,
                }))
            }
            fn read_block(&mut self, _: &Cancel) -> Result<Option<crate::source::IqBlock>> {
                Ok(None)
            }
        }
        let start = |hz, lower, offset_hz| {
            Session::new_multi(
                Box::new(Dial { hz, lower }),
                &[Slice {
                    name: "cw".into(),
                    mode: Mode::Cw,
                    offset_hz,
                    decoder: "cw".into(),
                }],
                Path::new(""),
            )
        };
        assert!(start(i64::MAX - 3_499, false, 0).is_err());
        assert!(start(3_501, true, -1).is_err());
        for (center, lower, offset, dial, low_hz, high_hz) in [
            (3_500, true, 1, 3_501, 1, 3_501),
            (i64::MAX, true, 0, i64::MAX, i64::MAX - 3_500, i64::MAX),
            (14_050_000, false, 500, 14_050_500, 14_050_500, 14_054_000),
        ] {
            let session = start(center, lower, offset).unwrap();
            let slice = &session.slices[0].0;
            assert_eq!(slice.dial_hz, dial);
            assert_eq!(slice.footprint, RfFootprint { low_hz, high_hz });
        }

        // The same dial fits on USB, but switching to LSB would include zero Hz.
        let session = start(3_500, false, 0).unwrap();
        let error = session
            .run_events(&Cancel::new(), |_| {}, None)
            .unwrap_err();
        assert_eq!(error.to_string(), "invalid RF center or dial frequency");
    }

    #[test]
    fn replay_reports_the_digital_signal_on_the_selected_side_of_the_dial() {
        let progress = SessionProgress::new(&[]);
        let (tx, rx) = mpsc::sync_channel(1);
        for (lower, rf_hz) in [(true, 7_073_000), (false, 7_076_000)] {
            let sender = EventSender {
                lower,
                tx: tx.clone(),
                live: None,
                progress: &progress,
            };
            let records = crate::decoder::parse_jt9(
                "000000 -12 -0.2 1500 ~  CQ K1ABC FN42\n<DecodeFinished> 0 1 0\n",
                OffsetDateTime::UNIX_EPOCH,
                "rx",
                7_074_500,
            )
            .unwrap();
            sender.digital("rx".into(), None, records).unwrap();
            let DeliveryItem::Event(SessionEvent::Decode(ReceiveRecord::Digital(record))) =
                rx.try_recv().unwrap()
            else {
                panic!("expected a digital replay event");
            };
            assert_eq!(record.provenance, Provenance::Replay);
            assert_eq!(record.df_hz, 1500);
            assert_eq!(record.dial_hz + record.rf_offset_hz(), rf_hz);
        }
    }

    #[test]
    fn slot_batches_and_latest_states_have_independent_allowances() {
        let slices = ["ft8-a", "ft8-b"].map(|name| Slice {
            name: name.into(),
            mode: Mode::Ft8,
            decoder: "jt9".into(),
            offset_hz: 0,
        });
        let progress = SessionProgress::new(&slices);
        let delivery = LiveDelivery::default();
        let (tx, _rx) = mpsc::sync_channel(1);
        let tx = EventSender {
            lower: false,
            tx,
            live: Some(&delivery),
            progress: &progress,
        };
        let records = |name: &str| vec![digital_record(name); 65];
        for _ in 0..(DIGITAL_BATCH_CAPACITY + 1) {
            tx.digital("ft8-a".into(), None, records("ft8-a")).unwrap();
        }
        tx.digital("ft8-b".into(), None, records("ft8-b")).unwrap();
        for phase in [
            SlicePhase::Capturing,
            SlicePhase::Gap,
            SlicePhase::CaptureEnded,
        ] {
            for slice in &slices {
                tx.send(SessionEvent::SliceState(SliceState {
                    slice: slice.name.clone(),
                    mode: slice.mode,
                    receiver_id: "default".into(),
                    session_id: 1,
                    rf_epoch: 0,
                    dial_hz: 0,
                    offset_hz: Some(0),
                    phase,
                }))
                .unwrap();
            }
        }
        assert_eq!(
            progress.snapshot().digital_events_dropped,
            BTreeMap::from([("ft8-a".into(), 65), ("ft8-b".into(), 0)])
        );
        assert_eq!(
            delivery.pending.lock().unwrap().len(),
            DIGITAL_BATCH_CAPACITY + 1 + slices.len()
        );
        let mut events = Vec::new();
        while let Some(item) = delivery.pop() {
            dispatch(item, &mut |event| events.push(event));
        }
        assert_eq!(events.iter().filter(|event| matches!(event,
            SessionEvent::Decode(ReceiveRecord::Digital(record)) if record.provenance == Provenance::Live)).count(), 195);
        assert!(events[195..].iter().all(|event| matches!(event,
            SessionEvent::SliceState(state) if state.phase == SlicePhase::CaptureEnded)));
    }

    #[test]
    fn a_text_filter_tail_does_not_evict_queued_audio_or_join_segments() {
        use crate::source::IqBlock;

        struct Burst(u64);
        impl IqSource for Burst {
            fn info(&self) -> SourceInfo {
                SourceInfo {
                    rate_hz: 12_000,
                    rf_center_hz: 14_080_000,
                    start_utc: OffsetDateTime::UNIX_EPOCH,
                }
            }
            fn is_live(&self) -> bool {
                true
            }
            fn read_block(&mut self, _: &Cancel) -> Result<Option<IqBlock>> {
                let first_index = self.0;
                self.0 += 1200;
                Ok(Some(IqBlock {
                    first_index,
                    samples: vec![num_complex::Complex32::default(); 1200],
                }))
            }
        }

        let slices = [Slice {
            name: "rtty".into(),
            mode: Mode::Rtty,
            offset_hz: 0,
            decoder: "rtty".into(),
        }];
        let mut session =
            Session::new_multi(Box::new(Burst(0)), &slices, Path::new("unused")).unwrap();
        let progress = session.progress();
        let (mut capture, _) = session.slices.pop().unwrap();
        let queue = Queue::default();
        let cancel = Cancel::new();
        for _ in 0..AUDIO_QUEUE_CAPACITY {
            let iq = session.source.read_block(&cancel).unwrap().unwrap();
            let audio = capture.slice.push(&iq).unwrap().unwrap();
            capture
                .audio(audio, &queue, true, &cancel, &progress)
                .unwrap();
        }
        let end = capture.slice.finish().unwrap().unwrap();
        capture
            .audio(end, &queue, true, &cancel, &progress)
            .unwrap();
        assert_eq!(progress.snapshot().audio_blocks_dropped_by_slice["rtty"], 0);

        // A short second segment produces only a tail. There is no room for it.
        capture
            .reanchor(
                session.source.info(),
                session.source.lower_sideband(),
                session.source.is_audio(),
            )
            .unwrap();
        let short = IqBlock {
            first_index: 0,
            samples: vec![num_complex::Complex32::default(); 48],
        };
        assert!(capture.slice.push(&short).unwrap().is_none());
        let end = capture.slice.finish().unwrap().unwrap();
        capture
            .audio(end, &queue, true, &cancel, &progress)
            .unwrap();
        assert_eq!(progress.snapshot().audio_blocks_dropped_by_slice["rtty"], 1);
        let state = queue.0.lock().unwrap();
        assert_eq!(state.audio.len(), AUDIO_QUEUE_CAPACITY);
        let mut next = 0;
        for work in &state.audio {
            assert_eq!(work.block.first_index, next);
            next += work.block.mono.len() as u64;
        }
        assert_eq!(next, (AUDIO_QUEUE_CAPACITY * 1200) as u64);
    }

    #[test]
    fn live_text_allowance_is_bounded_independently_for_each_slice() {
        let slices = [
            Slice {
                name: "rtty".into(),
                mode: Mode::Rtty,
                decoder: "rtty".into(),
                offset_hz: 0,
            },
            Slice {
                name: "psk".into(),
                mode: Mode::Psk31,
                decoder: "psk31".into(),
                offset_hz: 5000,
            },
        ];
        let progress = SessionProgress::new(&slices);
        let delivery = LiveDelivery::default();
        let (tx, _rx) = mpsc::sync_channel(1);
        let tx = EventSender {
            lower: false,
            tx,
            live: Some(&delivery),
            progress: &progress,
        };
        let send = |slice: &Slice, fragment_index| {
            tx.send(SessionEvent::Decode(ReceiveRecord::Text(TextRecord {
                lower_sideband: false,
                mode: slice.mode,
                slice: slice.name.clone(),
                dial_hz: 14_083_000,
                provenance: Provenance::Live,
                segment: 0,
                event: TextEvent {
                    utc: OffsetDateTime::UNIX_EPOCH,
                    audio_hz: 1500,
                    fragment_index,
                    text: "E".into(),
                },
            })))
            .unwrap();
        };
        for i in 0..(EVENT_CAPACITY * 2) {
            send(&slices[0], i as u64);
        }
        send(&slices[1], 0);
        assert_eq!(
            progress.snapshot().text_events_dropped,
            BTreeMap::from([("psk".into(), 0), ("rtty".into(), EVENT_CAPACITY as u64)])
        );
        assert_eq!(delivery.pending.lock().unwrap().len(), EVENT_CAPACITY + 1);
    }

    #[test]
    fn live_text_allowance_covers_monitored_epoch_records() {
        let slices = [Slice {
            name: "rtty".into(),
            mode: Mode::Rtty,
            decoder: "rtty".into(),
            offset_hz: 0,
        }];
        let progress = SessionProgress::new(&slices);
        let delivery = LiveDelivery::default();
        let (tx, _rx) = mpsc::sync_channel(1);
        let tx = EventSender {
            tx,
            live: Some(&delivery),
            progress: &progress,
            lower: false,
        };
        let send = |fragment_index: u64| {
            tx.send(SessionEvent::DecodeInEpoch {
                context: RfContext {
                    receiver_id: "default".into(),
                    session_id: 1,
                    rf_epoch: 0,
                    slice_id: "rtty".into(),
                },
                record: ReceiveRecord::Text(TextRecord {
                    mode: Mode::Rtty,
                    slice: "rtty".into(),
                    dial_hz: 14_083_000,
                    lower_sideband: false,
                    provenance: Provenance::Live,
                    segment: 0,
                    event: TextEvent {
                        utc: OffsetDateTime::UNIX_EPOCH,
                        audio_hz: 1500,
                        fragment_index,
                        text: "E".into(),
                    },
                }),
            })
            .unwrap();
        };
        for i in 0..(EVENT_CAPACITY + 1) {
            send(i as u64);
        }
        assert_eq!(
            progress.snapshot().text_events_dropped,
            BTreeMap::from([("rtty".into(), 1)])
        );
        assert_eq!(delivery.pending.lock().unwrap().len(), EVENT_CAPACITY);
    }

    fn cw_slice(name: &str) -> Slice {
        Slice {
            name: name.into(),
            mode: Mode::Cw,
            decoder: "cw".into(),
            offset_hz: 0,
        }
    }

    fn cw_record(name: &str, text: &str, segment: u64) -> CwRecord {
        CwRecord {
            lower_sideband: false,
            segment,
            slice: name.into(),
            dial_hz: 14_059_300,
            provenance: Provenance::Live,
            event: CwEvent {
                utc: OffsetDateTime::UNIX_EPOCH,
                mark_start_utc: OffsetDateTime::UNIX_EPOCH,
                tone_hz: 700.,
                wpm: 20.,
                confidence: 1.,
                text: text.into(),
            },
        }
    }

    #[test]
    fn dropped_cw_breaks_only_the_affected_slice_line() {
        let slices = ["other", "signal"].map(cw_slice);
        for monitored in [false, true] {
            let progress = SessionProgress::new(&slices);
            let delivery = LiveDelivery::default();
            let event = |slice: &str, text: &str, segment| {
                let context = monitored.then(|| RfContext {
                    receiver_id: "primary".into(),
                    session_id: 1,
                    rf_epoch: 1,
                    slice_id: slice.into(),
                });
                let mut record = cw_record(slice, text, segment);
                record.lower_sideband = true;
                decode_event(context, ReceiveRecord::Cw(record))
            };
            let send = |slice: &str, text: &str, segment| {
                delivery.push(DeliveryItem::Event(event(slice, text, segment)), &progress);
            };

            for _ in 1..EVENT_CAPACITY {
                send("other", "E", 1);
            }
            send("signal", "C", 1);
            send("signal", "X", 1);
            for _ in 1..EVENT_CAPACITY {
                assert!(delivery.pop().is_some());
            }
            send("signal", "Q", 1);
            send("signal", "R", 1);
            send("other", "E", 1);
            send("signal", "S", 2);

            let mut received = Vec::new();
            while let Some(item) = delivery.pop() {
                dispatch(item, &mut |event| received.push(event));
            }
            assert_eq!(
                received,
                [
                    event("signal", "C", 1),
                    event("signal", "Q", 2),
                    event("signal", "R", 2),
                    event("other", "E", 1),
                    event("signal", "S", 3),
                ]
            );
            assert_eq!(
                progress.snapshot().cw_events_dropped,
                BTreeMap::from([("other".into(), 0), ("signal".into(), 1)])
            );
        }
    }

    #[test]
    fn live_cw_allowance_is_bounded_and_losses_are_attributed() {
        let slices = ["cw-a", "cw-b"].map(cw_slice);
        let progress = SessionProgress::new(&slices);
        let delivery = LiveDelivery::default();
        let (tx, _rx) = mpsc::sync_channel(1);
        let tx = EventSender {
            lower: false,
            tx,
            live: Some(&delivery),
            progress: &progress,
        };
        let record = |name: &str| cw_record(name, "E", 0);
        for _ in 0..EVENT_CAPACITY {
            tx.send(SessionEvent::Decode(ReceiveRecord::Cw(record("cw-a"))))
                .unwrap();
        }
        tx.send(SessionEvent::Decode(ReceiveRecord::Cw(record("cw-a"))))
            .unwrap();
        for _ in 0..2 {
            tx.send(SessionEvent::Decode(ReceiveRecord::Cw(record("cw-b"))))
                .unwrap();
        }
        assert_eq!(
            progress.snapshot().cw_events_dropped,
            BTreeMap::from([("cw-a".into(), 1), ("cw-b".into(), 2)])
        );
        for _ in 0..EVENT_CAPACITY {
            tx.send(SessionEvent::SliceState(SliceState {
                slice: "ft8".into(),
                mode: Mode::Ft8,
                phase: SlicePhase::Capturing,
                receiver_id: "default".into(),
                session_id: 0,
                rf_epoch: 0,
                dial_hz: 14_074_000,
                offset_hz: Some(0),
            }))
            .unwrap();
        }
        assert_eq!(delivery.pending.lock().unwrap().len(), EVENT_CAPACITY + 1);
        assert!(matches!(
            delivery.pop(),
            Some(DeliveryItem::Event(SessionEvent::Decode(
                ReceiveRecord::Cw(_)
            )))
        ));
        tx.send(SessionEvent::Decode(ReceiveRecord::Cw(record("cw-b"))))
            .unwrap();
        assert_eq!(progress.snapshot().cw_events_dropped["cw-b"], 2);
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::source::{IqBlock, SourceInfo};
    use crate::test_script;
    use num_complex::Complex32;
    use std::fs;
    use time::{OffsetDateTime, macros::datetime};

    struct ScriptedSource {
        is_audio: bool,
        lower: bool,
        info: SourceInfo,
        steps: VecDeque<(Option<OffsetDateTime>, ReadOutcome)>,
    }

    #[test]
    fn js8_gap_drains_queued_slots_and_flushes_before_stop() {
        use std::{env, process::Command};

        // The helper paths and qualification cache are process-wide.
        let Some(gate) = env::var_os("TDIGI_TEST_JS8_GATE") else {
            let dir = tempfile::tempdir().unwrap();
            let helper = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/js8-gap.sh");
            let gate = dir.path().join("gate");
            let result = Command::new(env::current_exe().unwrap())
                .args([
                    "--exact",
                    "session::tests::js8_gap_drains_queued_slots_and_flushes_before_stop",
                ])
                .env("TDIGI_JS8", &helper)
                .env("TDIGI_JS8_TEXT", &helper)
                .env("TDIGI_TEST_JS8_GATE", &gate)
                .output()
                .unwrap();
            assert!(result.status.success() && gate.exists(), "{result:?}");
            return;
        };

        for boundary in [
            Js8Boundary::Gap,
            Js8Boundary::Retune,
            Js8Boundary::HelperFailure,
            Js8Boundary::Stop,
        ] {
            check_js8_gap(gate.clone(), boundary);
        }
    }

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Js8Boundary {
        Gap,
        Retune,
        HelperFailure,
        Stop,
    }

    fn check_js8_gap(gate: std::ffi::OsString, boundary: Js8Boundary) {
        use crate::{
            listen::{ListenMode, NullSink, VfoPlan},
            radio::{CentreProvenance, RetuneOutcome, TuningCapability, TuningRange},
        };
        use std::{io::Write, os::unix::fs::OpenOptionsExt, time::Duration};

        const NEW_DIAL: i64 = 7_078_000;
        struct Source {
            info: SourceInfo,
            step: u8,
            gate: std::ffi::OsString,
            delivered: mpsc::Receiver<()>,
            control: MonitorControl,
            boundary: Js8Boundary,
        }
        impl IqSource for Source {
            fn info(&self) -> SourceInfo {
                self.info
            }
            fn is_live(&self) -> bool {
                true
            }
            fn tuning_capability(&self) -> TuningCapability {
                TuningCapability::Verified(vec![TuningRange {
                    minimum_hz: 7_000_000,
                    maximum_hz: 15_000_000,
                    step_hz: 0,
                }])
            }
            fn set_rx_center(&mut self, hz: i64, _: &Cancel) -> Result<RetuneOutcome> {
                self.info.rf_center_hz = hz;
                self.info.start_utc += time::Duration::seconds(8);
                Ok(RetuneOutcome {
                    info: self.info,
                    provenance: CentreProvenance::Verified,
                    discarded_samples: 0,
                })
            }
            fn read_block(&mut self, _: &Cancel) -> Result<Option<IqBlock>> {
                unreachable!()
            }
            fn read_next(&mut self, cancel: &Cancel) -> Result<ReadOutcome> {
                let block = |seconds: usize| {
                    ReadOutcome::Block(IqBlock {
                        first_index: 0,
                        samples: vec![Complex32::default(); seconds * 12_000],
                    })
                };
                let gap = ReadOutcome::Gap {
                    kind: GapKind::Overflow,
                    missing_samples: None,
                };
                let wait = || self.delivered.recv_timeout(Duration::from_secs(10));
                self.step += 1;
                Ok(match self.step {
                    // End exactly on the second JS8 slot in the gap case.
                    // Its filter tail must be queued before the segment ends.
                    1 => block(if self.boundary == Js8Boundary::Retune {
                        13
                    } else {
                        12
                    }),
                    2 | 3 | 5 => gap,
                    4 => block(1), // Advance the segment without queuing a slot.
                    6 => {
                        // Keep the second slot queued until capture has crossed all three gaps.
                        let mut gate = fs::OpenOptions::new()
                            .read(true)
                            .write(true)
                            .custom_flags(libc::O_NONBLOCK)
                            .open(&self.gate)?;
                        gate.write_all(b"go\n")?;
                        wait().map_err(|_| "queued JS8 partial stalled at gap")?;
                        self.info.start_utc += time::Duration::seconds(12);
                        block(7)
                    }
                    7 => {
                        // The orphan LAST confirms the next FIRST has been accepted.
                        wait().map_err(|_| "missing orphan after gap")?;
                        let seconds = match self.boundary {
                            Js8Boundary::Gap => return Ok(gap),
                            Js8Boundary::Stop => {
                                cancel.cancel();
                                return Ok(ReadOutcome::End);
                            }
                            Js8Boundary::Retune => {
                                self.control.listen(
                                    1,
                                    true,
                                    VfoPlan::new(NEW_DIAL, ListenMode::Usb),
                                );
                                1
                            }
                            // The fixture fails on the next complete slot at 12:00:24.
                            Js8Boundary::HelperFailure => 6,
                        };
                        ReadOutcome::Block(IqBlock {
                            first_index: 7 * 12_000,
                            samples: vec![Complex32::default(); seconds * 12_000],
                        })
                    }
                    8 if self.boundary == Js8Boundary::Retune => {
                        if !VfoPlan::new(NEW_DIAL, ListenMode::Usb)
                            .fits(self.info.rf_center_hz, self.info.rate_hz)
                        {
                            return Err("Listen did not retune the source".into());
                        }
                        // The original JS8 slice is now outside the usable span.
                        block(1)
                    }
                    _ => {
                        wait().map_err(|_| "idle JS8 partial stalled")?;
                        if self.boundary == Js8Boundary::HelperFailure {
                            wait().map_err(|_| "missing JS8 failure diagnostic")?;
                        }
                        cancel.cancel();
                        ReadOutcome::End
                    }
                })
            }
        }

        let (delivered, received) = mpsc::channel();
        let start = datetime!(2026-12-04 12:00:06 UTC);
        let control = MonitorControl::default();
        let source = Source {
            info: SourceInfo {
                rate_hz: 12_000,
                rf_center_hz: 14_078_000,
                start_utc: start,
            },
            step: 0,
            gate,
            delivered: received,
            control: control.clone(),
            boundary,
        };
        let state = VfoState::initial(&source, 42, source.info.rf_center_hz);
        let monitor = Monitor {
            view: state.scope_view,
            state,
            control,
            sink: Box::new(|| Ok(Box::new(NullSink::new(48_000)))),
            observer: Box::new(|_, _, _, _, _| {}),
            offline_drain: false,
        };
        let slice = Slice {
            name: "js8".into(),
            mode: Mode::Js8Turbo,
            offset_hz: 0,
            decoder: "js8call".into(),
        };
        let session = Session::new_multi(Box::new(source), &[slice], Path::new("unused")).unwrap();
        let mut records = Vec::new();
        let mut diagnostics = Vec::new();
        let stats = session
            .run_monitored(
                &Cancel::new(),
                |event| match event {
                    SessionEvent::DecodeInEpoch {
                        context,
                        record: ReceiveRecord::Digital(record),
                    } => {
                        records.push((context, record));
                        let _ = delivered.send(());
                    }
                    SessionEvent::Diagnostic(diagnostic) => {
                        if boundary == Js8Boundary::HelperFailure {
                            assert_eq!(records.len(), 3, "missing partial before failure");
                            let _ = delivered.send(());
                        }
                        diagnostics.push(diagnostic);
                    }
                    _ => {}
                },
                monitor,
            )
            .unwrap();
        if boundary == Js8Boundary::HelperFailure {
            assert!(
                matches!(
                    diagnostics.as_slice(),
                    [Diagnostic::DecoderFailed { slice, mode: Mode::Js8Turbo, utc, .. }]
                        if slice == "js8" && *utc == start + time::Duration::seconds(18)
                ),
                "{diagnostics:?}"
            );
            assert_eq!(stats.slots_failed_by_slice["js8"], 1);
        } else {
            assert!(diagnostics.is_empty(), "{diagnostics:?}");
            assert_eq!(stats.slots_failed_by_slice["js8"], 0);
        }
        assert_eq!(
            (stats.slots_decoded, stats.slots_dropped, stats.overflows),
            (3, 0, if boundary == Js8Boundary::Gap { 4 } else { 3 })
        );
        let expected = if boundary == Js8Boundary::Stop { 2 } else { 3 };
        assert_eq!(records.len(), expected, "{records:?}");
        for ((context, record), (epoch, seconds, message, frames)) in records.iter().zip([
            (0, 0, "FIRST0000001MIDDLE000001", 2),
            (3, 12, "LAST00000001", 1),
            (3, 12, "NEXT00000001", 1),
        ]) {
            assert_eq!((context.session_id, context.rf_epoch), (42, epoch));
            assert_eq!(context.slice_id, "js8");
            assert_eq!(record.provenance, Provenance::Live);
            assert_eq!(record.dial_hz, 14_078_000);
            assert_eq!(record.slot_utc, start + time::Duration::seconds(seconds));
            assert_eq!(record.message, message);
            let meta = record.js8.as_ref().unwrap();
            assert!(record.low_confidence && !meta.complete);
            assert_eq!(meta.frames.len(), frames);
        }
    }

    #[test]
    fn band_retune_drains_old_work_and_replaces_slice_and_sample_epoch() {
        use crate::{
            listen::{ListenMode, NullSink, VfoPlan},
            radio::{CentreProvenance, RetuneOutcome, TuningCapability, TuningRange},
            spectrum::ScopeView,
        };
        use std::{
            cell::Cell,
            time::{Duration, Instant},
        };
        const RATE: u32 = 12_000;
        const OLD: i64 = 14_050_000;
        const NEW: i64 = 7_010_000;
        struct TaggedSource {
            info: SourceInfo,
            step: usize,
            control: MonitorControl,
            calls: Arc<Mutex<Vec<i64>>>,
            dir: std::path::PathBuf,
        }
        impl IqSource for TaggedSource {
            fn info(&self) -> SourceInfo {
                self.info
            }
            fn is_live(&self) -> bool {
                true
            }
            fn tuning_capability(&self) -> TuningCapability {
                TuningCapability::Verified(vec![TuningRange {
                    minimum_hz: NEW,
                    maximum_hz: OLD,
                    step_hz: 0,
                }])
            }
            fn read_block(&mut self, cancel: &Cancel) -> Result<Option<IqBlock>> {
                let (first, seconds, freq, amplitude) = match (self.info.rf_center_hz, self.step) {
                    (OLD, 0) => (0, 16, 700, 0.2),
                    (OLD, 1) => {
                        let end = Instant::now() + Duration::from_secs(180);
                        while !self.dir.join("started").exists() {
                            assert!(Instant::now() < end);
                            thread::sleep(Duration::from_millis(5));
                        }
                        (16, 15, 700, 0.2)
                    }
                    (OLD, 2) => {
                        // These old-viewport commands must not survive explicit band selection.
                        self.control
                            .listen(99, false, VfoPlan::new(OLD, ListenMode::Usb));
                        let mut old_view = ScopeView::full(OLD, RATE);
                        old_view.revision = 12;
                        self.control.view(old_view);
                        self.control.retune_band_with_decoder(
                            CentreRetune {
                                center_hz: NEW,
                                slices: vec![Slice {
                                    name: "new".into(),
                                    mode: Mode::Ft8,
                                    offset_hz: 2_000,
                                    decoder: "jt9".into(),
                                }],
                            },
                            Some(self.dir.join("jt9-retuned")),
                        );
                        (31, 15, 700, 0.2)
                    }
                    (NEW, 0) => (0, 16, 3_200, 0.5),
                    (NEW, _) => {
                        let end = Instant::now() + Duration::from_secs(180);
                        while !cancel.is_cancelled() && Instant::now() < end {
                            thread::sleep(Duration::from_millis(5));
                        }
                        return Ok(None);
                    }
                    _ => return Err("source did not retune".into()),
                };
                self.step += 1;
                Ok(Some(IqBlock {
                    first_index: first * u64::from(RATE),
                    samples: (0..seconds * RATE)
                        .map(|i| {
                            Complex32::from_polar(
                                amplitude,
                                std::f32::consts::TAU * freq as f32 * i as f32 / RATE as f32,
                            )
                        })
                        .collect(),
                }))
            }
            fn set_rx_center(&mut self, hz: i64, _: &Cancel) -> Result<RetuneOutcome> {
                self.calls.lock().unwrap().push(hz);
                // A correctly fenced source returns only the new tagged tone at index zero.
                self.info.rf_center_hz = hz;
                self.info.start_utc += time::Duration::minutes(1);
                self.step = 0;
                Ok(RetuneOutcome {
                    info: self.info,
                    provenance: CentreProvenance::Verified,
                    discarded_samples: RATE.into(),
                })
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let decoder = dir.path().join("jt9");
        let script = r#"#!/bin/sh
[ "$1" = --help ] && exit 0
for wav do :; done
dest="$(dirname "$0")/$wav"
cp "$wav" "$dest"
if test "$wav" = 261204_120000.wav; then
  touch "$(dirname "$0")/started"
  while test ! -e "$(dirname "$0")/release"; do sleep .05; done
  test "$(basename "$0")" = jt9 || exit 11
else
  test "$(basename "$0")" = jt9-retuned || exit 12
fi
test "$6" = -d && test "$7" = 3 || exit 13
utc=$(printf '%s' "$wav" | cut -c8-13)
printf '%s -12 -0.2 1200 ~  CQ K1ABC FN42\n<DecodeFinished> 0 1 0\n' "$utc"
"#;
        test_script::write(&decoder, script);
        test_script::write(&dir.path().join("jt9-retuned"), script);
        let control = MonitorControl::default();
        let calls = Arc::new(Mutex::new(Vec::new()));
        let source = TaggedSource {
            info: SourceInfo {
                rate_hz: RATE,
                rf_center_hz: OLD,
                start_utc: datetime!(2026-12-04 12:00 UTC),
            },
            step: 0,
            control: control.clone(),
            calls: calls.clone(),
            dir: dir.path().into(),
        };
        let monitor = Monitor {
            state: VfoState::initial(&source, 43, OLD),
            view: ScopeView::full(OLD, RATE),
            control,
            sink: Box::new(|| Ok(Box::new(NullSink::new(48_000)))),
            offline_drain: false,
            observer: Box::new(|_, _, _, _, _| {}),
        };
        let mut session = Session::new_multi_with_depth(
            Box::new(source),
            &[Slice {
                name: "old".into(),
                mode: Mode::Ft8,
                offset_hz: 0,
                decoder: "jt9".into(),
            }],
            &decoder,
            Depth::Deep,
        )
        .unwrap();
        // The fake decoder deliberately blocks across two later slots.
        // Its latency is not the production jt9 timeout under test here.
        session.slices[0]
            .1
            .as_mut()
            .unwrap()
            .set_timeout(Duration::from_secs(180));
        let cancel = Cancel::new();
        let selected = Cell::new(OLD);
        let release = dir.path().join("release");
        let mut records = Vec::new();
        let stats = session
            .run_monitored(
                &cancel,
                |event| match event {
                    SessionEvent::DecodeInEpoch {
                        context,
                        record: ReceiveRecord::Digital(record),
                    } => {
                        assert_eq!(context.receiver_id, "default");
                        assert_eq!(context.session_id, 43);
                        if selected.get() == OLD {
                            assert_eq!(record.dial_hz, OLD);
                            assert_eq!(context.rf_epoch, 0);
                        } else {
                            assert_eq!(record.dial_hz, NEW + 2_000);
                            assert_eq!(context.rf_epoch, 1);
                            cancel.cancel();
                        }
                        records.push(record);
                    }
                    // The capture-ended event is sent after old slots are
                    // discarded, before joining the already-running worker.
                    // Release the old decoder on the actual fence, not a timer.
                    SessionEvent::SliceState(state)
                        if state.slice == "old" && state.phase == SlicePhase::CaptureEnded =>
                    {
                        fs::write(&release, []).unwrap();
                    }
                    SessionEvent::BandRetuned(outcome) => {
                        if records.len() != 1 {
                            cancel.cancel();
                        }
                        assert_eq!(outcome.info.rf_center_hz, NEW);
                        assert_eq!(
                            records.len(),
                            1,
                            "old work must drain before the band event"
                        );
                        selected.set(NEW);
                    }
                    SessionEvent::VfoState(state) if state.center_hz == NEW => {
                        assert_eq!(state.rf_epoch, 1);
                        assert!(state.revision > 99);
                        assert!(state.scope_view.revision > 12);
                        assert_eq!(state.scope_view.center_hz, NEW as f64);
                    }
                    SessionEvent::BandRetuneRejected(error)
                    | SessionEvent::Diagnostic(Diagnostic::DecoderFailed { error, .. }) => {
                        cancel.cancel();
                        panic!("{error}");
                    }
                    _ => {}
                },
                monitor,
            )
            .unwrap();
        assert_eq!(*calls.lock().unwrap(), vec![NEW]);
        assert_eq!(
            records.iter().map(|r| r.slice.as_str()).collect::<Vec<_>>(),
            ["old", "new"]
        );
        assert_eq!(stats.slots_dropped_by_slice["old"], 2);
        assert!(!dir.path().join("261204_120015.wav").exists());
        assert!(!dir.path().join("261204_120030.wav").exists());
        let mut wav = hound::WavReader::open(dir.path().join("261204_120100.wav")).unwrap();
        let samples: Vec<_> = wav.samples::<i16>().map(|v| v.unwrap() as f64).collect();
        // Correlate the retained audio against the correct re-offset 1200 Hz tone,
        // not the old 700 Hz tag or the unshifted 3200 Hz RF tone.
        let power = |hz: f64| {
            let (re, im) = samples
                .iter()
                .enumerate()
                .fold((0., 0.), |(re, im), (i, &v)| {
                    let phase = std::f64::consts::TAU * hz * i as f64 / f64::from(RATE);
                    (re + v * phase.cos(), im + v * phase.sin())
                });
            re.hypot(im)
        };
        assert!(power(1200.) > 20. * power(700.).max(power(3200.)));
    }

    #[test]
    fn loss_counters_are_visible_during_capture_and_survive_disconnect() {
        struct StalledReceiver {
            first: bool,
            entered: mpsc::Sender<()>,
            resume: mpsc::Receiver<()>,
        }
        impl IqSource for StalledReceiver {
            fn info(&self) -> SourceInfo {
                SourceInfo {
                    rate_hz: 12_000,
                    rf_center_hz: 14_074_000,
                    start_utc: datetime!(2026-12-04 12:00 UTC),
                }
            }

            fn read_block(&mut self, _: &Cancel) -> Result<Option<IqBlock>> {
                Err("capture must observe gaps through read_next".into())
            }

            fn read_next(&mut self, _: &Cancel) -> Result<ReadOutcome> {
                if std::mem::take(&mut self.first) {
                    return Ok(ReadOutcome::Gap {
                        kind: GapKind::Overflow,
                        missing_samples: None,
                    });
                }
                self.entered.send(())?;
                self.resume
                    .recv_timeout(std::time::Duration::from_secs(5))?;
                Err("receiver unplugged".into())
            }
        }
        let (entered, reading) = mpsc::channel();
        let (resume, wait) = mpsc::channel();
        let source = StalledReceiver {
            first: true,
            entered,
            resume: wait,
        };
        let session = Session::new(
            Box::new(source),
            "rx".into(),
            0,
            &std::env::current_exe().unwrap(),
        )
        .unwrap();
        let progress = session.progress();
        let worker = thread::spawn(move || session.run(&Cancel::new(), |_| {}));
        reading
            .recv_timeout(std::time::Duration::from_secs(5))
            .unwrap();
        let during = progress.snapshot();
        assert_eq!(during.overflows, 1);
        assert_eq!(during.unknown_gaps, 1);
        assert_eq!(during.dropped_samples, 0);
        resume.send(()).unwrap();
        let error = worker.join().unwrap().unwrap_err();
        assert_eq!(error.to_string(), "receiver unplugged");
        assert_eq!(progress.snapshot().overflows, 1);
    }

    impl IqSource for ScriptedSource {
        fn info(&self) -> SourceInfo {
            self.info
        }

        fn is_audio(&self) -> bool {
            self.is_audio
        }

        fn lower_sideband(&self) -> bool {
            self.lower
        }

        fn read_block(&mut self, _: &Cancel) -> Result<Option<IqBlock>> {
            Err("capture must observe gaps through read_next".into())
        }

        fn read_next(&mut self, _: &Cancel) -> Result<ReadOutcome> {
            let Some((anchor, outcome)) = self.steps.pop_front() else {
                return Ok(ReadOutcome::End);
            };
            if let Some(utc) = anchor {
                self.info.start_utc = utc;
            }
            Ok(outcome)
        }
    }

    #[test]
    fn first_packet_time_sets_the_slot_clock() {
        let dir = tempfile::tempdir().unwrap();
        let decoder = dir.path().join("jt9");
        test_script::write(&decoder, "#!/bin/sh\necho '<DecodeFinished> 0 0 0'\n");

        let first_packet = datetime!(2026-12-04 12:00 UTC);
        let source = ScriptedSource {
            is_audio: false,
            lower: false,
            info: SourceInfo {
                rate_hz: 12_000,
                rf_center_hz: 14_074_000,
                start_utc: first_packet - time::Duration::milliseconds(750),
            },
            steps: [(
                Some(first_packet),
                ReadOutcome::Block(IqBlock {
                    first_index: 0,
                    samples: vec![Complex32::default(); 12_000 * 15 + 3_000],
                }),
            )]
            .into(),
        };
        let session = Session::new_multi(Box::new(source), &test_slices(), &decoder).unwrap();
        let stats = session.run(&Cancel::new(), |_| {}).unwrap();
        // 15.25 seconds from a UTC boundary contain one FT8 and two FT4 slots.
        assert_eq!(stats.slots_decoded, 3);
        assert_eq!(stats.unknown_gaps, 0);
    }

    #[test]
    fn gaps_drop_partial_slots_reset_dsp_and_preserve_completed_utc() {
        check_gaps(false);
        check_gaps(true);
    }

    fn capture_wavs(dir: &Path) -> std::path::PathBuf {
        let decoder = dir.join("jt9");
        // Capture the WAVs handed to the decoder; detect a second submission of a UTC.
        test_script::write(
            &decoder,
            r#"#!/bin/sh
mode="$1"
for wav do :; done
if test "$mode" = "-5"; then wav_prefix=ft4-; fi
dest="$(dirname "$0")/$wav_prefix$wav"
test ! -e "$dest" && cp "$wav" "$dest" || exit 1
echo '<DecodeFinished> 0 0 0'
"#,
        );
        decoder
    }

    #[test]
    fn only_real_audio_recovers_usb_level_across_a_gap_and_eof() {
        let start = datetime!(2026-12-04 12:00 UTC);
        let [_, mut ft4] = test_slices();
        ft4.offset_hz = 0;
        let frames = ft4.mode.frames_per_slot();
        let tone = |n: usize| (std::f32::consts::FRAC_PI_4 * (n % 8) as f32).cos();
        for (is_audio, lower, expected) in [
            (true, false, 12),
            (true, true, 12),
            (false, false, 6),
            (false, true, 6),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let decoder = capture_wavs(dir.path());
            // The 4500 Hz component limits the input peak but is rejected by the filter.
            let strong = (0..frames + 1200)
                .map(|n| Complex32::new(1.12 * tone(n) - 0.14 * tone(3 * n), 0.0))
                .collect();
            let quiet = (0..frames)
                .map(|n| Complex32::new(12.0 * tone(n) / 32767.0, 0.0))
                .collect();
            let block = |samples| {
                ReadOutcome::Block(IqBlock {
                    first_index: 0,
                    samples,
                })
            };
            let gap = ReadOutcome::Gap {
                kind: GapKind::Overflow,
                missing_samples: None,
            };
            let source = ScriptedSource {
                info: SourceInfo {
                    rate_hz: 12_000,
                    rf_center_hz: 14_080_000,
                    start_utc: start,
                },
                is_audio,
                lower,
                steps: [
                    (None, block(strong)),
                    (None, gap),
                    (Some(start + time::Duration::seconds(15)), block(quiet)),
                ]
                .into(),
            };
            let session =
                Session::new_multi(Box::new(source), std::slice::from_ref(&ft4), &decoder).unwrap();
            let stats = session.run(&Cancel::new(), |_| {}).unwrap();
            assert_eq!(stats.slots_decoded, 2);
            assert_eq!(stats.clipped_samples, 0);
            let wav = |name| hound::WavReader::open(dir.path().join(name)).unwrap();
            let peak = wav("ft4-261204_120000.wav")
                .samples::<i16>()
                .map(|v| v.unwrap().unsigned_abs())
                .max()
                .unwrap();
            assert_eq!(peak == 32767, is_audio);
            let mut tail = wav("ft4-261204_120015.wav");
            assert_eq!(
                tail.samples::<i16>().nth(frames / 2).unwrap().unwrap(),
                expected
            );
        }
    }

    fn check_gaps(multi: bool) {
        let dir = tempfile::tempdir().unwrap();
        let decoder = capture_wavs(dir.path());

        let rate = 12_000;
        let start = datetime!(2026-12-04 12:00 UTC);
        let block = |first_index, count, amplitude| {
            ReadOutcome::Block(IqBlock {
                first_index,
                samples: vec![Complex32::new(amplitude, 0.0); count],
            })
        };
        let gap = |kind, missing_samples| {
            (
                None,
                ReadOutcome::Gap {
                    kind,
                    missing_samples,
                },
            )
        };
        let later = start + time::Duration::seconds(30);
        let second = rate as usize;
        // End one sample short of a third FT4 slot. Draining must not create it.
        let initial = 45 * second / 2 - 1;
        let source = ScriptedSource {
            is_audio: false,
            lower: false,
            info: SourceInfo {
                rate_hz: rate,
                rf_center_hz: 14_074_000,
                start_utc: start,
            },
            steps: [
                (None, block(0, initial, 1.0)),
                gap(GapKind::Overflow, None),
                gap(GapKind::Corruption, Some(7)),
                (Some(later), block(300_000, 16 * second, 0.0)),
                gap(GapKind::Discontinuity, Some(19)),
                // A wall-clock correction overlaps the previously completed slot.
                (Some(later), block(0, 30 * second, 0.0)),
                // Both modes end exactly at the gap, before EOF can drain the filter.
                gap(GapKind::Overflow, None),
            ]
            .into(),
        };
        let session = if multi {
            Session::new_multi(Box::new(source), &test_slices(), &decoder)
        } else {
            Session::new(Box::new(source), "rx".into(), 0, &decoder)
        };
        let stats = session.unwrap().run(&Cancel::new(), |_| {}).unwrap();
        assert_eq!(stats.captured_samples, (initial + 46 * second) as u64);
        assert_eq!(stats.dropped_samples, 26);
        assert_eq!(stats.overflows, 2);
        assert_eq!(stats.unknown_gaps, 2);
        assert_eq!(stats.slots_decoded, if multi { 9 } else { 3 });
        assert!(dir.path().join("261204_120000.wav").is_file());
        assert!(!dir.path().join("261204_120015.wav").exists());
        assert!(dir.path().join("261204_120045.wav").is_file());
        let mut clean = hound::WavReader::open(dir.path().join("261204_120030.wav")).unwrap();
        assert_eq!(clean.duration(), crate::slot::FRAMES_PER_SLOT as u32);
        assert!(clean.samples::<i16>().all(|sample| sample.unwrap() == 0));
        if multi {
            assert!(!dir.path().join("ft4-261204_120015.wav").exists());
            for second in ["00", "07", "30", "37", "45", "52"] {
                let path = dir.path().join(format!("ft4-261204_1200{second}.wav"));
                let wav = hound::WavReader::open(path).unwrap();
                assert_eq!(wav.duration(), 90_000);
            }
        }
    }

    fn fails_after(samples: Vec<Complex32>, live: bool, error: crate::Error) -> Box<dyn IqSource> {
        struct FailingSource {
            block: Option<IqBlock>,
            live: bool,
            error: Option<crate::Error>,
        }

        impl IqSource for FailingSource {
            fn info(&self) -> SourceInfo {
                SourceInfo {
                    rate_hz: 12_000,
                    rf_center_hz: 14_080_000,
                    start_utc: datetime!(2026-12-04 12:00 UTC),
                }
            }

            fn is_live(&self) -> bool {
                self.live
            }

            fn read_block(&mut self, _: &Cancel) -> Result<Option<IqBlock>> {
                if let Some(block) = self.block.take() {
                    Ok(Some(block))
                } else {
                    Err(self.error.take().expect("read after terminal error"))
                }
            }
        }
        Box::new(FailingSource {
            block: Some(IqBlock {
                first_index: 0,
                samples,
            }),
            live,
            error: Some(error),
        })
    }

    #[test]
    fn hard_read_failure_keeps_a_complete_slot_and_the_original_error() {
        let dir = tempfile::tempdir().unwrap();
        let decoder = capture_wavs(dir.path());
        let wav = dir.path().join("ft4-261204_120000.wav");
        let mut slice = test_slices()[1].clone();
        slice.offset_hz = 0;
        for frames in [89_999, 90_000] {
            // The only signal is inside the filter delay at the instant the read fails.
            let mut samples = vec![Complex32::default(); frames];
            for (i, sample) in samples[frames - 240..].iter_mut().enumerate() {
                *sample = Complex32::from_polar(0.5, std::f32::consts::TAU * i as f32 / 8.0);
            }
            let session = Session::new_multi(
                fails_after(
                    samples,
                    false,
                    std::io::Error::from(std::io::ErrorKind::UnexpectedEof).into(),
                ),
                std::slice::from_ref(&slice),
                &decoder,
            )
            .unwrap();
            let progress = session.progress();
            let error = session.run(&Cancel::new(), |_| {}).unwrap_err();
            assert_eq!(
                error.downcast_ref::<std::io::Error>().unwrap().kind(),
                std::io::ErrorKind::UnexpectedEof
            );
            assert_eq!(
                progress.snapshot().slots_decoded,
                u64::from(frames == 90_000)
            );
            assert_eq!(wav.exists(), frames == 90_000);
        }
        let mut audio = hound::WavReader::open(wav).unwrap();
        assert_eq!(audio.duration(), 90_000);
        assert!(
            audio
                .samples::<i16>()
                .skip(89_800)
                .any(|s| s.unwrap() > 12_000)
        );
    }

    #[test]
    fn hard_read_failure_does_not_finish_a_slot_with_unverified_tuning() {
        use crate::source::CaptureInvalidated;
        let dir = tempfile::tempdir().unwrap();
        let decoder = capture_wavs(dir.path());
        let mut slice = test_slices()[1].clone();
        slice.offset_hz = 0;
        let source = fails_after(
            vec![Complex32::default(); 90_000],
            true,
            CaptureInvalidated::new("dial changed").into(),
        );
        let session = Session::new_multi(source, &[slice], &decoder).unwrap();
        let progress = session.progress();
        let error = session
            .run(&Cancel::new(), |_| panic!("unverified decode"))
            .unwrap_err();
        assert!(error.is::<CaptureInvalidated>());
        assert_eq!(progress.snapshot().captured_samples, 90_000);
        assert_eq!(progress.snapshot().slots_decoded, 0);
        assert!(!dir.path().join("ft4-261204_120000.wav").exists());
    }

    #[test]
    fn hard_read_failure_and_final_decoder_failure_are_both_reported() {
        use crate::source::kiwi::KiwiKick;
        let dir = tempfile::tempdir().unwrap();
        let decoder = capture_wavs(dir.path());
        test_script::write(&decoder, "#!/bin/sh\nexit 7\n");
        let mut slice = test_slices()[1].clone();
        slice.offset_hz = 0;
        for live in [false, true] {
            let failure: crate::Error = if live {
                KiwiKick::Backoff("5".into()).into()
            } else {
                std::io::Error::from(std::io::ErrorKind::UnexpectedEof).into()
            };
            let source = fails_after(vec![Complex32::default(); 90_000], live, failure);
            let session =
                Session::new_multi(source, std::slice::from_ref(&slice), &decoder).unwrap();
            let mut diagnostics = Vec::new();
            let error = session
                .run_with_diagnostics(
                    &Cancel::new(),
                    |_| panic!("unexpected decode"),
                    |event| diagnostics.push(event),
                )
                .unwrap_err();
            if live {
                assert_eq!(
                    error.downcast_ref::<KiwiKick>(),
                    Some(&KiwiKick::Backoff("5".into()))
                );
                assert!(
                    matches!(diagnostics.as_slice(), [Diagnostic::DecoderFailed { slice, mode: Mode::Ft4, .. }] if slice == "ft4")
                );
            } else {
                let error = error.to_string();
                assert!(
                    error.contains(
                        &std::io::Error::from(std::io::ErrorKind::UnexpectedEof).to_string()
                    ),
                    "{error}"
                );
                assert!(error.contains("decoder failed for replay slot"), "{error}");
            }
        }
    }

    fn test_slices() -> [Slice; 2] {
        [
            Slice {
                name: "ft8".into(),
                mode: Mode::Ft8,
                offset_hz: 0,
                decoder: "jt9".into(),
            },
            Slice {
                name: "ft4".into(),
                mode: Mode::Ft4,
                offset_hz: -5_000,
                decoder: "jt9".into(),
            },
        ]
    }

    #[test]
    fn live_decoder_timeout_isolated_on_rtl_tcp_loopback() {
        use crate::source::{Gain, ReceiverProfile, RtlConfig, RtlSource};
        use std::{
            cell::Cell,
            io::{Read, Write},
            net::TcpListener,
            time::Duration,
        };

        let dir = tempfile::tempdir().unwrap();
        let decoder = dir.path().join("jt9");
        test_script::write(
            &decoder,
            r#"#!/bin/sh
mode="$1"
for wav do :; done
if test "$mode" = "-5"; then
  marker="$(dirname "$0")/first-ft4"
  if test ! -e "$marker"; then
    touch "$marker"
    exec sleep 30
  fi
  symbol='+'
else
  symbol='~'
fi
utc=$(printf '%s' "$wav" | cut -c8-13)
printf '%s -12 -0.2 1200 %s  CQ K1ABC FN42\n<DecodeFinished> 0 1 0\n' "$utc" "$symbol"
"#,
        );

        let rate = 240_000;
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let endpoint = listener.local_addr().unwrap().to_string();
        let (timed_out, wait_for_timeout) = mpsc::channel();
        let server = thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(180)))
                .unwrap();
            socket
                .set_write_timeout(Some(Duration::from_secs(180)))
                .unwrap();
            socket.write_all(b"RTL0\0\0\0\0\0\0\0\0").unwrap();
            socket.read_exact(&mut [0; 30]).unwrap();
            let second = vec![128; rate as usize * 2];
            // Settling + 9 seconds: only the initial FT4 slot can be decoded.
            for _ in 0..10 {
                socket.write_all(&second).unwrap();
            }
            wait_for_timeout
                .recv_timeout(Duration::from_secs(180))
                .unwrap();
            // Release enough IQ for both modes only AFTER the timeout diagnostic.
            for _ in 0..9 {
                if let Err(error) = socket.write_all(&second) {
                    assert!(matches!(
                        error.kind(),
                        std::io::ErrorKind::BrokenPipe | std::io::ErrorKind::ConnectionReset
                    ));
                    return;
                }
            }
            // Keep the connection alive until the operator cancels.
            match socket.read(&mut [0; 1]) {
                Ok(0) => {}
                Err(error) if error.kind() == std::io::ErrorKind::ConnectionReset => {}
                result => panic!("unexpected receiver result: {result:?}"),
            }
        });
        let cancel = Cancel::new();
        let start = datetime!(2026-12-04 12:00 UTC);
        let source = RtlSource::connect(
            RtlConfig {
                endpoint,
                rate_hz: rate,
                rf_center_hz: 14_080_000,
                profile: ReceiverProfile::Tuner,
                converter_offset_hz: 0,
                gain: Gain::Auto,
                invert: false,
                bias_tee: false,
                ppm: 0,
                origin_override: Some(start),
            },
            &cancel,
        )
        .unwrap();
        let mut slices = test_slices();
        slices[1].name = "alternate-dial".into();
        let mut session = Session::new_multi(Box::new(source), &slices, &decoder).unwrap();
        session.slices[1]
            .1
            .as_mut()
            .unwrap()
            .set_timeout(Duration::from_secs(1));
        let failed = Cell::new(false);
        let recovered_ft4 = Cell::new(false);
        let decoded_ft8 = Cell::new(false);
        let stats = session
            .run_with_diagnostics(
                &cancel,
                |record| {
                    assert!(failed.get(), "decoded before the timeout was reported");
                    assert!(!cancel.is_cancelled());
                    assert_eq!(record.provenance, crate::decoder::Provenance::Live);
                    match record.mode {
                        Mode::Ft8 => {
                            assert_eq!(record.slot_utc, start);
                            decoded_ft8.set(true);
                        }
                        Mode::Ft4 => {
                            assert_eq!(record.slice, "alternate-dial");
                            assert!(record.slot_utc > start);
                            recovered_ft4.set(true);
                        }
                        _ => panic!("unexpected mode"),
                    }
                    if decoded_ft8.get() && recovered_ft4.get() {
                        cancel.cancel();
                    }
                },
                |event| {
                    let Diagnostic::DecoderFailed {
                        slice,
                        mode,
                        utc,
                        error,
                    } = event
                    else {
                        panic!("unexpected diagnostic: {event:?}");
                    };
                    assert_eq!(
                        (slice.as_str(), mode, utc),
                        ("alternate-dial", Mode::Ft4, start)
                    );
                    assert!(error.contains("timed out"), "{error}");
                    assert!(!cancel.is_cancelled());
                    assert!(!failed.replace(true));
                    timed_out.send(()).unwrap();
                },
            )
            .unwrap();
        server.join().unwrap();
        assert!(decoded_ft8.get() && recovered_ft4.get());
        assert_eq!(stats.slots_failed_by_slice["alternate-dial"], 1);
        assert_eq!(stats.slots_failed_by_slice["ft8"], 0);
        assert_eq!(stats.slots_decoded, 2);
    }

    #[test]
    fn replay_decoder_failure_is_fatal_and_attributed() {
        let dir = tempfile::tempdir().unwrap();
        let decoder = dir.path().join("jt9");
        test_script::write(&decoder, "#!/bin/sh\nexit 7\n");
        let start = datetime!(2026-12-04 12:00 UTC);
        let source = ScriptedSource {
            is_audio: false,
            lower: false,
            info: SourceInfo {
                rate_hz: 12_000,
                rf_center_hz: 14_080_000,
                start_utc: start,
            },
            steps: [(
                None,
                ReadOutcome::Block(IqBlock {
                    first_index: 0,
                    samples: vec![Complex32::default(); 8 * 12_000],
                }),
            )]
            .into(),
        };
        let session = Session::new_multi(Box::new(source), &test_slices()[1..], &decoder).unwrap();
        let progress = session.progress();
        let cancel = Cancel::new();
        let error = session
            .run(&cancel, |_| panic!("unexpected decode"))
            .unwrap_err();
        assert!(cancel.is_cancelled());
        assert!(
            error
                .to_string()
                .contains("slice ft4 (FT4): decoder failed for replay slot"),
            "{error}"
        );
        assert_eq!(progress.snapshot().slots_failed_by_slice["ft4"], 1);
    }

    #[test]
    fn full_event_channel_does_not_block_live_queue_or_lose_drop_counts() {
        let source = ScriptedSource {
            is_audio: false,
            lower: false,
            info: SourceInfo {
                rate_hz: 12_000,
                rf_center_hz: 14_080_000,
                start_utc: datetime!(2026-12-04 12:00 UTC),
            },
            steps: VecDeque::new(),
        };
        let mut session = Session::new_multi(
            Box::new(source),
            &test_slices(),
            &std::env::current_exe().unwrap(),
        )
        .unwrap();
        let progress = session.progress();
        let (tx, rx) = mpsc::sync_channel(0);
        let (done, completed) = mpsc::channel();
        let worker = thread::spawn(move || {
            let queue = (Mutex::new(Pending::default()), Condvar::new());
            let start = datetime!(2026-12-04 12:00 UTC);
            let slots = (0..4)
                .map(|i| Slot {
                    utc: start + time::Duration::milliseconds(i * 7500),
                    pcm: Vec::new(),
                    clipped: 0,
                })
                .collect();
            let delivery = LiveDelivery::default();
            let tx = EventSender {
                lower: false,
                tx,
                live: Some(&delivery),
                progress: &session.progress,
            };
            session.slices[1].0.enqueue(
                slots,
                &queue,
                true,
                &Cancel::new(),
                &session.progress,
                &tx,
            );
            let state = queue.0.lock().unwrap();
            assert_eq!(state.slots.len(), 2);
            assert_eq!(state.slots[0].0.utc, start + time::Duration::seconds(15));
            done.send(()).unwrap();
        });
        let result = completed.recv_timeout(std::time::Duration::from_secs(5));
        drop(rx);
        worker.join().unwrap();
        result.unwrap();
        let stats = progress.snapshot();
        assert_eq!(stats.slots_dropped, 2);
        assert_eq!(stats.slots_dropped_by_slice["ft4"], 2);
        assert_eq!(stats.slots_dropped_by_slice["ft8"], 0);
    }

    #[test]
    fn stalled_continuous_worker_drops_its_audio_without_stalling_ft8() {
        struct LiveBlocks {
            blocks: u64,
            events: mpsc::Sender<GateEvent>,
        }
        impl IqSource for LiveBlocks {
            fn info(&self) -> SourceInfo {
                SourceInfo {
                    rate_hz: 12_000,
                    rf_center_hz: 14_080_000,
                    start_utc: datetime!(2026-12-04 12:00 UTC),
                }
            }
            fn is_live(&self) -> bool {
                true
            }
            fn read_block(&mut self, _: &Cancel) -> Result<Option<IqBlock>> {
                if self.blocks == 16 {
                    return Ok(None);
                }
                self.events.send(GateEvent::CaptureProgress)?;
                let first_index = self.blocks * 12_000;
                self.blocks += 1;
                Ok(Some(IqBlock {
                    first_index,
                    samples: vec![Complex32::default(); 12_000],
                }))
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let decoder = dir.path().join("jt9");
        test_script::write(
            &decoder,
            r#"#!/bin/sh
for wav do :; done
utc=$(printf '%s' "$wav" | cut -c8-13)
printf '%s -12 -0.2 1200 ~  CQ K1ABC FN42\n<DecodeFinished> 0 1 0\n' "$utc"
"#,
        );
        let mut slices = test_slices();
        slices[1] = Slice {
            name: "psk".into(),
            mode: Mode::Psk31,
            offset_hz: -5000,
            decoder: "psk31".into(),
        };
        let (events, gate) = CaptureGate::new(std::time::Duration::from_secs(30));
        let source = LiveBlocks {
            blocks: 0,
            events: events.clone(),
        };
        let mut session = Session::new_multi(Box::new(source), &slices, &decoder).unwrap();
        let progress = session.progress();
        session.continuous_gate = Some(gate);
        let mut received = false;
        let error = session
            .run_received(
                &Cancel::new(),
                |record| {
                    if let ReceiveRecord::Digital(record) = record {
                        assert_eq!(record.message, "CQ K1ABC FN42");
                        assert!(progress.snapshot().audio_blocks_dropped_by_slice["psk"] > 0);
                        assert_eq!(record.slice, "ft8");
                        assert_eq!(record.mode, Mode::Ft8);
                        events.send(GateEvent::Release).unwrap();
                        received = true;
                    }
                },
                |_| {},
                None,
            )
            .unwrap_err();
        assert!(error.to_string().contains("disconnected"), "{error}");
        assert!(received);
        let stats = progress.snapshot();
        assert_eq!(stats.captured_samples, 16 * 12_000);
        assert_eq!(stats.slots_decoded, 1);
        assert_eq!(stats.slots_dropped, 0);
    }

    #[test]
    fn live_overload_drops_only_slow_slices_slots() {
        struct PacedSource {
            directory: std::path::PathBuf,
            blocks: u64,
        }
        impl IqSource for PacedSource {
            fn info(&self) -> SourceInfo {
                SourceInfo {
                    rate_hz: 12_000,
                    rf_center_hz: 14_080_000,
                    start_utc: datetime!(2026-12-04 12:00 UTC),
                }
            }
            fn is_live(&self) -> bool {
                true
            }
            fn read_block(&mut self, cancel: &Cancel) -> Result<Option<IqBlock>> {
                if self.blocks > 0 {
                    let marker = self
                        .directory
                        .join(format!("261204_1200{:02}.wav", (self.blocks - 1) * 15));
                    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
                    while !marker.exists() {
                        if cancel.is_cancelled() || std::time::Instant::now() >= deadline {
                            return Err("fast decoder stalled behind slow decoder".into());
                        }
                        thread::sleep(std::time::Duration::from_millis(10));
                    }
                }
                if self.blocks == 4 {
                    fs::write(self.directory.join("release"), "")?;
                    return Ok(None);
                }
                let blocks = self.blocks;
                self.blocks += 1;
                let first = if blocks == 0 { 0 } else { 1 + blocks * 15 };
                let seconds = if blocks == 0 { 16 } else { 15 };
                Ok(Some(IqBlock {
                    first_index: first * 12_000,
                    samples: vec![Complex32::default(); seconds * 12_000],
                }))
            }
        }

        let dir = tempfile::tempdir().unwrap();
        let decoder = dir.path().join("jt9");
        test_script::write(
            &decoder,
            r#"#!/bin/sh
mode="$1"
for wav do :; done
dir="$(dirname "$0")"
if test "$mode" = "-5"; then
  while test ! -f "$dir/release"; do sleep 0.01; done
else
  cp "$wav" "$dir/$wav"
fi
echo '<DecodeFinished> 0 0 0'
"#,
        );
        let source = PacedSource {
            directory: dir.path().into(),
            blocks: 0,
        };
        let mut session = Session::new_multi(Box::new(source), &test_slices(), &decoder).unwrap();
        // Debug DSP may take longer than the ordinary decoder timeout on a busy CI host.
        session.slices[1]
            .1
            .as_mut()
            .unwrap()
            .set_timeout(std::time::Duration::from_secs(180));
        let progress = session.progress();
        let mut dropped = Vec::new();
        let error = session
            .run_with_diagnostics(
                &Cancel::new(),
                |_| {},
                |event| {
                    let Diagnostic::DroppedSlot { slice, mode, utc } = event else {
                        panic!("unexpected diagnostic: {event:?}");
                    };
                    assert_eq!((slice.as_str(), mode), ("ft4", Mode::Ft4));
                    dropped.push(utc);
                },
            )
            .unwrap_err();
        assert!(error.to_string().contains("disconnected"), "{error}");
        let stats = progress.snapshot();
        assert_eq!(stats.captured_samples, 61 * 12_000);
        assert!(stats.slots_dropped >= 4, "{stats:?}");
        assert_eq!(stats.slots_dropped + stats.slots_decoded, 12);
        assert_eq!(stats.slots_dropped_by_slice["ft8"], 0);
        assert_eq!(stats.slots_dropped_by_slice["ft4"], stats.slots_dropped);
        assert_eq!(dropped.len() as u64, stats.slots_dropped);
        for second in ["00", "15", "30", "45"] {
            assert!(dir.path().join(format!("261204_1200{second}.wav")).exists());
        }
    }
}
