use crate::{
    Cancel, Decode, Result,
    config::{Slice, validate_slices},
    cw::{CwDecoder, CwEvent},
    decoder::{Jt9Backend, Mode, Provenance},
    slice::{AudioBlock, UsbSlice},
    slot::{Slot, SlotFramer},
    source::{GapKind, IqSource, ReadOutcome, SourceInfo},
    spectrum::{BINS, Spectrum},
    text::{TextDecoder, TextEvent},
};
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
    /// Live digital records discarded when the consumer cannot keep up, by slice name.
    pub digital_events_dropped: BTreeMap<String, u64>,
}

#[derive(Debug, Default)]
pub struct SessionProgress {
    captured_samples: AtomicU64,
    dropped_samples: AtomicU64,
    overflows: AtomicU64,
    unknown_gaps: AtomicU64,
    slots_decoded: AtomicU64,
    slots_dropped_by_slice: BTreeMap<String, AtomicU64>,
    slots_failed_by_slice: BTreeMap<String, AtomicU64>,
    clipped_samples: AtomicU64,
    cw_events_dropped: BTreeMap<String, AtomicU64>,
    audio_blocks_dropped_by_slice: BTreeMap<String, AtomicU64>,
    text_events_dropped: BTreeMap<String, AtomicU64>,
    digital_events_dropped: BTreeMap<String, AtomicU64>,
}

impl SessionProgress {
    fn new(slices: &[Slice]) -> Self {
        let counters = || {
            slices
                .iter()
                .map(|slice| (slice.name.clone(), AtomicU64::new(0)))
                .collect()
        };
        Self {
            slots_dropped_by_slice: counters(),
            slots_failed_by_slice: counters(),
            cw_events_dropped: slices
                .iter()
                .filter(|slice| slice.mode == Mode::Cw)
                .map(|slice| (slice.name.clone(), AtomicU64::new(0)))
                .collect(),
            audio_blocks_dropped_by_slice: slices
                .iter()
                .filter(|slice| slice.mode.period_nanos() == 0)
                .map(|slice| (slice.name.clone(), AtomicU64::new(0)))
                .collect(),
            text_events_dropped: slices
                .iter()
                .filter(|slice| slice.mode.period_nanos() == 0 && slice.mode != Mode::Cw)
                .map(|slice| (slice.name.clone(), AtomicU64::new(0)))
                .collect(),
            digital_events_dropped: slices
                .iter()
                .filter(|slice| slice.mode.period_nanos() > 0)
                .map(|slice| (slice.name.clone(), AtomicU64::new(0)))
                .collect(),
            ..Self::default()
        }
    }

    pub fn snapshot(&self) -> SessionStats {
        let snapshot = |counters: &BTreeMap<String, AtomicU64>| {
            counters
                .iter()
                .map(|(id, count)| (id.clone(), count.load(Relaxed)))
                .collect::<BTreeMap<_, _>>()
        };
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
    pub segment: u64,
    pub slice: String,
    pub dial_hz: i64,
    pub provenance: Provenance,
    pub event: CwEvent,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TextRecord {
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
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SliceState {
    pub slice: String,
    pub mode: Mode,
    pub phase: SlicePhase,
}

/// Session-scoped event bus. Slice names are unique within this source session.
#[derive(Clone, Debug, PartialEq)]
pub enum SessionEvent {
    Decode(ReceiveRecord),
    SliceState(SliceState),
    Diagnostic(Diagnostic),
}

const EVENT_CAPACITY: usize = 32;

// A live queue has independent allowances for CW, diagnostics and each digital
// slice. State is latest-wins; a slot's records occupy one entry regardless of
// record count (jt9 output itself is bounded). No callback runs under the lock.
const DIGITAL_BATCH_CAPACITY: usize = 2;

enum DeliveryItem {
    Event(SessionEvent),
    Digital { slice: String, records: Vec<Decode> },
    Wake,
}

#[derive(Default)]
struct LiveDelivery {
    pending: Mutex<VecDeque<DeliveryItem>>,
}

impl LiveDelivery {
    fn push(&self, item: DeliveryItem, progress: &SessionProgress) {
        let mut pending = self.pending.lock().unwrap();
        match &item {
            DeliveryItem::Event(SessionEvent::SliceState(state)) => {
                pending.retain(|entry| {
                    !matches!(entry,
                    DeliveryItem::Event(SessionEvent::SliceState(old)) if old.slice == state.slice)
                });
            }
            DeliveryItem::Event(SessionEvent::Decode(ReceiveRecord::Cw(record))) => {
                if pending
                    .iter()
                    .filter(|entry| {
                        matches!(
                            entry,
                            DeliveryItem::Event(SessionEvent::Decode(ReceiveRecord::Cw(_)))
                        )
                    })
                    .count()
                    >= EVENT_CAPACITY
                {
                    progress.cw_events_dropped[&record.slice].fetch_add(1, Relaxed);
                    return;
                }
            }
            DeliveryItem::Event(SessionEvent::Decode(ReceiveRecord::Text(record))) => {
                if pending.iter().filter(|entry|
                    matches!(entry, DeliveryItem::Event(SessionEvent::Decode(ReceiveRecord::Text(old))) if old.slice == record.slice)
                ).count() >= EVENT_CAPACITY {
                    progress.text_events_dropped[&record.slice].fetch_add(1, Relaxed);
                    return;
                }
            }
            DeliveryItem::Digital { slice, records } => {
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
                    progress.digital_events_dropped[slice].fetch_add(records.len() as u64, Relaxed);
                    return;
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
        self.publish(DeliveryItem::Event(event))
    }

    fn digital(&self, slice: String, mut records: Vec<Decode>) -> Result<()> {
        if self.live.is_some() {
            for record in &mut records {
                record.provenance = Provenance::Live;
            }
            self.publish(DeliveryItem::Digital { slice, records })
        } else {
            for record in records {
                self.send(SessionEvent::Decode(ReceiveRecord::Digital(record)))?;
            }
            Ok(())
        }
    }
}

fn dispatch(item: DeliveryItem, consume: &mut impl FnMut(SessionEvent)) {
    match item {
        DeliveryItem::Event(event) => consume(event),
        DeliveryItem::Digital { records, .. } => {
            for record in records {
                consume(SessionEvent::Decode(ReceiveRecord::Digital(record)));
            }
        }
        DeliveryItem::Wake => unreachable!("wake is not a session event"),
    }
}

#[derive(Default)]
struct Pending {
    slots: VecDeque<(u64, Slot)>,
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
    ) -> Result<(Vec<Decode>, Vec<crate::js8::Js8ChecksumRejection>)> {
        match self {
            Self::Jt9(decoder) => Ok((decoder.decode_slot(slot, cancel)?, Vec::new())),
            Self::Js8(decoder) => {
                let decoded = decoder.decode_slot(slot, cancel)?;
                Ok((decoded.decodes, decoded.rejections))
            }
        }
    }
}

enum CaptureDecoder {
    Slotted(SlotFramer),
    Continuous,
}

impl CaptureDecoder {
    fn new(mode: Mode, start: time::OffsetDateTime) -> Result<Self> {
        Ok(if mode.period_nanos() == 0 {
            Self::Continuous
        } else {
            Self::Slotted(SlotFramer::with_mode(start, mode)?)
        })
    }
}

struct AudioWork {
    block: AudioBlock,
    anchor: time::OffsetDateTime,
    segment: u64,
}

const AUDIO_QUEUE_CAPACITY: usize = 8;

enum ContinuousReceiver {
    Cw(Box<CwDecoder>),
    Text(Box<TextDecoder>),
}

impl ContinuousReceiver {
    fn new(mode: Mode, anchor: time::OffsetDateTime) -> Result<Self> {
        if mode == Mode::Cw {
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
    identity: (String, Mode, i64),
    live: bool,
) -> Result<()> {
    let (slice, mode, dial_hz) = identity;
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
                receiver = Some(ContinuousReceiver::new(mode, utc)?);
            }
            previous = Some((source_segment, block.first_index + block.mono.len() as u64));
            block.first_index -= origin;
            match receiver.as_mut().unwrap() {
                ContinuousReceiver::Cw(decoder) => {
                    for event in decoder.push(block)? {
                        tx.send(SessionEvent::Decode(ReceiveRecord::Cw(CwRecord {
                            segment,
                            slice: slice.clone(),
                            dial_hz,
                            provenance,
                            event,
                        })))?;
                    }
                }
                ContinuousReceiver::Text(decoder) => {
                    for event in decoder.push(block)? {
                        tx.send(SessionEvent::Decode(ReceiveRecord::Text(TextRecord {
                            mode,
                            slice: slice.clone(),
                            dial_hz,
                            provenance,
                            segment,
                            event,
                        })))?;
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
    name: String,
    dial_hz: i64,
    offset_hz: i64,
    mode: Mode,
    slice: UsbSlice,
    capture_decoder: CaptureDecoder,
    anchor: time::OffsetDateTime,
    last_slot: Option<time::OffsetDateTime>,
    segment: u64,
}

impl SliceCapture {
    fn state(&self, phase: SlicePhase) -> SessionEvent {
        SessionEvent::SliceState(SliceState {
            slice: self.name.clone(),
            mode: self.mode,
            phase,
        })
    }

    fn reanchor(&mut self, info: SourceInfo) -> Result<()> {
        self.segment += 1;
        self.anchor = info.start_utc;
        self.slice = UsbSlice::new(info.rate_hz, self.offset_hz)?;
        self.capture_decoder = CaptureDecoder::new(self.mode, info.start_utc)?;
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
        match &mut self.capture_decoder {
            CaptureDecoder::Slotted(framer) => framer.push(audio),
            CaptureDecoder::Continuous => {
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
                    state.audio.pop_front();
                    progress.audio_blocks_dropped_by_slice[&self.name].fetch_add(1, Relaxed);
                }
                state.audio.push_back(AudioWork {
                    block: audio,
                    anchor: self.anchor,
                    segment: self.segment,
                });
                queue.1.notify_all();
                Ok(Vec::new())
            }
        }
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
                progress.slots_dropped_by_slice[&self.name].fetch_add(1, Relaxed);
                state.slots.pop_front()
            } else {
                None
            };
            progress.clipped_samples.fetch_add(slot.clipped, Relaxed);
            state.slots.push_back((self.segment, slot));
            queue.1.notify_all();
            drop(state);
            if let Some(dropped) = dropped {
                // Warnings are best effort when the consumer is slow; counters are exact.
                let _ = tx.send(SessionEvent::Diagnostic(Diagnostic::DroppedSlot {
                    slice: self.name.clone(),
                    mode: self.mode,
                    utc: dropped.1.utc,
                }));
            }
        }
    }
}

/// Receives an FFT row, or None on an IQ discontinuity.
pub type SpectrumObserver<'a> = dyn FnMut(SourceInfo, Option<[u8; BINS]>) + Send + 'a;

/// A single-use decoding session. Running it consumes the source and DSP state.
pub struct Session {
    progress: Arc<SessionProgress>,
    source: Box<dyn IqSource>,
    slices: Vec<(SliceCapture, Option<SlotBackend>)>,
    #[cfg(test)]
    continuous_gate: Option<mpsc::Receiver<()>>,
}

impl Session {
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
        let info = source.info();
        validate_slices(slices, info.rate_hz, info.rf_center_hz)?;
        let progress = Arc::new(SessionProgress::new(slices));
        let slices = slices
            .iter()
            .map(|config| {
                let dial = info
                    .rf_center_hz
                    .checked_add(config.offset_hz)
                    .ok_or("dial frequency overflow")?;
                Ok((
                    SliceCapture {
                        name: config.name.clone(),
                        dial_hz: dial,
                        offset_hz: config.offset_hz,
                        mode: config.mode,
                        slice: UsbSlice::new(info.rate_hz, config.offset_hz)?,
                        capture_decoder: CaptureDecoder::new(config.mode, info.start_utc)?,
                        anchor: info.start_utc,
                        last_slot: None,
                        segment: 0,
                    },
                    if config.mode.period_nanos() == 0 {
                        None
                    } else if config.mode.js8_speed().is_some() {
                        Some(SlotBackend::Js8(crate::js8::Js8Backend::new(
                            config.mode,
                            config.name.clone(),
                            dial,
                        )?))
                    } else {
                        Some(SlotBackend::Jt9(Jt9Backend::with_mode(
                            jt9,
                            config.name.clone(),
                            dial,
                            config.mode,
                        )?))
                    },
                ))
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(Self {
            progress,
            slices,
            source,
            #[cfg(test)]
            continuous_gate: None,
        })
    }

    /// May be polled while capture or decoding is in flight, and after failure.
    pub fn progress(&self) -> Arc<SessionProgress> {
        Arc::clone(&self.progress)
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
                SessionEvent::Decode(record) => consume(record),
                SessionEvent::Diagnostic(message) => diagnostic(message),
                SessionEvent::SliceState(_) => {}
            },
            observer,
        )
    }

    pub fn run_events(
        self,
        cancel: &Cancel,
        mut consume: impl FnMut(SessionEvent),
        mut observer: Option<&mut SpectrumObserver<'_>>,
    ) -> Result<SessionStats> {
        let live = self.source.is_live();
        let live_delivery = live.then(LiveDelivery::default);
        let (tx, rx) = mpsc::sync_channel(if live { 1 } else { EVENT_CAPACITY });

        let Self {
            progress,
            mut source,
            slices,
            #[cfg(test)]
            mut continuous_gate,
        } = self;
        let (mut slices, decoders): (Vec<_>, Vec<_>) = slices.into_iter().unzip();
        let identities: Vec<_> = slices
            .iter()
            .map(|slice| (slice.name.clone(), slice.mode, slice.dial_hz))
            .collect();
        let queues: Vec<_> = (0..slices.len())
            .map(|_| (Mutex::new(Pending::default()), Condvar::new()))
            .collect();
        thread::scope(|scope| {
            let queues = &queues;
            let progress = &*progress;
            let tx = EventSender {
                tx,
                live: live_delivery.as_ref(),
                progress,
            };
            let capture_tx = tx.clone();
            let capture = scope.spawn(move || -> Result<()> {
                let result = (|| -> Result<()> {
                    let mut spectrum = observer
                        .as_ref()
                        .map(|_| Spectrum::new(source.info().rate_hz));
                    let mut reanchor = false;
                    let mut capturing = false;
                    let mut segment_first = 0;
                    while !cancel.is_cancelled() {
                        match source.read_next(cancel)? {
                            ReadOutcome::Block(mut block) => {
                                if reanchor {
                                    let info = source.info();
                                    for slice in &mut slices {
                                        slice.reanchor(info)?;
                                    }
                                    if let Some(spectrum) = &mut spectrum {
                                        spectrum.reset(info.rate_hz);
                                    }
                                    segment_first = block.first_index;
                                    reanchor = false;
                                }
                                if !capturing {
                                    for slice in &slices {
                                        capture_tx.send(slice.state(SlicePhase::Capturing))?;
                                    }
                                    capturing = true;
                                }
                                block.first_index = block
                                    .first_index
                                    .checked_sub(segment_first)
                                    .ok_or("IQ index precedes the current continuous segment")?;
                                progress
                                    .captured_samples
                                    .fetch_add(block.samples.len() as u64, Relaxed);
                                if let (Some(spectrum), Some(observer)) =
                                    (&mut spectrum, &mut observer)
                                {
                                    let info = source.info();
                                    spectrum.push(&block.samples, |row| observer(info, Some(row)));
                                }
                                for (slice, queue) in slices.iter_mut().zip(queues) {
                                    let Some(audio) = slice.slice.push(&block)? else {
                                        continue;
                                    };
                                    let slots =
                                        slice.audio(audio, queue, live, cancel, progress)?;
                                    slice.enqueue(
                                        slots,
                                        queue,
                                        live,
                                        cancel,
                                        progress,
                                        &capture_tx,
                                    );
                                }
                            }
                            ReadOutcome::Gap {
                                kind,
                                missing_samples,
                            } => {
                                reanchor = true;
                                capturing = false;
                                for slice in &slices {
                                    capture_tx.send(slice.state(SlicePhase::Gap))?;
                                }
                                if let (Some(spectrum), Some(observer)) =
                                    (&mut spectrum, &mut observer)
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
                                        .try_update(Relaxed, Relaxed, |total| {
                                            total.checked_add(count)
                                        })
                                        .map_err(|_| "dropped sample count overflow")?;
                                } else {
                                    progress.unknown_gaps.fetch_add(1, Relaxed);
                                }
                            }
                            ReadOutcome::End => break,
                        }
                    }
                    if !cancel.is_cancelled() && !reanchor {
                        for (slice, queue) in slices.iter_mut().zip(queues) {
                            if let Some(audio) = slice.slice.finish()? {
                                let slots = slice.audio(audio, queue, live, cancel, progress)?;
                                slice.enqueue(slots, queue, live, cancel, progress, &capture_tx);
                            }
                        }
                    }
                    if live && !cancel.is_cancelled() {
                        return Err("live IQ source disconnected".into());
                    }
                    Ok(())
                })();
                let end_states = slices
                    .iter()
                    .try_for_each(|slice| capture_tx.send(slice.state(SlicePhase::CaptureEnded)));
                for queue in queues {
                    let mut state = queue.0.lock().unwrap();
                    state.closed = true;
                    queue.1.notify_all();
                }
                result?;
                end_states?;
                Ok(())
            });
            let workers: Vec<_> = decoders
                .into_iter()
                .zip(queues)
                .zip(identities)
                .map(|((decoder, queue), (slice, mode, dial_hz))| {
                    let tx = tx.clone();
                    #[cfg(test)]
                    let gate = decoder.is_none().then(|| continuous_gate.take()).flatten();
                    scope.spawn(move || -> Result<()> {
                        let Some(mut decoder) = decoder else {
                            #[cfg(test)]
                            if let Some(gate) = gate { gate.recv_timeout(std::time::Duration::from_secs(30))?; }
                            return continuous_worker(queue, cancel, &tx, (slice, mode, dial_hz), live);
                        };
                        let result = (|| {
                            let mut last_segment = None;
                            loop {
                                let (segment, slot) = {
                                    let mut state = queue.0.lock().unwrap();
                                    while state.slots.is_empty()
                                        && !state.closed
                                        && !cancel.is_cancelled()
                                    {
                                        state = queue
                                            .1
                                            .wait_timeout(
                                                state,
                                                std::time::Duration::from_millis(100),
                                            )
                                            .unwrap()
                                            .0;
                                    }
                                    if cancel.is_cancelled() {
                                        break;
                                    }
                                    let Some(slot) = state.slots.pop_front() else {
                                        break;
                                    };
                                    queue.1.notify_all();
                                    slot
                                };
                                if last_segment.is_some_and(|previous| previous != segment) {
                                    tx.digital(slice.clone(), decoder.finish_segment())?;
                                }
                                last_segment = Some(segment);
                                let utc = slot.utc;
                                let (records, rejections) = match decoder.decode_slot(slot, cancel) {
                                    Ok(outcome) => outcome,
                                    Err(_) if cancel.is_cancelled() => break,
                                    Err(error) => {
                                        progress.slots_failed_by_slice[&slice].fetch_add(1, Relaxed);
                                        if !live {
                                            return Err(format!("slice {slice} ({mode}): decoder failed for replay slot {utc}: {error}").into());
                                        }
                                        tx.send(SessionEvent::Diagnostic(Diagnostic::DecoderFailed {
                                            slice: slice.clone(),
                                            mode,
                                            utc,
                                            error: error.to_string(),
                                        }))?;
                                        continue;
                                    }
                                };
                                if cancel.is_cancelled() {
                                    break;
                                }
                                for rejection in rejections {
                                    tx.send(SessionEvent::Diagnostic(Diagnostic::ChecksumRejected {
                                        slice: rejection.slice,
                                        utc: rejection.slot_utc,
                                        df_hz: rejection.df_hz,
                                    }))?;
                                }
                                tx.digital(slice.clone(), records)?;
                                progress.slots_decoded.fetch_add(1, Relaxed);
                            }
                            if !cancel.is_cancelled() {
                                tx.digital(slice.clone(), decoder.finish_segment())?;
                            }
                            Ok(())
                        })();
                        if result.is_err() {
                            cancel.cancel();
                            queue.1.notify_all();
                        }
                        result
                    })
                })
                .collect();
            drop(tx);
            for item in rx {
                if let Some(delivery) = &live_delivery {
                    while let Some(item) = delivery.pop() {
                        dispatch(item, &mut consume);
                    }
                } else {
                    dispatch(item, &mut consume);
                }
            }
            for worker in workers {
                worker.join().map_err(|_| "decoder worker panicked")??;
            }
            capture.join().map_err(|_| "capture worker panicked")??;
            Ok(progress.snapshot())
        })
    }
}

#[cfg(test)]
mod delivery_tests {
    use super::*;
    use time::OffsetDateTime;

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
            tx,
            live: Some(&delivery),
            progress: &progress,
        };
        let records = |name: &str| {
            vec![
                Decode {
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
                };
                65
            ]
        };
        for _ in 0..(DIGITAL_BATCH_CAPACITY + 1) {
            tx.digital("ft8-a".into(), records("ft8-a")).unwrap();
        }
        tx.digital("ft8-b".into(), records("ft8-b")).unwrap();
        for phase in [
            SlicePhase::Capturing,
            SlicePhase::Gap,
            SlicePhase::CaptureEnded,
        ] {
            for slice in &slices {
                tx.send(SessionEvent::SliceState(SliceState {
                    slice: slice.name.clone(),
                    mode: slice.mode,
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
            tx,
            live: Some(&delivery),
            progress: &progress,
        };
        let send = |slice: &Slice, fragment_index| {
            tx.send(SessionEvent::Decode(ReceiveRecord::Text(TextRecord {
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
    fn live_cw_allowance_is_bounded_and_losses_are_attributed() {
        let slices = ["cw-a", "cw-b"].map(|name| Slice {
            name: name.into(),
            mode: Mode::Cw,
            decoder: "cw".into(),
            offset_hz: 0,
        });
        let progress = SessionProgress::new(&slices);
        let delivery = LiveDelivery::default();
        let (tx, _rx) = mpsc::sync_channel(1);
        let tx = EventSender {
            tx,
            live: Some(&delivery),
            progress: &progress,
        };
        let record = |name: &str| CwRecord {
            segment: 0,
            slice: name.into(),
            dial_hz: 14_059_300,
            provenance: Provenance::Live,
            event: CwEvent {
                utc: OffsetDateTime::UNIX_EPOCH,
                mark_start_utc: OffsetDateTime::UNIX_EPOCH,
                tone_hz: 700.,
                wpm: 20.,
                confidence: 1.,
                text: "E".into(),
            },
        };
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
    use num_complex::Complex32;
    use std::{fs, os::unix::fs::PermissionsExt};
    use time::{OffsetDateTime, macros::datetime};

    struct ScriptedSource {
        info: SourceInfo,
        steps: VecDeque<(Option<OffsetDateTime>, ReadOutcome)>,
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
    fn gaps_drop_partial_slots_reset_dsp_and_preserve_completed_utc() {
        check_gaps(false);
        check_gaps(true);
    }

    fn check_gaps(multi: bool) {
        let dir = tempfile::tempdir().unwrap();
        let decoder = dir.path().join("jt9");
        // Capture the WAVs handed to the decoder; detect a second submission of a UTC.
        fs::write(
            &decoder,
            r#"#!/bin/sh
mode="$1"
for wav do :; done
if test "$mode" = "-5"; then wav_prefix=ft4-; fi
dest="$(dirname "$0")/$wav_prefix$wav"
test ! -e "$dest" && cp "$wav" "$dest" || exit 1
echo '<DecodeFinished> 0 0 0'
"#,
        )
        .unwrap();
        fs::set_permissions(&decoder, fs::Permissions::from_mode(0o700)).unwrap();

        let rate = 12_000;
        let start = datetime!(2026-12-04 12:00 UTC);
        let block = |first_index, seconds, amplitude| {
            ReadOutcome::Block(IqBlock {
                first_index,
                samples: vec![Complex32::new(amplitude, 0.0); seconds * rate as usize],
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
        let source = ScriptedSource {
            info: SourceInfo {
                rate_hz: rate,
                rf_center_hz: 14_074_000,
                start_utc: start,
            },
            steps: [
                (None, block(0, 22, 1.0)),
                gap(GapKind::Overflow, None),
                gap(GapKind::Corruption, Some(7)),
                (Some(later), block(300_000, 16, 0.0)),
                gap(GapKind::Discontinuity, Some(19)),
                // A wall-clock correction overlaps the previously completed slot.
                (Some(later), block(0, 30, 0.0)),
            ]
            .into(),
        };
        let session = if multi {
            Session::new_multi(Box::new(source), &test_slices(), &decoder)
        } else {
            Session::new(Box::new(source), "rx".into(), 0, &decoder)
        };
        let stats = session.unwrap().run(&Cancel::new(), |_| {}).unwrap();
        assert_eq!(stats.captured_samples, (22 + 16 + 30) * u64::from(rate));
        assert_eq!(stats.dropped_samples, 26);
        assert_eq!(stats.overflows, 1);
        assert_eq!(stats.unknown_gaps, 1);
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
        fs::write(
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
        )
        .unwrap();
        fs::set_permissions(&decoder, fs::Permissions::from_mode(0o700)).unwrap();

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
        fs::write(&decoder, "#!/bin/sh\nexit 7\n").unwrap();
        fs::set_permissions(&decoder, fs::Permissions::from_mode(0o700)).unwrap();
        let start = datetime!(2026-12-04 12:00 UTC);
        let source = ScriptedSource {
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
            assert_eq!(state.slots[0].1.utc, start + time::Duration::seconds(15));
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
        struct LiveBlocks(u64);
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
                if self.0 == 16 {
                    return Ok(None);
                }
                let first_index = self.0 * 12_000;
                self.0 += 1;
                Ok(Some(IqBlock {
                    first_index,
                    samples: vec![Complex32::default(); 12_000],
                }))
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let decoder = dir.path().join("jt9");
        fs::write(
            &decoder,
            r#"#!/bin/sh
for wav do :; done
utc=$(printf '%s' "$wav" | cut -c8-13)
printf '%s -12 -0.2 1200 ~  CQ K1ABC FN42\n<DecodeFinished> 0 1 0\n' "$utc"
"#,
        )
        .unwrap();
        fs::set_permissions(&decoder, fs::Permissions::from_mode(0o700)).unwrap();
        let mut slices = test_slices();
        slices[1] = Slice {
            name: "psk".into(),
            mode: Mode::Psk31,
            offset_hz: -5000,
            decoder: "psk31".into(),
        };
        let mut session = Session::new_multi(Box::new(LiveBlocks(0)), &slices, &decoder).unwrap();
        let progress = session.progress();
        let (release, gate) = mpsc::channel();
        session.continuous_gate = Some(gate);
        let mut received = false;
        let error = session
            .run_received(
                &Cancel::new(),
                |record| {
                    if let ReceiveRecord::Digital(record) = record {
                        assert_eq!(record.message, "CQ K1ABC FN42");
                        assert!(progress.snapshot().audio_blocks_dropped_by_slice["psk"] > 0);
                        release.send(()).unwrap();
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
        fs::write(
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
        )
        .unwrap();
        fs::set_permissions(&decoder, fs::Permissions::from_mode(0o700)).unwrap();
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
