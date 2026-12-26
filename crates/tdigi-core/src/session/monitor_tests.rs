use super::*;
use crate::{
    listen::{ListenMode, NullSink, VfoPlan},
    radio::{TuningCapability, TuningRange},
    source::IqBlock,
    spectrum::ScopeView,
};
use std::time::Duration;

const CENTER: i64 = 14_050_000;
const RATE: u32 = 12_000;
const BLOCK: usize = 2048;
const TIMEOUT: Duration = Duration::from_secs(10);

struct Source<F> {
    live: bool,
    read: F,
}

impl<F: FnMut(&Cancel) -> Result<Option<IqBlock>> + Send> IqSource for Source<F> {
    fn info(&self) -> SourceInfo {
        SourceInfo {
            rate_hz: RATE,
            rf_center_hz: CENTER,
            start_utc: time::OffsetDateTime::UNIX_EPOCH,
        }
    }

    fn is_live(&self) -> bool {
        self.live
    }

    fn tuning_capability(&self) -> TuningCapability {
        TuningCapability::Verified(vec![TuningRange {
            minimum_hz: CENTER,
            maximum_hz: CENTER + 100_000,
            step_hz: 1,
        }])
    }

    fn read_block(&mut self, cancel: &Cancel) -> Result<Option<IqBlock>> {
        (self.read)(cancel)
    }
}

fn block(n: usize) -> IqBlock {
    IqBlock {
        first_index: (n * BLOCK) as u64,
        samples: vec![num_complex::Complex32::default(); BLOCK],
    }
}

fn setup(source: impl IqSource + 'static, control: MonitorControl) -> (Session, Monitor<'static>) {
    let monitor = Monitor {
        state: VfoState::initial(&source, 1, CENTER),
        view: ScopeView::full(CENTER, RATE),
        control,
        sink: Box::new(|| Ok(Box::new(NullSink::new(48_000)))),
        observer: Box::new(|_, _, _, _, _| {}),
        offline_drain: false,
    };
    let session = Session::new_multi(
        Box::new(source),
        &[Slice {
            name: "cw".into(),
            mode: Mode::Cw,
            offset_hz: 0,
            decoder: "cw".into(),
        }],
        Path::new(""),
    )
    .unwrap();
    (session, monitor)
}

#[test]
fn live_capture_reads_through_vfo_changes_with_subscriber_held() {
    let control = MonitorControl::default();
    let commands = control.clone();
    let (started, held) = mpsc::channel();
    let (complete, completed) = mpsc::channel();
    let mut reads = 0;
    let count = EVENT_CAPACITY * 4;
    const SAMPLES_PER_CHANGE: usize = 64;
    let source = Source {
        live: true,
        read: move |cancel: &Cancel| {
            if reads == 1 {
                held.recv_timeout(TIMEOUT)?;
            }
            if reads == count {
                complete.send(())?;
                cancel.cancel();
                return Ok(None);
            }
            commands.listen(
                reads as u64 + 1,
                false,
                VfoPlan::new(CENTER, ListenMode::Cw),
            );
            let next = IqBlock {
                first_index: (reads * SAMPLES_PER_CHANGE) as u64,
                samples: vec![num_complex::Complex32::default(); SAMPLES_PER_CHANGE],
            };
            reads += 1;
            Ok(Some(next))
        },
    };
    let (session, monitor) = setup(source, control);
    let mut revisions = Vec::new();
    let mut started = Some(started);
    let stats = session
        .run_monitored(
            &Cancel::new(),
            |event| {
                if let Some(started) = started.take() {
                    started.send(()).unwrap();
                    completed
                        .recv_timeout(TIMEOUT)
                        .expect("capture blocked on VFO delivery");
                }
                if let SessionEvent::VfoState(vfo) = event {
                    revisions.push(vfo.revision);
                }
            },
            monitor,
        )
        .unwrap();
    assert_eq!(stats.captured_samples, (count * SAMPLES_PER_CHANGE) as u64);
    assert_eq!(revisions.last(), Some(&(count as u64)));
    assert!(revisions.len() <= 2, "{revisions:?}");
}

#[test]
fn file_capture_with_listen_off_finishes_reading_while_scope_is_held() {
    let (started, held) = mpsc::channel();
    let (complete, completed) = mpsc::channel();
    let mut reads = 0;
    let source = Source {
        live: false,
        read: move |_: &Cancel| {
            if reads == 1 {
                held.recv_timeout(TIMEOUT)?;
            }
            if reads == 32 {
                complete.send(())?;
                return Ok(None);
            }
            let next = block(reads);
            reads += 1;
            Ok(Some(next))
        },
    };
    let (session, mut monitor) = setup(source, MonitorControl::default());
    let mut started = Some(started);
    monitor.observer = Box::new(move |_, _, _, _, _| {
        if let Some(started) = started.take() {
            started.send(()).unwrap();
            completed
                .recv_timeout(TIMEOUT)
                .expect("scope blocked file capture");
        }
    });
    let stats = session
        .run_monitored(&Cancel::new(), |_| {}, monitor)
        .unwrap();
    assert_eq!(stats.captured_samples, 32 * BLOCK as u64);
}

#[test]
fn unavailable_new_decoder_rejects_band_before_ending_cw_capture_or_tuning() {
    let control = MonitorControl::default();
    let dir = tempfile::tempdir().unwrap();
    let decoder = dir.path().join("unusable-jt9");
    std::fs::write(&decoder, b"#!/bin/sh\nexit 0\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        // The wrapper itself is executable but the interpreter is not.
        let interpreter = dir.path().join("non-executable-interpreter");
        std::fs::write(&interpreter, b"#!/bin/sh\nexit 0\n").unwrap();
        std::fs::set_permissions(&interpreter, std::fs::Permissions::from_mode(0o644)).unwrap();
        std::fs::write(&decoder, format!("#!{}\n", interpreter.display())).unwrap();
        std::fs::set_permissions(&decoder, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    control.retune_band_with_decoder(
        CentreRetune {
            center_hz: CENTER + 75_000,
            slices: vec![Slice {
                name: "ft8".into(),
                mode: Mode::Ft8,
                offset_hz: 0,
                decoder: "jt9".into(),
            }],
        },
        Some(decoder),
    );
    let mut reads = 0;
    let source = Source {
        live: true,
        read: move |cancel: &Cancel| {
            if reads == 3 {
                cancel.cancel();
                return Ok(None);
            }
            let next = block(reads);
            reads += 1;
            Ok(Some(next))
        },
    };
    let (session, monitor) = setup(source, control);
    let mut rejected = false;
    let stats = session
        .run_monitored(
            &Cancel::new(),
            |event| match event {
                SessionEvent::BandRetuneRejected(error) => {
                    assert!(error.contains("unusable-jt9"));
                    rejected = true;
                }
                SessionEvent::VfoState(vfo) => assert_eq!(vfo.center_hz, CENTER),
                SessionEvent::BandRetuned(_) => panic!("receiver was retuned"),
                SessionEvent::SliceState(slice) => {
                    assert_eq!(slice.slice, "cw");
                    assert_eq!(slice.rf_epoch, 0);
                }
                _ => {}
            },
            monitor,
        )
        .unwrap();
    assert!(rejected);
    assert_eq!(stats.captured_samples, 3 * BLOCK as u64);
}

#[test]
fn enabling_listener_renders_the_only_iq_block_in_its_revision() {
    use crate::listen::{Demodulator, WavSink};
    let control = MonitorControl::default();
    let commands = control.clone();
    let plan = VfoPlan::new(CENTER, ListenMode::Usb);
    let samples: Vec<_> = (0..BLOCK)
        .map(|n| {
            num_complex::Complex32::from_polar(
                0.5,
                std::f32::consts::TAU * 700.0 * n as f32 / RATE as f32,
            )
        })
        .collect();
    let mut reference = Demodulator::new(RATE, CENTER, plan, 48_000).unwrap();
    let mut expected = reference.push(&samples).unwrap();
    expected.extend(reference.finish().unwrap());
    assert!(expected.iter().any(|sample| sample.abs() > 0.001));
    let mut reads = 0;
    let source = Source {
        live: false,
        read: move |_: &Cancel| {
            let next = match reads {
                0 => {
                    commands.listen(1, true, plan);
                    block(0)
                }
                1 => IqBlock {
                    first_index: BLOCK as u64,
                    samples: samples.clone(),
                },
                _ => return Ok(None),
            };
            reads += 1;
            Ok(Some(next))
        },
    };
    let (session, mut monitor) = setup(source, control);
    let dir = tempfile::tempdir().unwrap();
    let wav = dir.path().join("one-block.wav");
    let output = wav.clone();
    monitor.sink = Box::new(move || Ok(Box::new(WavSink::new(&output, 48_000)?)));
    monitor.offline_drain = true;
    session
        .run_monitored(&Cancel::new(), |_| {}, monitor)
        .unwrap();
    let actual: Vec<f32> = hound::WavReader::open(wav)
        .unwrap()
        .samples()
        .collect::<std::result::Result<_, _>>()
        .unwrap();
    assert_eq!(actual, expected);
}

#[test]
fn disconnect_after_gap_and_disable_discards_held_audio() {
    use crate::listen::{AudioSink, WriteReport};

    struct HeldSink {
        queued: NullSink,
        entered: Option<mpsc::Sender<()>>,
        release: mpsc::Receiver<()>,
        drained: mpsc::Sender<(u64, f32)>,
    }
    impl AudioSink for HeldSink {
        fn rate_hz(&self) -> u32 {
            self.queued.rate_hz()
        }
        fn write_mono(&mut self, epoch: u64, frames: &[f32]) -> Result<WriteReport> {
            let report = self.queued.write_mono(epoch, frames)?;
            if let Some(entered) = self.entered.take() {
                assert!(self.queued.peak() > 0.001);
                entered.send(())?;
                self.release.recv_timeout(TIMEOUT)?;
            }
            Ok(report)
        }
        fn invalidate(&mut self, epoch: u64) {
            self.queued.invalidate(epoch);
        }
        fn finish(&mut self) -> Result<()> {
            let stats = self.queued.stats();
            self.drained
                .send((stats.observed_frames, stats.observed_peak.unwrap()))?;
            Ok(())
        }
    }
    let (entered, waiting) = mpsc::channel();
    let (release, held) = mpsc::channel();
    let (drained, output) = mpsc::channel();
    let mut sink = Some(HeldSink {
        queued: NullSink::new(48_000),
        entered: Some(entered),
        release: held,
        drained,
    });
    let mut source = Source {
        live: true,
        read: |_: &Cancel| Ok(None),
    };
    let control = MonitorControl::default();
    let state = VfoState::initial(&source, 1, CENTER);
    let plan = state.plan;
    let config = Monitor {
        control: control.clone(),
        view: state.scope_view,
        state,
        sink: Box::new(move || Ok(Box::new(sink.take().unwrap()))),
        observer: Box::new(|_, _, _, _, _| {}),
        offline_drain: false,
    };
    let cancel = Cancel::new();
    let progress = SessionProgress::new(&[]);
    let (tx, _events) = mpsc::sync_channel(32);
    let tx = EventSender {
        tx,
        live: None,
        progress: &progress,
    };
    thread::scope(|scope| {
        let mut runtime = monitor::Runtime::start(config, scope, tx.clone(), &cancel);
        control.listen(1, true, plan);
        runtime
            .commands(&mut source, &[], &cancel, &tx, |_| Ok(()))
            .unwrap();
        let tone = (0..BLOCK)
            .map(|n| {
                num_complex::Complex32::from_polar(
                    0.5,
                    std::f32::consts::TAU * 700.0 * n as f32 / RATE as f32,
                )
            })
            .collect();
        runtime.block(
            Arc::new(IqBlock {
                first_index: 0,
                samples: tone,
            }),
            source.info(),
            true,
            &cancel,
        );
        waiting.recv_timeout(TIMEOUT).unwrap();
        runtime.gap(&tx).unwrap();
        control.listen(2, false, plan);
        runtime
            .commands(&mut source, &[], &cancel, &tx, |_| Ok(()))
            .unwrap();
        drop(runtime);
        release.send(()).unwrap();
        assert_eq!(output.recv_timeout(TIMEOUT).unwrap(), (0, 0.0));
    });
}

#[cfg(unix)]
mod listen_retune {
    use super::*;
    use crate::radio::{
        CentreProvenance::{self, Requested, Verified},
        RetuneOutcome,
    };
    use num_complex::Complex32;
    use time::{OffsetDateTime, macros::datetime};

    const DIAL: i64 = CENTER + 500;
    const OTHER_CENTER: i64 = CENTER + 4_000;

    struct Radio {
        control: MonitorControl,
        start: OffsetDateTime,
        segments: [(CentreProvenance, usize); 2],
        epoch: usize,
        index: usize,
    }

    impl IqSource for Radio {
        fn info(&self) -> SourceInfo {
            SourceInfo {
                rate_hz: RATE,
                rf_center_hz: [CENTER, OTHER_CENTER, CENTER][self.epoch],
                start_utc: self.start + time::Duration::seconds(30 * self.epoch as i64),
            }
        }

        fn is_live(&self) -> bool {
            true
        }

        fn tuning_capability(&self) -> TuningCapability {
            let ranges = vec![TuningRange {
                minimum_hz: CENTER,
                maximum_hz: OTHER_CENTER,
                step_hz: OTHER_CENTER - CENTER,
            }];
            if self.epoch == 0 && self.segments[1].0 == Requested {
                TuningCapability::RequestedOnly(ranges)
            } else {
                TuningCapability::Verified(ranges)
            }
        }

        fn centre_provenance(&self) -> CentreProvenance {
            self.segments.get(self.epoch).map_or(Verified, |s| s.0)
        }

        fn set_rx_center(&mut self, hz: i64, _: &Cancel) -> Result<RetuneOutcome> {
            self.epoch += 1;
            self.index = 0;
            assert_eq!(hz, self.info().rf_center_hz);
            Ok(RetuneOutcome {
                info: self.info(),
                provenance: self.centre_provenance(),
                discarded_samples: 123,
            })
        }

        fn read_block(&mut self, _: &Cancel) -> Result<Option<IqBlock>> {
            let Some(&(_, frames)) = self.segments.get(self.epoch) else {
                return Ok(None);
            };
            let first = self.index;
            assert!(first < frames, "Listen did not retune between reads");
            // An in-span Listen revision immediately before the last sample
            // must leave the filter open. Only the off-edge command ends it.
            let (revision, listen) = if first == 0 && frames > 1 {
                self.index = frames - 1;
                (1, self.info().rf_center_hz)
            } else {
                self.index = frames;
                (2, [OTHER_CENTER, CENTER - 3_000][self.epoch])
            };
            self.control.listen(
                2 * self.epoch as u64 + revision,
                true,
                VfoPlan::new(listen, ListenMode::Usb),
            );
            let tone = DIAL + 1_500 - self.info().rf_center_hz;
            Ok(Some(IqBlock {
                first_index: first as u64,
                samples: (first..self.index)
                    .map(|n| {
                        let phase = (n as i64 * tone) % i64::from(RATE);
                        Complex32::from_polar(
                            0.5,
                            std::f32::consts::TAU * phase as f32 / RATE as f32,
                        )
                    })
                    .collect(),
            }))
        }
    }

    fn check(mode: Mode, segments: [(CentreProvenance, usize); 2], expected: &[u64]) {
        let start = match mode {
            Mode::Ft4 => datetime!(2026-12-04 12:00:07.5 UTC),
            Mode::Ft8 => datetime!(2026-12-04 12:00 UTC),
            _ => unreachable!(),
        };
        let control = MonitorControl::default();
        let source = Radio {
            control: control.clone(),
            start,
            segments,
            epoch: 0,
            index: 0,
        };
        let mut state = VfoState::initial(&source, 17, DIAL);
        state.receiver_id = "test-rx".into();
        let monitor = Monitor {
            control,
            view: state.scope_view,
            state,
            sink: Box::new(|| Ok(Box::new(NullSink::new(48_000)))),
            observer: Box::new(|_, _, _, _, _| {}),
            offline_drain: false,
        };
        let session = Session::new_multi(
            Box::new(source),
            &[Slice {
                name: "digital".into(),
                mode,
                offset_hz: DIAL - CENTER,
                decoder: "jt9".into(),
            }],
            &Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/listen-retune-jt9.sh"),
        )
        .unwrap();
        let progress = session.progress();
        let mut epochs = Vec::new();
        let mut tuned_back = false;
        let error = session
            .run_monitored(
                &Cancel::new(),
                |event| match event {
                    SessionEvent::DecodeInEpoch {
                        context,
                        record: ReceiveRecord::Digital(record),
                    } => {
                        assert_eq!(context.receiver_id, "test-rx");
                        assert_eq!(context.session_id, 17);
                        assert_eq!(context.slice_id, "digital");
                        assert_eq!(record.slice, context.slice_id);
                        assert_eq!(record.dial_hz, DIAL);
                        assert_eq!(record.mode, mode);
                        assert_eq!(record.provenance, Provenance::Live);
                        assert_eq!(
                            record.slot_utc,
                            start + time::Duration::seconds(30 * context.rf_epoch as i64)
                        );
                        epochs.push(context.rf_epoch);
                    }
                    SessionEvent::VfoState(state)
                        if state.rf_epoch == 2 && state.center_hz == CENTER =>
                    {
                        assert_eq!(state.intentional_discard_samples, 246);
                        tuned_back = true;
                    }
                    SessionEvent::Diagnostic(diagnostic) => panic!("{diagnostic}"),
                    _ => {}
                },
                monitor,
            )
            .unwrap_err();
        // Live EOF joins the worker without cancelling queued slots. Both
        // segments ended with hardware tunes, so EOF cannot flush either one.
        assert_eq!(error.to_string(), "live IQ source disconnected");
        assert!(tuned_back);
        assert_eq!(epochs, expected);
        let stats = progress.snapshot();
        assert_eq!(
            stats.captured_samples,
            (segments[0].1 + segments[1].1) as u64
        );
        assert_eq!(stats.slots_decoded, expected.len() as u64);
        assert_eq!(stats.slots_failed_by_slice["digital"], 0);
        assert_eq!(stats.digital_events_dropped["digital"], 0);
        assert_eq!(stats.slots_dropped, 0);
        assert_eq!(stats.dropped_samples, 0);
        assert_eq!(stats.overflows, 0);
        assert_eq!(stats.unknown_gaps, 0);
    }

    #[test]
    fn ft4_retains_the_verified_slot_before_a_requested_only_tune() {
        check(Mode::Ft4, [(Verified, 90_000), (Requested, 90_000)], &[0]);
    }

    #[test]
    fn ft4_discards_a_slot_one_sample_short_and_reacquires() {
        check(Mode::Ft4, [(Verified, 89_999), (Verified, 90_000)], &[1]);
    }

    #[test]
    fn ft4_retains_each_verified_slot_once_across_repeated_tunes() {
        check(Mode::Ft4, [(Verified, 90_000), (Verified, 90_000)], &[0, 1]);
    }

    #[test]
    fn ft4_does_not_drain_an_unverified_initial_capture() {
        check(Mode::Ft4, [(Requested, 90_000), (Verified, 1)], &[]);
    }

    #[test]
    fn ft8_retains_a_complete_slot_once_across_two_tunes() {
        check(Mode::Ft8, [(Verified, 180_000), (Verified, 1)], &[0]);
    }
}
