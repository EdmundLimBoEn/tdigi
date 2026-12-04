use crate::{
    Cancel, Decode, Result,
    decoder::Jt9Backend,
    slice::UsbSlice,
    slot::{Slot, SlotFramer},
    source::IqSource,
};
use std::{
    collections::VecDeque,
    path::Path,
    sync::{Condvar, Mutex, mpsc},
    thread,
};

#[derive(Debug, Default)]
pub struct SessionStats {
    pub slots_decoded: u64,
    pub slots_dropped: u64,
    pub clipped_samples: u64,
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

/// A single-use decoding session. Running it consumes the source and DSP state.
pub struct Session {
    source: Box<dyn IqSource>,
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
            slice: UsbSlice::new(info.rate_hz, offset_hz)?,
            framer: SlotFramer::new(info.start_utc)?,
            decoder: Jt9Backend::new(jt9, slice_name, dial)?,
            source,
        })
    }

    pub fn run(self, cancel: &Cancel, consume: impl FnMut(Decode)) -> Result<SessionStats> {
        self.run_with_diagnostics(cancel, consume, |_| {})
    }

    pub fn run_with_diagnostics(
        self,
        cancel: &Cancel,
        mut consume: impl FnMut(Decode),
        mut diagnostic: impl FnMut(Diagnostic),
    ) -> Result<SessionStats> {
        let queue = (Mutex::new(Pending::default()), Condvar::new());
        let (tx, rx) = mpsc::sync_channel(32);
        let live = self.source.is_live();
        let Self {
            mut source,
            mut slice,
            mut framer,
            mut decoder,
        } = self;
        thread::scope(|scope| {
            let queue = &queue;
            let capture_tx = tx.clone();
            let capture = scope.spawn(move || -> Result<SessionStats> {
                let mut stats = SessionStats::default();
                let result = (|| -> Result<()> {
                    let mut enqueue = |slots: Vec<Slot>| -> Result<()> {
                        for slot in slots {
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
                                stats.slots_dropped += 1;
                                capture_tx.send(Event::Diagnostic(Diagnostic::DroppedSlot(
                                    dropped.utc,
                                )))?;
                            }
                            stats.clipped_samples += slot.clipped;
                            state.slots.push_back(slot);
                            queue.1.notify_all();
                        }
                        Ok(())
                    };
                    while !cancel.is_cancelled() {
                        match source.read_block(cancel)? {
                            Some(block) => {
                                if let Some(audio) = slice.push(block)? {
                                    enqueue(framer.push(audio)?)?;
                                }
                            }
                            None => break,
                        }
                    }
                    if !cancel.is_cancelled()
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
                result.map(|_| stats)
            });
            let worker = scope.spawn(move || -> Result<u64> {
                let result = (|| {
                    let mut count = 0;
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
                        count += 1;
                        for mut record in records {
                            if live {
                                record.provenance = crate::decoder::Provenance::Live;
                            }
                            tx.send(Event::Decode(record))?;
                        }
                    }
                    Ok(count)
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
            let decoded = worker.join().map_err(|_| "decoder worker panicked")?;
            let mut stats = capture.join().map_err(|_| "capture worker panicked")??;
            stats.slots_decoded = decoded?;
            Ok(stats)
        })
    }
}
