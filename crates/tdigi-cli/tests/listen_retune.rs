#[allow(dead_code)]
mod support;

use num_complex::Complex32;
use std::{
    f64::consts::TAU,
    fs,
    sync::{
        Arc, OnceLock,
        atomic::{AtomicUsize, Ordering},
    },
    thread,
    time::{Duration, Instant},
};
use support::{CENTER, FT4_OFFSET, OFFSET, RATE, START};
use tdigi_core::{
    Cancel, Result, Session,
    config::Slice,
    decoder::{Mode, Provenance},
    listen::{ListenMode, NullSink, VfoPlan},
    radio::{CentreProvenance, RetuneOutcome, TuningCapability, TuningRange},
    session::{
        Monitor, MonitorControl, ReceiveRecord, SessionEvent, SessionProgress, SlicePhase, VfoState,
    },
    source::{IqBlock, IqSource, SourceInfo},
    spectrum::ScopeView,
};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

const CENTRES: [i64; 5] = [CENTER, 14_150_000, 14_183_000, 14_400_000, CENTER];
const REQUEST_DIALS: [i64; 4] = [14_170_000, 14_270_000, 14_400_000, 14_074_000];
const EXPECTED_DIGITAL: [usize; 5] = [4, 4, 2, 0, 4];
const PREFIX: usize = RATE as usize / 4;
const CW_OFFSET: i64 = 40_000;
const CW_TEXT: &str = "CQ TEST 123";
/// Half of the session's eight-block continuous audio queue.
const MAX_PENDING_AUDIO: u64 = 4;

fn add_cw(fixture: &mut [Complex32]) {
    const DIT: usize = RATE as usize * 60 / 1000;
    let mut position = RATE as usize / 2;
    let patterns = [
        ("-.-.", 3),
        ("--.-", 7),
        ("-", 3),
        (".", 3),
        ("...", 3),
        ("-", 7),
        (".----", 3),
        ("..---", 3),
        ("...--", 7),
    ];
    for (pattern, gap) in patterns {
        for (index, mark) in pattern.chars().enumerate() {
            if index > 0 {
                position += DIT;
            }
            let duration = DIT * if mark == '-' { 3 } else { 1 };
            for (n, sample) in fixture.iter_mut().enumerate().skip(position).take(duration) {
                let phase = TAU * (n as i64 * (CW_OFFSET + 700)).rem_euclid(i64::from(RATE)) as f64
                    / f64::from(RATE);
                *sample += Complex32::new(phase.cos() as f32, phase.sin() as f32) * 0.35;
            }
            position += duration;
        }
        position += DIT * gap;
    }
    assert!(position < fixture.len());
}

struct FakeRadio {
    info: SourceInfo,
    base: OffsetDateTime,
    fixture: Arc<Vec<Complex32>>,
    stage: usize,
    index: usize,
    oscillator: Vec<Complex32>,
    control: MonitorControl,
    requested_only: bool,
    decoded: Arc<AtomicUsize>,
    gate: bool,
    retunes: Arc<AtomicUsize>,
    progress: Arc<OnceLock<Arc<SessionProgress>>>,
}

impl FakeRadio {
    fn new(
        fixture: Arc<Vec<Complex32>>,
        requested_only: bool,
        control: MonitorControl,
        decoded: Arc<AtomicUsize>,
        retunes: Arc<AtomicUsize>,
        progress: Arc<OnceLock<Arc<SessionProgress>>>,
    ) -> Self {
        let base = OffsetDateTime::parse(START, &Rfc3339).unwrap();
        let mut radio = Self {
            info: SourceInfo {
                start_utc: base,
                rf_center_hz: CENTER,
                rate_hz: RATE,
            },
            base,
            fixture,
            stage: 0,
            index: 0,
            oscillator: Vec::new(),
            control,
            requested_only,
            decoded,
            gate: false,
            retunes,
            progress,
        };
        radio.shift();
        radio
    }

    fn shift(&mut self) {
        // Re-derive the RF-to-IQ offset from absolute Hz. For the both-paused
        // stage deliberately put the complete fixture at the original *IQ*
        // offsets as decoys (these are now different absolute RF stations).
        let offset = if self.stage == 3 {
            0
        } else {
            CENTER - self.info.rf_center_hz
        };
        self.oscillator = (0..i64::from(RATE))
            .map(|n| {
                let phase = TAU * (n * offset).rem_euclid(i64::from(RATE)) as f64 / f64::from(RATE);
                Complex32::new(phase.cos() as f32, phase.sin() as f32)
            })
            .collect();
    }

    fn stages(&self) -> usize {
        if self.requested_only {
            2
        } else {
            CENTRES.len()
        }
    }

    fn prefix(&self) -> usize {
        if self.stage == 0 { 0 } else { PREFIX }
    }

    fn wait_prior_records(&mut self, cancel: &Cancel) -> Result<()> {
        if !self.gate {
            return Ok(());
        }
        self.gate = false;
        // Only wait AFTER retune has already invalidated the old epoch. This
        // keeps the fast fake from overflowing jt9's live slot queues while
        // allowing an old worker to deliver a finished slot after the fence.
        let expected: usize = EXPECTED_DIGITAL[..self.stage].iter().sum();
        self.wait_count(expected, cancel)
    }

    /// A live session never waits for a decoder: when a continuous (CW) decoder
    /// falls eight blocks behind it drops the oldest audio. Real radios are paced
    /// by the clock, but this fake runs far faster than real time, so on a loaded
    /// machine it would drop CW audio and garble the text. Hold each block back
    /// until the decoder has caught up, as the clock would.
    fn wait_continuous_decoders(&self, cancel: &Cancel) -> Result<()> {
        let Some(progress) = self.progress.get() else {
            return Ok(());
        };
        let deadline = Instant::now() + Duration::from_secs(60);
        while progress.audio_blocks_pending() > MAX_PENDING_AUDIO && !cancel.is_cancelled() {
            if Instant::now() >= deadline {
                return Err("continuous decoder did not catch up".into());
            }
            thread::yield_now();
        }
        Ok(())
    }

    fn wait_count(&self, expected: usize, cancel: &Cancel) -> Result<()> {
        let deadline = Instant::now() + Duration::from_secs(60);
        while self.decoded.load(Ordering::Relaxed) < expected && !cancel.is_cancelled() {
            if Instant::now() >= deadline {
                return Err(format!(
                    "prior epoch decodes did not finish ({} / {expected})",
                    self.decoded.load(Ordering::Relaxed)
                )
                .into());
            }
            thread::sleep(Duration::from_millis(10));
        }
        Ok(())
    }
}

impl IqSource for FakeRadio {
    fn info(&self) -> SourceInfo {
        self.info
    }
    fn is_live(&self) -> bool {
        true
    }
    fn tuning_capability(&self) -> TuningCapability {
        let centre = CENTRES[(self.stage + 1).min(CENTRES.len() - 1)];
        let ranges = vec![TuningRange {
            minimum_hz: centre,
            maximum_hz: centre,
            step_hz: 0,
        }];
        if self.requested_only {
            TuningCapability::RequestedOnly(ranges)
        } else {
            TuningCapability::Verified(ranges)
        }
    }
    fn centre_provenance(&self) -> CentreProvenance {
        if self.requested_only {
            CentreProvenance::Requested
        } else {
            CentreProvenance::Verified
        }
    }
    fn set_rx_center(&mut self, hz: i64, _cancel: &Cancel) -> Result<RetuneOutcome> {
        assert_eq!(hz, CENTRES[self.stage + 1]);
        self.stage += 1;
        self.retunes.fetch_add(1, Ordering::Relaxed);
        self.index = 0;
        self.info.rf_center_hz = hz;
        // Land 250 ms before the next full UTC slot boundary. The first
        // retained block is index zero, and the prior partial slot is lost.
        self.info.start_utc = self.base + time::Duration::seconds(30 * self.stage as i64)
            - time::Duration::milliseconds(250);
        self.shift();
        self.gate = true;
        Ok(RetuneOutcome {
            info: self.info,
            provenance: self.centre_provenance(),
            discarded_samples: u64::from(RATE),
        })
    }
    fn read_block(&mut self, cancel: &Cancel) -> Result<Option<IqBlock>> {
        self.wait_prior_records(cancel)?;
        self.wait_continuous_decoders(cancel)?;
        if cancel.is_cancelled() {
            return Ok(None);
        }
        let prefix = self.prefix();
        // Keep >250 ms of a partial next slot at every old centre. There is
        // enough DSP tail to complete the true slots, but not the next one.
        let end = prefix + self.fixture.len() + PREFIX;
        if self.index == end {
            // Live EOF means transport failure. Wait for all expected real
            // slots and model the operator stopping instead.
            let expected = if self.requested_only {
                EXPECTED_DIGITAL[0]
            } else {
                EXPECTED_DIGITAL.iter().sum()
            };
            self.wait_count(expected, cancel)?;
            cancel.cancel();
            return Ok(None);
        }
        let count = 1920.min(end - self.index);
        let samples = (self.index..self.index + count)
            .map(|n| {
                if n < prefix {
                    return Complex32::default();
                }
                let j = (n - prefix) % self.fixture.len();
                self.fixture[j] * self.oscillator[j % RATE as usize]
            })
            .collect();
        let first_index = self.index as u64;
        self.index += count;
        if self.index == end && self.stage + 1 < self.stages() {
            // Actual capture owner applies this mailbox request before reading
            // another block. The VFO plan itself forces an off-edge change.
            self.control.listen(
                self.stage as u64 + 2,
                true,
                VfoPlan::new(REQUEST_DIALS[self.stage], ListenMode::Usb),
            );
        }
        Ok(Some(IqBlock {
            first_index,
            samples,
        }))
    }
}

fn exercise(fixture: Arc<Vec<Complex32>>, requested_only: bool) {
    let retunes = Arc::new(AtomicUsize::new(0));
    let decoded = Arc::new(AtomicUsize::new(0));
    let progress = Arc::new(OnceLock::new());
    let control = MonitorControl::default();
    let source = FakeRadio::new(
        fixture,
        requested_only,
        control.clone(),
        Arc::clone(&decoded),
        Arc::clone(&retunes),
        Arc::clone(&progress),
    );
    let state = VfoState::initial(&source, 17, CENTER + OFFSET);
    let monitor = Monitor {
        control: control.clone(),
        state,
        view: ScopeView::full(CENTER, RATE),
        sink: Box::new(|| Ok(Box::new(NullSink::new(48_000)))),
        offline_drain: false,
        observer: Box::new(|_, _, _, _, _| {}),
    };
    control.listen(1, true, VfoPlan::new(CENTER + OFFSET, ListenMode::Usb));
    let plan = [
        Slice {
            name: "ft8".into(),
            offset_hz: OFFSET,
            mode: Mode::Ft8,
            decoder: "jt9".into(),
        },
        Slice {
            name: "ft4".into(),
            offset_hz: FT4_OFFSET,
            mode: Mode::Ft4,
            decoder: "jt9".into(),
        },
        Slice {
            name: "cw".into(),
            offset_hz: CW_OFFSET,
            mode: Mode::Cw,
            decoder: "cw".into(),
        },
    ];
    let session = Session::new_multi(
        Box::new(source),
        &plan,
        &support::executable("TDIGI_JT9", "jt9"),
    )
    .unwrap();
    progress.set(session.progress()).unwrap();
    let cancel = Cancel::new();
    let mut rows = Vec::new();
    let mut cw_rows = Vec::new();
    let mut states = Vec::new();
    let mut vfos = Vec::new();
    let stats = session
        .run_monitored(
            &cancel,
            |event| match event {
                SessionEvent::DecodeInEpoch {
                    context,
                    record: ReceiveRecord::Digital(record),
                } => {
                    rows.push((context, record));
                    decoded.fetch_add(1, Ordering::Relaxed);
                }
                SessionEvent::DecodeInEpoch {
                    context,
                    record: ReceiveRecord::Cw(record),
                } => cw_rows.push((context, record)),
                SessionEvent::SliceState(state) => states.push(state),
                SessionEvent::VfoState(vfo) => vfos.push(vfo),
                _ => {}
            },
            monitor,
        )
        .unwrap();
    let num_stages = if requested_only { 2 } else { CENTRES.len() };
    assert_eq!(
        retunes.load(Ordering::Relaxed),
        num_stages - 1,
        "every off-edge request must reach the capture source"
    );
    assert_eq!(stats.slots_dropped, 0);
    assert_eq!(stats.dropped_samples, 0);
    assert_eq!(
        stats.audio_blocks_dropped_by_slice.values().sum::<u64>(),
        0,
        "{:?}",
        stats.audio_blocks_dropped_by_slice
    );
    assert_eq!(stats.slots_decoded, if requested_only { 3 } else { 11 });
    assert_eq!(rows.len(), if requested_only { 4 } else { 14 }, "{rows:?}");
    let base = OffsetDateTime::parse(START, &Rfc3339).unwrap();
    for (epoch, centre) in CENTRES.iter().copied().take(num_stages).enumerate() {
        let expected: Vec<_> = include_str!("data/combined-expected.tsv")
            .lines()
            .skip(1)
            .filter(|row| {
                if requested_only && epoch > 0 || epoch == 3 {
                    return false;
                }
                epoch != 2 || row.starts_with("ft4\t")
            })
            .collect();
        let actual: Vec<_> = rows
            .iter()
            .filter(|(context, _)| context.rf_epoch == epoch as u64)
            .collect();
        assert_eq!(actual.len(), expected.len(), "epoch {epoch}: {actual:?}");
        for row in expected {
            let fields: Vec<_> = row.split('\t').collect();
            let [slice, dial, utc, mode, df, message] = <[_; 6]>::try_from(fields).unwrap();
            let utc = OffsetDateTime::parse(utc, &Rfc3339).unwrap()
                + time::Duration::seconds(30 * epoch as i64);
            assert!(
                actual.iter().any(|(key, record)| key.session_id == 17
                    && key.receiver_id == "default"
                    && key.slice_id == slice
                    && record.slice == slice
                    && record.dial_hz == dial.parse::<i64>().unwrap()
                    && record.slot_utc == utc
                    && record.mode.to_string() == mode
                    && record.df_hz.abs_diff(df.parse::<u32>().unwrap()) <= 4
                    && record.message == message
                    && record.provenance == Provenance::Live),
                "epoch {epoch}: missing expected {message}, {actual:?}"
            );
        }
        let cw: Vec<_> = cw_rows
            .iter()
            .filter(|(context, _)| context.rf_epoch == epoch as u64)
            .collect();
        let text = cw
            .iter()
            .map(|(_, record)| record.event.text.as_str())
            .collect::<String>();
        assert_eq!(
            text.trim(),
            if (requested_only && epoch > 0) || epoch == 3 {
                ""
            } else {
                CW_TEXT
            },
            "epoch {epoch} CW {cw:?}"
        );
        assert!(cw.iter().all(|(key, record)| key.session_id == 17
            && key.receiver_id == "default"
            && key.slice_id == "cw"
            && record.slice == "cw"
            && record.dial_hz == CENTER + CW_OFFSET
            && record.provenance == Provenance::Live
            && (record.event.tone_hz - 700.0).abs() < 35.0
            && record.event.utc >= base + time::Duration::seconds(30 * epoch as i64)));
        for (name, offset) in [("ft8", OFFSET), ("ft4", FT4_OFFSET), ("cw", CW_OFFSET)] {
            let phase = if requested_only && epoch > 0 {
                SlicePhase::CentreUnverified
            } else if epoch == 3 || (epoch == 2 && name == "ft8") {
                SlicePhase::OutsideUsableSpan
            } else {
                SlicePhase::Capturing
            };
            let paused = phase != SlicePhase::Capturing;
            assert!(
                states.iter().any(|s| s.session_id == 17
                    && s.receiver_id == "default"
                    && s.rf_epoch == epoch as u64
                    && s.slice == name
                    && s.dial_hz == CENTER + offset
                    && s.phase == phase
                    && s.offset_hz == (!paused).then_some(CENTER + offset - centre)),
                "epoch {epoch}: missing {name} {phase:?}; {states:?}"
            );
        }
    }
    // Requested-only retune keeps the nominal centre explicitly unverified.
    let last = vfos
        .iter()
        .rev()
        .find(|s| s.rf_epoch == (num_stages - 1) as u64)
        .unwrap();
    assert_eq!(last.centre_verified, !requested_only);
    if requested_only {
        assert_eq!(last.requested_center_hz, Some(CENTRES[1]));
    }
    assert_eq!(
        rows.iter()
            .map(|(_, r)| (r.slice.clone(), r.slot_utc, r.message.clone()))
            .collect::<std::collections::HashSet<_>>()
            .len(),
        rows.len(),
        "duplicate UTC slot records"
    );
    assert!(rows.iter().all(|(_, r)| r.slot_utc >= base));
}

#[test]
fn live_retune_preserves_absolute_slots_and_pauses_unverified_receivers() {
    let root = tempfile::tempdir().unwrap();
    let path = support::combined_fixture(root.path());
    let bytes = fs::read(path).unwrap();
    let mut fixture: Vec<_> = bytes
        .as_chunks::<8>()
        .0
        .iter()
        .map(|b| {
            Complex32::new(
                f32::from_le_bytes(b[..4].try_into().unwrap()),
                f32::from_le_bytes(b[4..].try_into().unwrap()),
            )
        })
        .collect();
    add_cw(&mut fixture);
    let fixture = Arc::new(fixture);
    exercise(Arc::clone(&fixture), false);
    exercise(fixture, true);
}
