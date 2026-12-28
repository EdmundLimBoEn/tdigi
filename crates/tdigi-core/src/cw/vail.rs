use super::{AUDIO_RATE_HZ, AudioBlock, CwEvent, Duration, OffsetDateTime, Result, table};
use std::{ffi::c_void, ptr::NonNull, sync::Mutex};

const FRAME_US: i64 = 10_625;
const DELAY: i32 = 6;

#[derive(Default, Clone, Copy)]
#[repr(C)]
struct Letter {
    frame: i32,
    hz: i32,
    wpm: i32,
    confidence: f32,
    ch: u8,
    space: u8,
}

unsafe extern "C" {
    fn tdigi_vail_new() -> *mut c_void;
    fn tdigi_vail_free(rx: *mut c_void);
    fn tdigi_vail_hop(rx: *const c_void) -> i32;
    fn tdigi_vail_feed(rx: *mut c_void, mono: *const f32);
    fn tdigi_vail_flush(rx: *mut c_void);
    fn tdigi_vail_read(rx: *const c_void, after: i32, out: *mut Letter, cap: i32) -> i32;
}

pub(crate) struct Vail {
    rx: NonNull<c_void>,
    anchor: OffsetDateTime,
    next: u64,
    pending: Vec<f32>,
    last: i32,
}

impl Drop for Vail {
    fn drop(&mut self) {
        // SAFETY: this non-Clone, thread-local owner frees the handle exactly once.
        unsafe { tdigi_vail_free(self.rx.as_ptr()) }
    }
}

impl Vail {
    pub(crate) fn new(anchor: OffsetDateTime) -> Result<Self> {
        // API_New initializes shared lookup tables on the first successful call.
        static INIT: Mutex<()> = Mutex::new(());
        let _guard = INIT.lock().unwrap();
        // SAFETY: creation is serialized. Once initialized, tables are read-only.
        let rx = NonNull::new(unsafe { tdigi_vail_new() }).ok_or("Vail allocation failed")?;
        Ok(Self {
            rx,
            anchor,
            next: 0,
            pending: Vec::with_capacity(128),
            last: 0,
        })
    }

    fn hop(&self) -> usize {
        // SAFETY: the handle remains live for the borrow.
        let hop = unsafe { tdigi_vail_hop(self.rx.as_ptr()) };
        assert!(matches!(hop, 127 | 128));
        hop as usize
    }

    pub(crate) fn push(&mut self, audio: AudioBlock) -> Result<Vec<CwEvent>> {
        if audio.rate_hz != AUDIO_RATE_HZ
            || audio.first_index != self.next
            || audio.mono.iter().any(|x| !x.is_finite())
        {
            return Err("Vail requires contiguous finite 12 kHz audio".into());
        }
        self.next = self
            .next
            .checked_add(audio.mono.len() as u64)
            .ok_or("CW timeline overflow")?;
        let mut input = audio.mono.as_slice();
        let mut events = Vec::new();
        while !input.is_empty() {
            let hop = self.hop();
            let n = input.len().min(hop - self.pending.len());
            self.pending.extend_from_slice(&input[..n]);
            input = &input[n..];
            if self.pending.len() == hop {
                self.feed(&mut events);
            }
        }
        Ok(events)
    }

    fn feed(&mut self, events: &mut Vec<CwEvent>) {
        assert_eq!(self.pending.len(), self.hop());
        // SAFETY: exclusive handle and exactly one hop, consumed synchronously.
        unsafe { tdigi_vail_feed(self.rx.as_ptr(), self.pending.as_ptr()) };
        self.pending.clear();
        self.collect(events);
    }

    pub(crate) fn finish_replay(&mut self, events: &mut Vec<CwEvent>) {
        if !self.pending.is_empty() {
            self.pending.resize(self.hop(), 0.);
            self.feed(events);
        }
        for _ in 0..DELAY {
            self.pending.resize(self.hop(), 0.);
            self.feed(events);
        }
        // SAFETY: exclusive access after draining the front-end delay.
        unsafe { tdigi_vail_flush(self.rx.as_ptr()) };
        self.collect(events);
    }

    fn collect(&mut self, events: &mut Vec<CwEvent>) {
        let mut letters = [Letter::default(); 500];
        // SAFETY: receiver.c writes at most cap repr(C) records, retaining no pointer.
        let n = unsafe {
            tdigi_vail_read(
                self.rx.as_ptr(),
                self.last,
                letters.as_mut_ptr(),
                letters.len() as i32,
            )
        };
        for l in &letters[..n as usize] {
            // TDIGI records are append-only. Never replay revised channel history.
            if l.frame <= self.last || l.wpm <= 0 || !l.ch.is_ascii_graphic() {
                continue;
            }
            let text = char::from(l.ch).to_string();
            let units = table::TABLE
                .iter()
                .find(|(_, s)| *s == text)
                .map_or(1, |(code, _)| {
                    code.bytes()
                        .map(|x| if x == b'-' { 4 } else { 2 })
                        .sum::<i64>()
                        - 1
                });
            let end = i64::from(l.frame - DELAY).max(0) * FRAME_US;
            let start = (end - units * 1_200_000 / i64::from(l.wpm)).max(0);
            let event = CwEvent {
                utc: self.anchor + Duration::microseconds(end),
                mark_start_utc: self.anchor + Duration::microseconds(start),
                wpm: l.wpm as f32,
                tone_hz: l.hz as f32,
                confidence: (1. - (-l.confidence).exp()).clamp(0., 1.),
                text,
            };
            if l.space != 0 && self.last > 0 {
                events.push(CwEvent {
                    text: " ".into(),
                    ..event.clone()
                });
            }
            events.push(event);
            self.last = l.frame;
        }
    }
}

#[cfg(test)]
#[test]
fn fractional_hops_and_rejected_blocks_preserve_stream_position() {
    let mut rx = Vail::new(OffsetDateTime::UNIX_EPOCH).unwrap();
    let block = |first_index, n| AudioBlock {
        first_index,
        rate_hz: AUDIO_RATE_HZ,
        mono: vec![0.; n],
    };
    assert!(rx.push(block(0, 126)).unwrap().is_empty());
    assert_eq!(rx.pending.len(), 126);
    assert!(rx.push(block(127, 1)).is_err());
    let mut bad = block(126, 1);
    bad.mono[0] = f32::NAN;
    assert!(rx.push(bad).is_err());
    assert!(rx.push(block(126, 1)).unwrap().is_empty());
    assert!(rx.pending.is_empty());
    assert_eq!(rx.hop(), 128);
    assert!(rx.push(block(127, 128)).unwrap().is_empty());
    assert!(rx.pending.is_empty());
    assert_eq!(rx.hop(), 127);
}
