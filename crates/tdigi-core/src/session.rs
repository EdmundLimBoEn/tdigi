use crate::{
    Cancel, Decode, Result,
    config::{Slice, validate_slices},
    decoder::{Jt9Backend, Mode},
    slice::UsbSlice,
    slot::{Slot, SlotFramer},
    source::{GapKind, IqBlock, IqSource, ReadOutcome, SourceInfo},
    spectrum::{BINS, Spectrum},
};
use std::{
    collections::VecDeque,
    path::Path,
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicU64, Ordering::Relaxed},
        mpsc,
    },
    thread,
};

#[derive(Debug, Default, Clone, Copy)]
pub struct SessionStats {
    pub captured_samples: u64,
    /// Measured loss only. An overflow with unknown length never adds samples.
    pub dropped_samples: u64,
    pub overflows: u64,
    pub unknown_gaps: u64,
    pub slots_decoded: u64,
    pub slots_dropped: u64,
    pub clipped_samples: u64,
}

#[derive(Debug, Default)]
pub struct SessionProgress {
    captured_samples: AtomicU64,
    dropped_samples: AtomicU64,
    overflows: AtomicU64,
    unknown_gaps: AtomicU64,
    slots_decoded: AtomicU64,
    slots_dropped: AtomicU64,
    clipped_samples: AtomicU64,
}

impl SessionProgress {
    pub fn snapshot(&self) -> SessionStats {
        SessionStats {
            captured_samples: self.captured_samples.load(Relaxed),
            dropped_samples: self.dropped_samples.load(Relaxed),
            overflows: self.overflows.load(Relaxed),
            unknown_gaps: self.unknown_gaps.load(Relaxed),
            slots_decoded: self.slots_decoded.load(Relaxed),
            slots_dropped: self.slots_dropped.load(Relaxed),
            clipped_samples: self.clipped_samples.load(Relaxed),
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub enum Diagnostic {
    DroppedSlot(time::OffsetDateTime),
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
    ) -> Result<()> {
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
            if state.slots.len() == 2 {
                let dropped = state.slots.pop_front().unwrap();
                progress.slots_dropped.fetch_add(1, Relaxed);
                tx.send(Event::Diagnostic(Diagnostic::DroppedSlot(dropped.utc)))?;
            }
            progress.clipped_samples.fetch_add(slot.clipped, Relaxed);
            state.slots.push_back(slot);
            queue.1.notify_all();
        }
        Ok(())
    }
}

/// Receives an FFT row, or None on an IQ discontinuity.
pub type SpectrumObserver<'a> = dyn FnMut(SourceInfo, Option<[u8; BINS]>) + Send + 'a;

/// A single-use decoding session. Running it consumes the source and DSP state.
pub struct Session {
    progress: Arc<SessionProgress>,
    source: Box<dyn IqSource>,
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
        let info = source.info();
        validate_slices(slices, info.rate_hz, info.rf_center_hz)?;
        let slices = slices
            .iter()
            .map(|config| {
                let dial = info
                    .rf_center_hz
                    .checked_add(config.offset_hz)
                    .ok_or("dial frequency overflow")?;
                Ok((
                    SliceCapture {
                        offset_hz: config.offset_hz,
                        mode: config.mode,
                        slice: UsbSlice::new(info.rate_hz, config.offset_hz)?,
                        framer: SlotFramer::with_mode(info.start_utc, config.mode)?,
                        last_slot: None,
                    },
                    Jt9Backend::with_mode(jt9, config.name.clone(), dial, config.mode)?,
                ))
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(Self {
            progress: Arc::default(),
            slices,
            source,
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
        mut diagnostic: impl FnMut(Diagnostic),
        mut observer: Option<&mut SpectrumObserver<'_>>,
    ) -> Result<SessionStats> {
        let (tx, rx) = mpsc::sync_channel(32);
        let live = self.source.is_live();
        let Self {
            progress,
            mut source,
            slices,
        } = self;
        let (mut slices, decoders): (Vec<_>, Vec<_>) = slices.into_iter().unzip();
        let queues: Vec<_> = (0..slices.len())
            .map(|_| (Mutex::new(Pending::default()), Condvar::new()))
            .collect();
        thread::scope(|scope| {
            let queues = &queues;
            let progress = &*progress;
            let capture_tx = tx.clone();
            let capture = scope.spawn(move || -> Result<()> {
                let result = (|| -> Result<()> {
                    let mut spectrum = observer
                        .as_ref()
                        .map(|_| Spectrum::new(source.info().rate_hz));
                    let mut reanchor = false;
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
                                    let slots = slice.push(&block)?;
                                    slice.enqueue(
                                        slots,
                                        queue,
                                        live,
                                        cancel,
                                        progress,
                                        &capture_tx,
                                    )?;
                                }
                            }
                            ReadOutcome::Gap {
                                kind,
                                missing_samples,
                            } => {
                                reanchor = true;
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
                                let slots = slice.framer.push(audio)?;
                                slice.enqueue(slots, queue, live, cancel, progress, &capture_tx)?;
                            }
                        }
                    }
                    if live && !cancel.is_cancelled() {
                        return Err("live IQ source disconnected".into());
                    }
                    Ok(())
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
                .map(|(mut decoder, queue)| {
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
                                let records = match decoder.decode_slot(slot, cancel) {
                                    Ok(records) => records,
                                    Err(_) if cancel.is_cancelled() => break,
                                    Err(error) => return Err(error),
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
            capture.join().map_err(|_| "capture worker panicked")??;
            Ok(progress.snapshot())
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
                    let Diagnostic::DroppedSlot(utc) = event;
                    dropped.push(utc);
                },
            )
            .unwrap_err();
        assert!(error.to_string().contains("disconnected"), "{error}");
        let stats = progress.snapshot();
        assert_eq!(stats.captured_samples, 61 * 12_000);
        assert!(stats.slots_dropped >= 4, "{stats:?}");
        assert_eq!(stats.slots_dropped + stats.slots_decoded, 12);
        assert_eq!(dropped.len() as u64, stats.slots_dropped);
        for second in ["00", "15", "30", "45"] {
            assert!(dir.path().join(format!("261204_1200{second}.wav")).exists());
        }
    }
}
