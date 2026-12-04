use crate::{
    Cancel, Decode, Result,
    config::{Slice, validate_slices},
    decoder::{Jt9Backend, Mode},
    radio::{CentreProvenance, RadioControl, RetuneOutcome},
    slice::UsbSlice,
    slot::{Slot, SlotFramer},
    source::{GapKind, IqBlock, IqSource, ReadOutcome, SourceInfo},
    spectrum::{BINS, Spectrum},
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
    }

    pub fn snapshot(&self) -> SessionStats {
        let slots_dropped_by_slice = self.slots_dropped_by_slice.lock().unwrap().clone();
        SessionStats {
            captured_samples: self.captured_samples.load(Relaxed),
            dropped_samples: self.dropped_samples.load(Relaxed),
            overflows: self.overflows.load(Relaxed),
            unknown_gaps: self.unknown_gaps.load(Relaxed),
            slots_decoded: self.slots_decoded.load(Relaxed),
            slots_dropped: slots_dropped_by_slice.values().sum(),
            slots_dropped_by_slice,
            slots_failed_by_slice: self.slots_failed_by_slice.lock().unwrap().clone(),
            clipped_samples: self.clipped_samples.load(Relaxed),
        }
    }
}

#[derive(Debug, Clone)]
pub enum Diagnostic {
    DroppedSlot {
        slice: String,
        mode: Mode,
        utc: time::OffsetDateTime,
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

enum Event {
    Decode(Decode),
    Diagnostic(Diagnostic),
}

#[derive(Default)]
struct Pending {
    slots: VecDeque<Slot>,
    closed: bool,
}

type Queue = (Mutex<Pending>, Condvar);

struct SliceCapture {
    id: String,
    offset_hz: i64,
    mode: Mode,
    slice: UsbSlice,
    framer: SlotFramer,
    last_slot: Option<time::OffsetDateTime>,
}

impl SliceCapture {
    fn reanchor(&mut self, info: SourceInfo) -> Result<()> {
        self.slice = UsbSlice::new(info.rate_hz, self.offset_hz)?;
        self.framer = SlotFramer::with_mode(info.start_utc, self.mode)?;
        Ok(())
    }

    fn push(&mut self, block: &IqBlock) -> Result<Vec<Slot>> {
        match self.slice.push(block)? {
            Some(audio) => self.framer.push(audio),
            None => Ok(Vec::new()),
        }
    }

    fn enqueue(
        &mut self,
        slots: Vec<Slot>,
        queue: &Queue,
        live: bool,
        cancel: &Cancel,
        progress: &SessionProgress,
        tx: &mpsc::SyncSender<Event>,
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
                *progress
                    .slots_dropped_by_slice
                    .lock()
                    .unwrap()
                    .get_mut(&self.id)
                    .unwrap() += 1;
                state.slots.pop_front()
            } else {
                None
            };
            progress.clipped_samples.fetch_add(slot.clipped, Relaxed);
            state.slots.push_back(slot);
            queue.1.notify_all();
            drop(state);
            if let Some(dropped) = dropped {
                // Warnings are best effort when the consumer is slow; counters are exact.
                let _ = tx.try_send(Event::Diagnostic(Diagnostic::DroppedSlot {
                    slice: self.id.clone(),
                    mode: self.mode,
                    utc: dropped.utc,
                }));
            }
        }
    }
}

/// Receives an FFT row, or None on an IQ discontinuity.
pub type SpectrumObserver<'a> = dyn FnMut(SourceInfo, Option<[u8; BINS]>) + Send + 'a;

/// Request a new RF centre and the replacement slice layout at that centre.
pub struct CentreRetune {
    pub center_hz: i64,
    pub slices: Vec<Slice>,
}

/// A single-use decoding session. Running it consumes the source and DSP state.
pub struct Session {
    progress: Arc<SessionProgress>,
    source: Box<dyn IqSource>,
    jt9: std::path::PathBuf,
    slices: Vec<(SliceCapture, Jt9Backend)>,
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
        let progress = Arc::new(SessionProgress::new(slices));
        let slices = Self::build_slices(source.info(), slices, jt9)?;
        Ok(Self {
            progress,
            source,
            jt9: jt9.into(),
            slices,
        })
    }

    fn build_slices(
        info: SourceInfo,
        slices: &[Slice],
        jt9: &Path,
    ) -> Result<Vec<(SliceCapture, Jt9Backend)>> {
        validate_slices(slices, info.rate_hz, info.rf_center_hz)?;
        slices
            .iter()
            .map(|config| {
                let dial = info
                    .rf_center_hz
                    .checked_add(config.offset_hz)
                    .ok_or("dial frequency overflow")?;
                Ok((
                    SliceCapture {
                        id: config.name.clone(),
                        offset_hz: config.offset_hz,
                        mode: config.mode,
                        slice: UsbSlice::new(info.rate_hz, config.offset_hz)?,
                        framer: SlotFramer::with_mode(info.start_utc, config.mode)?,
                        last_slot: None,
                    },
                    Jt9Backend::with_mode(jt9, config.name.clone(), dial, config.mode)?,
                ))
            })
            .collect()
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
        mut diagnostic: impl FnMut(Diagnostic),
        mut observer: Option<&mut SpectrumObserver<'_>>,
    ) -> Result<SessionStats> {
        self.run_controlled(
            cancel,
            &mut consume,
            &mut diagnostic,
            &mut observer,
            None,
            |_| Ok(()),
        )
    }

    pub fn run_controlled(
        mut self,
        cancel: &Cancel,
        consume: &mut impl FnMut(Decode),
        diagnostic: &mut impl FnMut(Diagnostic),
        observer: &mut Option<&mut SpectrumObserver<'_>>,
        mut control: Option<&mut mpsc::Receiver<CentreRetune>>,
        mut retuned: impl FnMut(RetuneOutcome) -> Result<()>,
    ) -> Result<SessionStats> {
        if control.is_some() {
            self.source.set_interactive(true);
        }
        loop {
            let Some(request) = Self::run_epoch(
                &mut *self.source,
                self.slices,
                &self.progress,
                cancel,
                consume,
                diagnostic,
                observer,
                control.as_deref_mut(),
            )?
            else {
                return Ok(self.progress.snapshot());
            };
            if cancel.is_cancelled() {
                return Ok(self.progress.snapshot());
            }
            let info = self.source.info();
            validate_slices(&request.slices, info.rate_hz, request.center_hz)?;
            let outcome =
                RadioControl::set_rx_center(&mut *self.source, request.center_hz, cancel)?;
            if outcome.info.rf_center_hz != request.center_hz
                || outcome.info.rate_hz != info.rate_hz
            {
                return Err("receiver settings differ from retune request".into());
            }
            self.progress.register_slices(&request.slices);
            // A reconnect to an unacknowledged rtl_tcp centre provides spectrum
            // but not trustworthy absolute-frequency decode labels.
            self.slices = if outcome.provenance == CentreProvenance::Verified {
                Self::build_slices(outcome.info, &request.slices, &self.jt9)?
            } else {
                Vec::new()
            };
            retuned(outcome)?;
            if let Some(observer) = observer.as_mut() {
                observer(outcome.info, None);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn run_epoch(
        source: &mut dyn IqSource,
        slices: Vec<(SliceCapture, Jt9Backend)>,
        progress: &SessionProgress,
        cancel: &Cancel,
        consume: &mut impl FnMut(Decode),
        diagnostic: &mut impl FnMut(Diagnostic),
        observer: &mut Option<&mut SpectrumObserver<'_>>,
        control: Option<&mut mpsc::Receiver<CentreRetune>>,
    ) -> Result<Option<CentreRetune>> {
        let (tx, rx) = mpsc::sync_channel(32);
        let live = source.is_live();
        let (mut slices, decoders): (Vec<_>, Vec<_>) = slices.into_iter().unzip();
        let identities: Vec<_> = slices
            .iter()
            .map(|slice| (slice.id.clone(), slice.mode))
            .collect();
        let queues: Vec<_> = (0..slices.len())
            .map(|_| (Mutex::new(Pending::default()), Condvar::new()))
            .collect();
        thread::scope(|scope| {
            let queues = &queues;
            let capture_tx = tx.clone();
            let capture = scope.spawn(move || -> Result<Option<CentreRetune>> {
                let result = (|| -> Result<Option<CentreRetune>> {
                    let mut spectrum = observer
                        .as_ref()
                        .map(|_| Spectrum::new(source.info().rate_hz));
                    let mut reanchor = false;
                    let mut segment_first = 0;
                    while !cancel.is_cancelled() {
                        if let Some(request) = control.as_ref().and_then(|rx| rx.try_recv().ok()) {
                            // Discard queued and partial slots; already-running workers
                            // finish under their old labels before the new centre is published.
                            for (slice, queue) in slices.iter().zip(queues) {
                                let mut state = queue.0.lock().unwrap();
                                *progress
                                    .slots_dropped_by_slice
                                    .lock()
                                    .unwrap()
                                    .get_mut(&slice.id)
                                    .unwrap() += state.slots.len() as u64;
                                state.slots.clear();
                            }
                            return Ok(Some(request));
                        }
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
                                for (slice, queue) in slices.iter_mut().zip(queues) {
                                    let slots = slice.push(&block)?;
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
                                let slots = slice.framer.push(audio)?;
                                slice.enqueue(slots, queue, live, cancel, progress, &capture_tx);
                            }
                        }
                    }
                    if live && !cancel.is_cancelled() {
                        return Err("live IQ source disconnected".into());
                    }
                    Ok(None)
                })();
                for queue in queues {
                    let mut state = queue.0.lock().unwrap();
                    state.closed = true;
                    queue.1.notify_all();
                }
                result
            });
            let workers: Vec<_> = decoders
                .into_iter()
                .zip(queues)
                .zip(identities)
                .map(|((mut decoder, queue), (slice, mode))| {
                    let tx = tx.clone();
                    scope.spawn(move || -> Result<()> {
                        let result = (|| {
                            loop {
                                let slot = {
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
                                let utc = slot.utc;
                                let records = match decoder.decode_slot(slot, cancel) {
                                    Ok(records) => records,
                                    Err(_) if cancel.is_cancelled() => break,
                                    Err(error) => {
                                        *progress.slots_failed_by_slice.lock().unwrap().get_mut(&slice).unwrap() += 1;
                                        if !live {
                                            return Err(format!("slice {slice} ({mode}): decoder failed for replay slot {utc}: {error}").into());
                                        }
                                        tx.send(Event::Diagnostic(Diagnostic::DecoderFailed {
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
                                progress.slots_decoded.fetch_add(1, Relaxed);
                                for mut record in records {
                                    if live {
                                        record.provenance = crate::decoder::Provenance::Live;
                                    }
                                    tx.send(Event::Decode(record))?;
                                }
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
            for event in rx {
                match event {
                    Event::Decode(record) => consume(record),
                    Event::Diagnostic(message) => diagnostic(message),
                }
            }
            for worker in workers {
                worker.join().map_err(|_| "decoder worker panicked")??;
            }
            capture.join().map_err(|_| "capture worker panicked")?
        })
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
    fn band_retune_drains_old_work_and_replaces_slice_and_sample_epoch() {
        use crate::radio::{CentreProvenance, RetuneOutcome};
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
            tx: mpsc::Sender<CentreRetune>,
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
            fn read_block(&mut self, cancel: &Cancel) -> Result<Option<IqBlock>> {
                let (first, seconds, freq, amplitude) = match (self.info.rf_center_hz, self.step) {
                    (OLD, 0) => (0, 16, 700, 0.2),
                    (OLD, 1) => {
                        let end = Instant::now() + Duration::from_secs(10);
                        while !self.dir.join("started").exists() {
                            assert!(Instant::now() < end);
                            thread::sleep(Duration::from_millis(5));
                        }
                        (16, 15, 700, 0.2)
                    }
                    (OLD, 2) => {
                        self.tx.send(CentreRetune {
                            center_hz: NEW,
                            slices: vec![Slice {
                                name: "new".into(),
                                mode: Mode::Ft8,
                                offset_hz: 2_000,
                                decoder: "jt9".into(),
                            }],
                        })?;
                        (31, 15, 700, 0.2)
                    }
                    (NEW, 0) => (0, 16, 3_200, 0.5),
                    (NEW, _) => {
                        let end = Instant::now() + Duration::from_secs(10);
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
        fs::write(
            &decoder,
            r#"#!/bin/sh
for wav do :; done
dest="$(dirname "$0")/$wav"
cp "$wav" "$dest"
if test "$wav" = 261204_120000.wav; then
  touch "$(dirname "$0")/started"
  while test ! -e "$(dirname "$0")/release"; do sleep .05; done
fi
utc=$(printf '%s' "$wav" | cut -c8-13)
printf '%s -12 -0.2 1200 ~  CQ K1ABC FN42\n<DecodeFinished> 0 1 0\n' "$utc"
"#,
        )
        .unwrap();
        fs::set_permissions(&decoder, fs::Permissions::from_mode(0o700)).unwrap();
        let (tx, mut rx) = mpsc::channel();
        let calls = Arc::new(Mutex::new(Vec::new()));
        let source = TaggedSource {
            info: SourceInfo {
                rate_hz: RATE,
                rf_center_hz: OLD,
                start_utc: datetime!(2026-12-04 12:00 UTC),
            },
            step: 0,
            tx,
            calls: calls.clone(),
            dir: dir.path().into(),
        };
        let session = Session::new(Box::new(source), "old".into(), 0, &decoder).unwrap();
        let cancel = Cancel::new();
        let selected = Cell::new(OLD);
        let progress = session.progress();
        let release = dir.path().join("release");
        let gate = thread::spawn(move || {
            let end = Instant::now() + Duration::from_secs(15);
            while progress.snapshot().slots_dropped < 2 && Instant::now() < end {
                thread::sleep(Duration::from_millis(5));
            }
            fs::write(release, []).unwrap();
        });
        let mut records = Vec::new();
        let stats = session
            .run_controlled(
                &cancel,
                &mut |record| {
                    assert_eq!(
                        record.dial_hz,
                        if selected.get() == OLD {
                            OLD
                        } else {
                            NEW + 2_000
                        }
                    );
                    if selected.get() == NEW {
                        cancel.cancel();
                    }
                    records.push(record);
                },
                &mut |_| {},
                &mut None,
                Some(&mut rx),
                |outcome| {
                    assert_eq!(outcome.info.rf_center_hz, NEW);
                    selected.set(NEW);
                    Ok(())
                },
            )
            .unwrap();
        gate.join().unwrap();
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
        session.slices[1].1.set_timeout(Duration::from_secs(1));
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
            assert_eq!(state.slots[0].utc, start + time::Duration::seconds(15));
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
