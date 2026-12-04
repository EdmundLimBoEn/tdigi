use crate::{
    Cancel, Decode, Result,
    decoder::Jt9Backend,
    slice::UsbSlice,
    slot::{Slot, SlotFramer},
    source::{GapKind, IqSource, ReadOutcome, SourceInfo},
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

/// Receives an FFT row, or None on an IQ discontinuity.
pub type SpectrumObserver<'a> = dyn FnMut(SourceInfo, Option<[u8; BINS]>) + Send + 'a;

/// A single-use decoding session. Running it consumes the source and DSP state.
pub struct Session {
    progress: Arc<SessionProgress>,
    source: Box<dyn IqSource>,
    offset_hz: i64,
    slice: UsbSlice,
    framer: SlotFramer,
    decoder: Jt9Backend,
}

impl Session {
    pub fn new(
        source: Box<dyn IqSource>,
        slice_name: String,
        offset_hz: i64,
        jt9: &Path,
    ) -> Result<Self> {
        let info = source.info();
        let dial = info
            .rf_center_hz
            .checked_add(offset_hz)
            .ok_or("dial frequency overflow")?;
        Ok(Self {
            progress: Arc::default(),
            offset_hz,
            slice: UsbSlice::new(info.rate_hz, offset_hz)?,
            framer: SlotFramer::new(info.start_utc)?,
            decoder: Jt9Backend::new(jt9, slice_name, dial)?,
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
        let queue = (Mutex::new(Pending::default()), Condvar::new());
        let (tx, rx) = mpsc::sync_channel(32);
        let live = self.source.is_live();
        let Self {
            progress,
            mut source,
            offset_hz,
            mut slice,
            mut framer,
            mut decoder,
        } = self;
        thread::scope(|scope| {
            let queue = &queue;
            let progress = &*progress;
            let capture_tx = tx.clone();
            let capture = scope.spawn(move || -> Result<()> {
                let result = (|| -> Result<()> {
                    let mut last_slot = None;
                    let mut enqueue = |slots: Vec<Slot>| -> Result<()> {
                        for slot in slots {
                            // A fresh receipt-time anchor can overlap a completed UTC slot.
                            if last_slot.is_some_and(|utc| slot.utc <= utc) {
                                continue;
                            }
                            last_slot = Some(slot.utc);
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
                            if state.slots.len() == 2 {
                                let dropped = state.slots.pop_front().unwrap();
                                progress.slots_dropped.fetch_add(1, Relaxed);
                                capture_tx.send(Event::Diagnostic(Diagnostic::DroppedSlot(
                                    dropped.utc,
                                )))?;
                            }
                            progress.clipped_samples.fetch_add(slot.clipped, Relaxed);
                            state.slots.push_back(slot);
                            queue.1.notify_all();
                        }
                        Ok(())
                    };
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
                                    slice = UsbSlice::new(info.rate_hz, offset_hz)?;
                                    framer = SlotFramer::new(info.start_utc)?;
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
                                if let Some(audio) = slice.push(block)? {
                                    enqueue(framer.push(audio)?)?;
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
                    if !cancel.is_cancelled()
                        && !reanchor
                        && let Some(audio) = slice.finish()?
                    {
                        enqueue(framer.push(audio)?)?;
                    }
                    if live && !cancel.is_cancelled() {
                        return Err("live IQ source disconnected".into());
                    }
                    Ok(())
                })();
                let mut state = queue.0.lock().unwrap();
                state.closed = true;
                queue.1.notify_all();
                result
            });
            let worker = scope.spawn(move || -> Result<()> {
                let result = (|| {
                    loop {
                        let slot = {
                            let mut state = queue.0.lock().unwrap();
                            while state.slots.is_empty() && !state.closed && !cancel.is_cancelled()
                            {
                                state = queue
                                    .1
                                    .wait_timeout(state, std::time::Duration::from_millis(100))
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
            });
            for event in rx {
                match event {
                    Event::Decode(record) => consume(record),
                    Event::Diagnostic(message) => diagnostic(message),
                }
            }
            worker.join().map_err(|_| "decoder worker panicked")??;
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
        let dir = tempfile::tempdir().unwrap();
        let decoder = dir.path().join("jt9");
        // Capture the WAVs handed to the decoder; detect a second submission of a UTC.
        fs::write(
            &decoder,
            r#"#!/bin/sh
for wav do :; done
dest="$(dirname "$0")/$wav"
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
        let stats = Session::new(Box::new(source), "rx".into(), 0, &decoder)
            .unwrap()
            .run(&Cancel::new(), |_| {})
            .unwrap();
        assert_eq!(stats.captured_samples, (22 + 16 + 30) * u64::from(rate));
        assert_eq!(stats.dropped_samples, 26);
        assert_eq!(stats.overflows, 1);
        assert_eq!(stats.unknown_gaps, 1);
        assert_eq!(stats.slots_decoded, 3);
        assert!(dir.path().join("261204_120000.wav").is_file());
        assert!(!dir.path().join("261204_120015.wav").exists());
        assert!(dir.path().join("261204_120045.wav").is_file());
        let mut clean = hound::WavReader::open(dir.path().join("261204_120030.wav")).unwrap();
        assert_eq!(clean.duration(), crate::slot::FRAMES_PER_SLOT as u32);
        assert!(clean.samples::<i16>().all(|sample| sample.unwrap() == 0));
    }
}
