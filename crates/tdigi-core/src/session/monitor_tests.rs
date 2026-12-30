use super::*;
use crate::{
    cancel_tests::without_rescue,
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

fn held_sink(
    entered: mpsc::Sender<()>,
    held: mpsc::Receiver<()>,
    drained: mpsc::Sender<(u64, f32)>,
    fail_write: bool,
) -> Box<dyn crate::listen::AudioSink> {
    use crate::listen::{AudioSink, WriteReport};

    struct HeldSink {
        fail_write: bool,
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
                if self.fail_write {
                    return Err("fixture write failure".into());
                }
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
    Box::new(HeldSink {
        fail_write,
        queued: NullSink::new(48_000),
        entered: Some(entered),
        release: held,
        drained,
    })
}

#[test]
fn live_listen_keeps_two_transfers_while_worker_is_busy() {
    let control = MonitorControl::default();
    control.listen(1, true, VfoPlan::new(CENTER, ListenMode::Usb));
    let (entered, waiting) = mpsc::channel();
    let (release, held) = mpsc::channel();
    let (drained, output) = mpsc::channel();
    let mut reads = 0;
    let source = Source {
        live: true,
        read: move |_: &Cancel| {
            if reads == 1 {
                waiting.recv_timeout(TIMEOUT)?;
            }
            if reads == 17 {
                release.send(())?;
                return Ok(None);
            }
            let mut next = block(reads);
            if reads == 0 {
                next.samples = tone();
            }
            reads += 1;
            Ok(Some(next))
        },
    };
    let (session, mut monitor) = setup(source, control);
    let mut sink = Some(held_sink(entered, held, drained, false));
    monitor.sink = Box::new(move || Ok(sink.take().unwrap()));
    // EOF on a live source reports disconnect after draining accepted IQ.
    let error = session
        .run_monitored(&Cancel::new(), |_| {}, monitor)
        .unwrap_err();
    assert_eq!(error.to_string(), "live IQ source disconnected");
    let (frames, peak) = output.try_recv().unwrap();
    assert_eq!(frames, 17 * BLOCK as u64 * 4);
    assert!(peak > 0.001);
}

#[test]
fn listen_off_or_mute_during_the_final_read_discards_pending_audio() {
    for (revision, enabled, volume, stale_tune, audible) in [
        (2, false, 0.5, false, false),
        (2, true, 0.0, false, false),
        (2, false, 0.5, true, false),
        (2, true, 0.0, true, false),
        (1, false, 0.5, false, true), // already applied revision
        (2, true, 0.5, false, true),
    ] {
        let control = MonitorControl::default();
        let requests = control.clone();
        let plan = VfoPlan::new(CENTER, ListenMode::Usb);
        control.listen(1, true, plan);
        let (entered, waiting) = mpsc::channel();
        let (release, held) = mpsc::channel();
        let (drained, output) = mpsc::channel();
        let mut next = Some(IqBlock {
            first_index: 0,
            samples: tone(),
        });
        let source = Source {
            live: false,
            read: move |_: &Cancel| {
                if let Some(block) = next.take() {
                    return Ok(Some(block));
                }
                waiting.recv_timeout(TIMEOUT)?;
                requests.listen(revision, enabled, VfoPlan { volume, ..plan });
                if stale_tune {
                    requests.listen_at(revision + 1, true, plan, 99, None);
                }
                release.send(())?;
                Ok(None)
            },
        };
        let (session, mut monitor) = setup(source, control);
        let mut sink = Some(held_sink(entered, held, drained, false));
        monitor.sink = Box::new(move || Ok(sink.take().unwrap()));
        monitor.offline_drain = true;
        session
            .run_monitored(&Cancel::new(), |_| {}, monitor)
            .unwrap();
        let (frames, peak) = output.try_recv().unwrap();
        assert!(output.try_recv().is_err());
        if audible {
            assert_eq!(frames, BLOCK as u64 * 4);
            assert!(peak > 0.001);
        } else {
            assert_eq!(
                (frames, peak),
                (0, 0.0),
                "enabled={enabled}, volume={volume}"
            );
        }
    }
}

#[test]
fn listen_off_or_mute_while_the_last_decoder_is_running_discards_audio() {
    #[derive(Clone, Copy, Debug)]
    enum End {
        Eof,
        ReadError,
        Discontinuity,
        FailedWrite,
    }
    for (enabled, volume, end) in [
        End::Eof,
        End::ReadError,
        End::Discontinuity,
        End::FailedWrite,
    ]
    .into_iter()
    .flat_map(|end| [(false, 0.5, end), (true, 0.0, end)])
    {
        let control = MonitorControl::default();
        let plan = VfoPlan::new(CENTER, ListenMode::Usb);
        control.listen(1, true, plan);
        let (entered, waiting) = mpsc::channel();
        let (release_sink, held) = mpsc::channel();
        let (drained, output) = mpsc::channel();
        let (release_decoder, gate) = CaptureGate::new(TIMEOUT);
        let mut drained_before_join = None;
        let mut next = Some(IqBlock {
            first_index: 0,
            samples: tone(),
        });
        let source = Source {
            live: false,
            read: move |_: &Cancel| {
                if let Some(block) = next.take() {
                    return Ok(Some(block));
                }
                waiting.recv_timeout(TIMEOUT)?;
                match end {
                    End::Eof | End::FailedWrite => Ok(None),
                    End::ReadError => Err("fixture read failure".into()),
                    End::Discontinuity => Ok(Some(IqBlock {
                        first_index: BLOCK as u64 + 1,
                        samples: tone(),
                    })),
                }
            },
        };
        let (mut session, mut monitor) = setup(source, control.clone());
        session.continuous_gate = Some(gate);
        let mut sink = Some(held_sink(
            entered,
            held,
            drained,
            matches!(end, End::FailedWrite),
        ));
        monitor.sink = Box::new(move || Ok(sink.take().unwrap()));
        monitor.offline_drain = true;
        let mut errors = Vec::new();
        let result = session.run_monitored(
            &Cancel::new(),
            |event| {
                if let SessionEvent::VfoState(state) = &event
                    && state.phase == "audioUnavailable"
                {
                    errors.push(state.error.clone().unwrap());
                }
                if let SessionEvent::SliceState(state) = event
                    && state.phase == SlicePhase::CaptureEnded
                {
                    control.listen_at(2, enabled, VfoPlan { volume, ..plan }, 0, None);
                    release_sink.send(()).unwrap();
                    drained_before_join = output.recv_timeout(TIMEOUT).ok();
                    release_decoder.send(GateEvent::Release).unwrap();
                }
            },
            monitor,
        );
        match end {
            End::Eof | End::FailedWrite => {
                result.unwrap();
            }
            End::ReadError => {
                assert_eq!(result.unwrap_err().to_string(), "fixture read failure")
            }
            End::Discontinuity => assert_eq!(
                result.unwrap_err().to_string(),
                "discontinuous IQ block; start a new slice"
            ),
        }
        if matches!(end, End::FailedWrite) {
            assert_eq!(errors, ["fixture write failure"]);
        } else {
            assert!(errors.is_empty(), "{errors:?}");
        }
        assert_eq!(
            drained_before_join,
            Some((0, 0.0)),
            "{end:?}, enabled={enabled}"
        );
        assert!(output.try_recv().is_err());
    }
}

#[test]
fn cat_update_during_read_discards_the_in_flight_period_once() {
    use crate::radio::{CentreProvenance, RetuneOutcome};
    use time::OffsetDateTime;

    const PERIOD: usize = RATE as usize / 100;
    const QUEUED: u64 = 60;

    struct Tracking {
        info: SourceInfo,
        lower: bool,
        reads: u8,
        update: Option<(i64, bool)>,
        stop_during_read: bool,
    }

    impl IqSource for Tracking {
        fn info(&self) -> SourceInfo {
            self.info
        }
        fn is_live(&self) -> bool {
            true
        }
        fn tracks_dial(&self) -> bool {
            true
        }
        fn lower_sideband(&self) -> bool {
            self.lower
        }
        fn poll_dial(&mut self) -> Result<Option<RetuneOutcome>> {
            if self.reads != 2 {
                return Ok(None);
            }
            let Some((hz, lower)) = self.update.take() else {
                return Ok(None);
            };
            if self.stop_during_read {
                return Err("polled CAT after Stop".into());
            }
            self.info.rf_center_hz = hz;
            self.lower = lower;
            // The source clock already includes both reads and the queued 5 ms.
            self.info.start_utc += time::Duration::milliseconds(25);
            Ok(Some(RetuneOutcome {
                info: self.info,
                provenance: CentreProvenance::Verified,
                discarded_samples: QUEUED,
            }))
        }
        fn read_block(&mut self, cancel: &Cancel) -> Result<Option<IqBlock>> {
            self.reads += 1;
            let first_index = match self.reads {
                1 => 0,
                2 => {
                    // Make the update visible between the pre-read poll and this return.
                    if self.stop_during_read {
                        cancel.cancel();
                    }
                    PERIOD as u64
                }
                3 if self.update.is_none() => 0,
                3 => return Err("read past the pending dial change".into()),
                _ => {
                    cancel.cancel();
                    return Ok(None);
                }
            };
            Ok(Some(IqBlock {
                first_index,
                samples: vec![num_complex::Complex32::default(); PERIOD],
            }))
        }
    }

    let source = |hz, lower, stop| Tracking {
        info: SourceInfo {
            rate_hz: RATE,
            rf_center_hz: CENTER,
            start_utc: OffsetDateTime::UNIX_EPOCH,
        },
        reads: 0,
        lower: false,
        update: Some((hz, lower)),
        stop_during_read: stop,
    };

    for (hz, lower, stop) in [
        (CENTER + 75_000, false, false),
        (CENTER, true, false),
        (CENTER, true, true),
    ] {
        let (session, monitor) = setup(source(hz, lower, stop), MonitorControl::default());
        let mut retunes = Vec::new();
        let mut latest = None;
        let stats = session
            .run_monitored(
                &Cancel::new(),
                |event| match event {
                    SessionEvent::BandRetuned(outcome) => retunes.push(outcome),
                    SessionEvent::VfoState(state) => latest = Some(state),
                    _ => {}
                },
                monitor,
            )
            .unwrap();
        assert_eq!(
            (stats.dropped_samples, stats.overflows, stats.unknown_gaps),
            (0, 0, 0)
        );
        if stop {
            assert!(retunes.is_empty());
            assert_eq!(stats.captured_samples, PERIOD as u64);
            continue;
        }

        assert_eq!(stats.captured_samples, 2 * PERIOD as u64);
        assert_eq!(retunes.len(), 1);
        let outcome = retunes[0];
        assert_eq!(outcome.discarded_samples, PERIOD as u64 + QUEUED);
        assert_eq!(outcome.info.rf_center_hz, hz);
        assert_eq!(
            outcome.info.start_utc,
            OffsetDateTime::UNIX_EPOCH + time::Duration::milliseconds(25)
        );
        let state = latest.unwrap();
        assert_eq!(state.rf_epoch, 1);
        assert_eq!(state.intentional_discard_samples, outcome.discarded_samples);
        assert_eq!(state.plan.dial_hz, hz);
        assert_eq!(
            state.plan.mode,
            if lower {
                ListenMode::Lsb
            } else {
                ListenMode::Usb
            }
        );
    }

    let (session, mut monitor) = setup(source(CENTER, true, false), MonitorControl::default());
    monitor.state.intentional_discard_samples = u64::MAX - QUEUED;
    let err = session
        .run_monitored(&Cancel::new(), |_| {}, monitor)
        .unwrap_err();
    assert_eq!(err.to_string(), "The retune sample count is too large.");
}

#[test]
fn capture_watch_revokes_before_gap_delivery_and_requires_fresh_samples() {
    use std::sync::atomic::AtomicBool;

    struct Feed {
        center: i64,
        tracked_dial: Arc<AtomicBool>,
        waiting: mpsc::Sender<()>,
        reads: mpsc::Receiver<ReadOutcome>,
    }
    impl IqSource for Feed {
        fn info(&self) -> SourceInfo {
            SourceInfo {
                rate_hz: RATE,
                rf_center_hz: self.center,
                start_utc: time::OffsetDateTime::UNIX_EPOCH,
            }
        }
        fn is_live(&self) -> bool {
            true
        }
        fn tuning_capability(&self) -> TuningCapability {
            TuningCapability::Verified(vec![TuningRange {
                minimum_hz: CENTER,
                maximum_hz: CENTER + 100_000,
                step_hz: 1,
            }])
        }
        fn set_rx_center(&mut self, hz: i64, _: &Cancel) -> Result<crate::radio::RetuneOutcome> {
            self.center = hz;
            Ok(crate::radio::RetuneOutcome {
                info: self.info(),
                provenance: crate::radio::CentreProvenance::Verified,
                discarded_samples: 0,
            })
        }
        fn read_block(&mut self, _: &Cancel) -> Result<Option<IqBlock>> {
            unreachable!()
        }
        fn poll_dial(&mut self) -> Result<Option<crate::radio::RetuneOutcome>> {
            if !self.tracked_dial.swap(false, Relaxed) {
                return Ok(None);
            }
            self.center += 100;
            Ok(Some(crate::radio::RetuneOutcome {
                info: self.info(),
                provenance: crate::radio::CentreProvenance::Verified,
                discarded_samples: 0,
            }))
        }
        fn read_next(&mut self, _: &Cancel) -> Result<ReadOutcome> {
            self.waiting.send(())?;
            Ok(self.reads.recv_timeout(TIMEOUT)?)
        }
    }

    let (waiting, ready) = mpsc::channel();
    let (send, reads) = mpsc::channel();
    let control = MonitorControl::default();
    let tracked_dial = Arc::new(AtomicBool::new(false));
    let (session, monitor) = setup(
        Feed {
            center: CENTER,
            tracked_dial: tracked_dial.clone(),
            waiting,
            reads,
        },
        control.clone(),
    );
    let capture = session.capture_watch();
    let parent = Cancel::new();
    let (resume, held) = mpsc::channel();
    let attempt = parent.child();
    let worker = thread::spawn(move || {
        let mut held = Some(held);
        session.run_monitored(
            &attempt,
            |_| {
                if let Some(held) = held.take() {
                    held.recv_timeout(TIMEOUT).unwrap();
                }
            },
            monitor,
        )
    });
    let step = |read| {
        send.send(read).unwrap();
        ready.recv_timeout(TIMEOUT).unwrap();
    };
    ready.recv_timeout(TIMEOUT).unwrap();
    assert!(capture.current().is_none());
    step(ReadOutcome::Block(IqBlock {
        first_index: 0,
        samples: Vec::new(),
    }));
    assert!(
        capture.current().is_none(),
        "empty IQ made capture available"
    );
    step(ReadOutcome::Block(block(0)));
    let queued = capture.current().unwrap();
    capture.current().unwrap().cancel();
    control.listen(1, false, VfoPlan::new(CENTER, ListenMode::Cw));
    step(ReadOutcome::Block(block(1)));
    assert!(!queued.is_cancelled());
    step(ReadOutcome::Gap {
        kind: GapKind::Discontinuity,
        missing_samples: None,
    });
    assert!(queued.is_cancelled());
    assert!(capture.current().is_none());
    step(ReadOutcome::Block(block(0)));
    let recovered = capture.current().unwrap();
    assert!(!recovered.is_cancelled());
    assert!(queued.is_cancelled());
    control.listen(2, true, VfoPlan::new(CENTER + 6_000, ListenMode::Cw));
    step(ReadOutcome::Block(block(1)));
    assert!(recovered.is_cancelled());
    assert!(capture.current().is_none());
    step(ReadOutcome::Block(block(0)));
    let retuned = capture.current().unwrap();
    control.listen(3, true, VfoPlan::new(CENTER + 20_000, ListenMode::Cw));
    step(ReadOutcome::Block(block(1)));
    assert!(retuned.is_cancelled());
    step(ReadOutcome::Block(block(0)));
    assert!(
        capture.current().is_none(),
        "only decoder is outside the RF span"
    );
    // A tracked sound-card dial rebuilds the slices around its new centre.
    tracked_dial.store(true, Relaxed);
    step(ReadOutcome::Block(block(1)));
    assert!(capture.current().is_none());
    step(ReadOutcome::Block(block(0)));
    let tracked = capture.current().unwrap();
    assert!(!tracked.is_cancelled());
    tracked_dial.store(true, Relaxed);
    step(ReadOutcome::Block(block(1)));
    assert!(tracked.is_cancelled());
    assert!(capture.current().is_none());
    step(ReadOutcome::Block(block(0)));
    let final_segment = capture.current().unwrap();
    assert!(!final_segment.is_cancelled());
    assert!(tracked.is_cancelled());
    send.send(ReadOutcome::End).unwrap();
    resume.send(()).unwrap();
    assert!(worker.join().unwrap().is_err());
    assert!(final_segment.is_cancelled());
    assert!(capture.current().is_none());
    assert!(!parent.is_cancelled());
}

#[test]
fn live_capture_reads_through_vfo_changes_with_subscriber_held() {
    let control = MonitorControl::default();
    let commands = control.clone();
    let (started, held) = mpsc::channel();
    let (events, gate) = CaptureGate::new(TIMEOUT);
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
                events.send(GateEvent::Release)?;
                cancel.cancel();
                return Ok(None);
            }
            events.send(GateEvent::CaptureProgress)?;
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
                    gate.wait().expect("capture blocked on VFO delivery");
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
    let (events, gate) = CaptureGate::new(TIMEOUT);
    let mut reads = 0;
    let source = Source {
        live: false,
        read: move |_: &Cancel| {
            if reads == 1 {
                held.recv_timeout(TIMEOUT)?;
            }
            if reads == 32 {
                events.send(GateEvent::Release)?;
                return Ok(None);
            }
            events.send(GateEvent::CaptureProgress)?;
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
            gate.wait().expect("scope blocked file capture");
        }
    });
    let stats = session
        .run_monitored(&Cancel::new(), |_| {}, monitor)
        .unwrap();
    assert_eq!(stats.captured_samples, 32 * BLOCK as u64);
}

fn replay_with_eof_sink(
    fail_tail: bool,
    finish: impl Fn(&Cancel, &MonitorControl) -> Result<()> + Send + 'static,
) -> Vec<String> {
    use crate::listen::{AudioSink, WriteReport};

    struct Sink<F> {
        writes: usize,
        fail_tail: bool,
        close: F,
    }
    impl<F: Fn(usize) -> Result<()> + Send> AudioSink for Sink<F> {
        fn rate_hz(&self) -> u32 {
            48_000
        }
        fn write_mono(&mut self, _: u64, frames: &[f32]) -> Result<WriteReport> {
            assert!(!frames.is_empty());
            self.writes += 1;
            if self.writes == 2 && self.fail_tail {
                return Err("tail write failed".into());
            }
            Ok(WriteReport {
                written: frames.len(),
                dropped: 0,
            })
        }
        fn invalidate(&mut self, _: u64) {}
        fn finish(&mut self) -> Result<()> {
            (self.close)(self.writes)
        }
    }

    // Four 60 ms dots spell H. A single IQ block makes the second write the filter tail.
    let mut iq = Some(IqBlock {
        first_index: 0,
        samples: (0..RATE)
            .map(|n| match n / (RATE * 60 / 1000) {
                1 | 3 | 5 | 7 => num_complex::Complex32::from_polar(
                    0.5,
                    std::f32::consts::TAU * 700.0 * n as f32 / RATE as f32,
                ),
                _ => num_complex::Complex32::default(),
            })
            .collect(),
    });
    let source = Source {
        live: false,
        read: move |_: &Cancel| Ok(iq.take()),
    };
    let control = MonitorControl::default();
    let (session, mut monitor) = setup(source, control.clone());
    control.listen(1, true, monitor.state.plan);
    let cancel = Cancel::new();
    let stop = cancel.clone();
    let (closed, calls) = mpsc::channel();
    let mut sink = Some(Sink {
        writes: 0,
        fail_tail,
        close: move |writes| {
            closed.send(writes)?;
            finish(&stop, &control)
        },
    });
    monitor.sink = Box::new(move || Ok(Box::new(sink.take().unwrap())));
    monitor.offline_drain = true;
    let mut text = String::new();
    let mut errors = Vec::new();
    let stats = session
        .run_monitored(
            &cancel,
            |event| match event {
                SessionEvent::VfoState(state) if state.phase == "audioUnavailable" => {
                    assert!(state.enabled);
                    assert_eq!(state.session_id, 1);
                    assert_eq!((state.revision, state.rf_epoch), (1, 0));
                    assert_eq!(state.monitor_drops, 0);
                    assert_eq!(state.output_rate_hz, Some(48_000));
                    assert_eq!(state.audio_stats.unwrap().rate_hz, 48_000);
                    errors.push(state.error.unwrap());
                }
                SessionEvent::DecodeInEpoch {
                    record: ReceiveRecord::Cw(record),
                    ..
                } => text.push_str(&record.event.text),
                _ => {}
            },
            monitor,
        )
        .unwrap();
    assert_eq!(calls.try_iter().collect::<Vec<_>>(), [2]);
    assert_eq!(stats.captured_samples, u64::from(RATE));
    assert_eq!(stats.dropped_samples, 0);
    assert_eq!(text, "H");
    errors
}

#[test]
fn eof_reports_the_first_audio_failure_once_and_keeps_the_decode() {
    for (fail_tail, expected) in [(false, "close failed"), (true, "tail write failed")] {
        let errors = replay_with_eof_sink(fail_tail, |_, _| Err("close failed".into()));
        assert_eq!(errors, [expected]);
    }
    let errors = replay_with_eof_sink(true, |_, _| Ok(()));
    assert_eq!(errors, ["tail write failed"]);
    assert!(replay_with_eof_sink(false, |_, _| Ok(())).is_empty());
    let errors = replay_with_eof_sink(false, |_, control| {
        control.listen(1, false, VfoPlan::new(CENTER, ListenMode::Cw));
        Err("close failed".into())
    });
    assert_eq!(errors, ["close failed"]);
}

#[test]
fn eof_ignores_audio_errors_after_stop_disable_or_a_newer_tune() {
    let errors = replay_with_eof_sink(true, |cancel, _| {
        cancel.cancel();
        Err("cancelled drain".into())
    });
    assert!(errors.is_empty());
    for enabled in [false, true] {
        let errors = replay_with_eof_sink(false, move |_, control| {
            control.listen(2, enabled, VfoPlan::new(CENTER, ListenMode::Cw));
            Err("obsolete drain".into())
        });
        assert!(errors.is_empty());
    }
}

#[cfg(unix)]
#[test]
fn stop_during_band_probe_does_not_reject_the_request_or_change_epoch() {
    use std::time::Instant;

    let dir = tempfile::tempdir().unwrap();
    let decoder = dir.path().join("slow-jt9");
    let ready = decoder.with_extension("ready");
    crate::test_script::write(&decoder, "#!/bin/sh\n: > \"$0.ready\"\nexec sleep 30\n");
    let control = MonitorControl::default();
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
    let source = Source {
        live: true,
        read: |_: &Cancel| panic!("capture resumed after cancellation"),
    };
    let (session, monitor) = setup(source, control);
    let cancel = Cancel::new();
    thread::scope(|scope| {
        scope.spawn(|| {
            let deadline = Instant::now() + TIMEOUT;
            while !ready.exists() && Instant::now() < deadline {
                thread::sleep(Duration::from_millis(5));
            }
            cancel.cancel();
            assert!(ready.is_file(), "probe did not start");
        });
        let stats = session
            .run_monitored(
                &cancel,
                |event| match event {
                    SessionEvent::BandRetuneRejected(error) => panic!("Stop reported {error}"),
                    SessionEvent::BandRetuned(_) => panic!("receiver was retuned"),
                    SessionEvent::SliceState(slice) => assert_eq!(slice.rf_epoch, 0),
                    SessionEvent::VfoState(vfo) => assert_eq!(vfo.center_hz, CENTER),
                    _ => {}
                },
                monitor,
            )
            .unwrap();
        assert_eq!(stats.captured_samples, 0);
    });
}

#[test]
fn unavailable_new_decoder_rejects_band_before_ending_cw_capture_or_tuning() {
    let control = MonitorControl::default();
    let dir = tempfile::tempdir().unwrap();
    let decoder = dir.path().join("unusable-jt9");
    #[cfg(not(unix))]
    std::fs::write(&decoder, b"#!/bin/sh\nexit 0\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        // The wrapper itself is executable but the interpreter is not.
        let interpreter = dir.path().join("non-executable-interpreter");
        std::fs::write(&interpreter, b"#!/bin/sh\nexit 0\n").unwrap();
        std::fs::set_permissions(&interpreter, std::fs::Permissions::from_mode(0o644)).unwrap();
        crate::test_script::write(&decoder, format!("#!{}\n", interpreter.display()));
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

const NEXT_CENTER: i64 = CENTER + 28_000;

fn monitored_band_change(
    modes: &[Mode],
    jt9: Option<&Path>,
) -> Vec<std::result::Result<i64, String>> {
    use crate::radio::{CentreProvenance, RetuneOutcome};

    struct Tunable(i64);
    impl IqSource for Tunable {
        fn info(&self) -> SourceInfo {
            SourceInfo {
                rate_hz: RATE,
                rf_center_hz: self.0,
                start_utc: time::OffsetDateTime::UNIX_EPOCH,
            }
        }
        fn is_live(&self) -> bool {
            true
        }
        fn lower_sideband(&self) -> bool {
            self.0 == NEXT_CENTER
        }
        fn tuning_capability(&self) -> TuningCapability {
            TuningCapability::Verified(vec![TuningRange {
                minimum_hz: CENTER,
                maximum_hz: NEXT_CENTER,
                step_hz: 1,
            }])
        }
        fn set_rx_center(&mut self, hz: i64, _: &Cancel) -> Result<RetuneOutcome> {
            self.0 = hz;
            Ok(RetuneOutcome {
                info: self.info(),
                provenance: CentreProvenance::Verified,
                discarded_samples: 0,
            })
        }
        fn read_block(&mut self, cancel: &Cancel) -> Result<Option<IqBlock>> {
            cancel.cancel();
            Ok(None)
        }
    }

    let control = MonitorControl::default();
    let slices = modes
        .iter()
        .map(|&mode| Slice {
            name: format!("{mode:?}"),
            mode,
            offset_hz: 0,
            decoder: mode.decoder_name().into(),
        })
        .collect();
    let request = CentreRetune {
        center_hz: NEXT_CENTER,
        slices,
    };
    if let Some(path) = jt9 {
        control.retune_band_with_decoder(request, Some(path.to_owned()));
    } else {
        control.retune_band_with_discovery(request, |_| Err("unexpected jt9 discovery".into()));
    }
    let (session, monitor) = setup(Tunable(CENTER), control);
    let mut outcomes = Vec::new();
    session
        .run_monitored(
            &Cancel::new(),
            |event| match event {
                SessionEvent::BandRetuned(r) => outcomes.push(Ok(r.info.rf_center_hz)),
                SessionEvent::BandRetuneRejected(e) => outcomes.push(Err(e)),
                _ => {}
            },
            monitor,
        )
        .unwrap();
    outcomes
}

#[test]
fn built_in_text_band_retunes_without_jt9() {
    let modes = [Mode::Rtty, Mode::Psk31, Mode::Olivia, Mode::Olivia16];
    assert_eq!(monitored_band_change(&modes, None), [Ok(NEXT_CENTER)]);
}

#[cfg(unix)]
#[test]
fn js8_band_retune_with_and_without_jt9_slices() {
    use std::{env, fs, process::Command};

    // Isolate the process-wide JS8 helper cache and executable overrides.
    let Some(jt9) = env::var_os("TDIGI_TEST_JS8_RETUNE") else {
        let dir = tempfile::tempdir().unwrap();
        let helper = dir.path().join("helper");
        let script = r#"#!/bin/sh
echo "$1" >> "$0.calls"
case "$1" in
    --version) echo 'tdigi-js8-text 2.2.0 protocol 2' ;;
    1) test "$*" = '1 0 tYuMzodwMXfN' || exit 1
       printf '%s' '{"kind":4,"message":"HELLO WORLD THIS IS A ","compound":"","from":"","to":"","command":"","extra":"","checksum":0,"cq":false}' ;;
    -h) echo 'Reads data from *.wav files. --js8 --sub-mode --syncStats' ;;
    -8) echo '120000  12  0.0 1500 A  tYuMzodwMXfN         1   '
        echo '<DecodeFinished>   1' ;;
    --help) exit 42 ;;
    *) exit 1 ;;
esac
"#;
        crate::test_script::write(&helper, script);
        let result = Command::new(env::current_exe().unwrap())
            .args([
                "--exact",
                "session::monitor_tests::js8_band_retune_with_and_without_jt9_slices",
            ])
            .env("TDIGI_TEST_JS8_RETUNE", &helper)
            .env("TDIGI_JS8", &helper)
            .env("TDIGI_JS8_TEXT", &helper)
            .output()
            .unwrap();
        assert!(result.status.success(), "{result:?}");
        let calls = fs::read_to_string(helper.with_extension("calls")).unwrap();
        for flag in ["--version", "-h", "-8"] {
            assert!(calls.lines().any(|arg| arg == flag), "{calls}");
        }
        assert_eq!(calls.lines().filter(|&arg| arg == "--help").count(), 2);
        return;
    };

    let missing = Some(Path::new(""));
    assert_eq!(
        monitored_band_change(&[Mode::Js8], missing),
        [Ok(NEXT_CENTER)]
    );
    let cw_and_js8 = [Mode::Cw, Mode::Js8Fast, Mode::Js8Turbo, Mode::Js8Slow];
    assert_eq!(monitored_band_change(&cw_and_js8, None), [Ok(NEXT_CENTER)]);
    for mode in [Mode::Ft8, Mode::Ft4] {
        let outcomes = monitored_band_change(&[Mode::Js8, mode], Some(Path::new(&jt9)));
        assert!(
            matches!(outcomes.as_slice(), [Err(e)] if e.contains("jt9 launch probe")),
            "{mode:?}: {outcomes:?}"
        );
    }
}

fn tone() -> Vec<num_complex::Complex32> {
    (0..BLOCK)
        .map(|n| {
            num_complex::Complex32::from_polar(
                0.5,
                std::f32::consts::TAU * 700.0 * n as f32 / RATE as f32,
            )
        })
        .collect()
}

#[derive(Clone, Copy)]
enum Transition {
    Gap,
    GapWithQueuedEnable,
    Band,
    FollowDial,
    BandBeforeStatus,
    BetweenBands,
    TwoBandsBeforeStatus,
    RejectedTune,
}

fn check_silence(transition: Transition, mute: bool) {
    use crate::{
        listen::{AudioSink, WriteReport},
        radio::{CentreProvenance, RetuneOutcome},
    };

    struct Pcm(mpsc::Sender<Option<f32>>);
    impl AudioSink for Pcm {
        fn rate_hz(&self) -> u32 {
            48_000
        }
        fn write_mono(&mut self, _: u64, frames: &[f32]) -> Result<WriteReport> {
            if let Some(peak) = frames.iter().copied().map(f32::abs).reduce(f32::max) {
                self.0.send(Some(peak))?;
            }
            Ok(WriteReport {
                written: frames.len(),
                dropped: 0,
            })
        }
        fn invalidate(&mut self, _: u64) {}
        fn finish(&mut self) -> Result<()> {
            self.0.send(None)?;
            Ok(())
        }
    }

    let control = MonitorControl::default();
    let source = Source {
        live: false,
        read: |_: &Cancel| Ok(None),
    };
    let (mut session, mut config) = setup(source, control.clone());
    let info = session.source.info();
    let old_center = match transition {
        Transition::Band
        | Transition::FollowDial
        | Transition::BandBeforeStatus
        | Transition::BetweenBands
        | Transition::TwoBandsBeforeStatus => CENTER - 75_000,
        _ => CENTER,
    };
    let old_info = SourceInfo {
        rf_center_hz: old_center,
        ..info
    };
    let plan = config.state.plan;
    config.state.enabled = true;
    config.state.phase = "tuning";
    config.state.center_hz = old_center;
    config.state.plan.dial_hz = old_center;
    config.view = ScopeView::full(old_center, RATE);
    config.state.scope_view = config.view;
    let (pcm, output) = mpsc::channel();
    let next_pcm = || output.recv_timeout(TIMEOUT).unwrap();
    config.sink = Box::new(move || Ok(Box::new(Pcm(pcm.clone()))));
    config.offline_drain = true;
    let cancel = Cancel::new();
    let (tx, _events) = mpsc::sync_channel(EVENT_CAPACITY);
    let tx = EventSender {
        tx,
        live: None,
        progress: &session.progress,
        lower: false,
    };
    let iq = Arc::new(IqBlock {
        first_index: 0,
        samples: tone(),
    });
    thread::scope(|scope| {
        let mut runtime = monitor::Runtime::start(config, scope, tx.clone(), &cancel);
        let mut apply = |runtime: &mut monitor::Runtime| {
            runtime
                .commands(&mut *session.source, &[], &cancel, &tx, |_| {
                    panic!("unexpected retune")
                })
                .unwrap();
        };
        runtime.block(Arc::clone(&iq), old_info, false, &cancel);
        assert!(next_pcm().unwrap() > 0.001);

        // A command arrives during the read, before capture handles the gap or band change.
        let mut stale = VfoPlan::new(old_center + 500, ListenMode::Cw);
        let mut expected = if matches!(transition, Transition::FollowDial) {
            VfoPlan::new(CENTER, ListenMode::Lsb)
        } else {
            plan
        };
        if mute {
            stale.volume = 0.0;
            expected.volume = 0.0;
        }
        let silence = || control.listen_at(1, mute, stale, 0, None);
        let change_band = |runtime: &mut monitor::Runtime| {
            runtime.begin_band(CENTER, &tx).unwrap();
            if matches!(transition, Transition::FollowDial) {
                runtime.follow_dial(CENTER, true);
            }
            let outcome = RetuneOutcome {
                info,
                provenance: CentreProvenance::Verified,
                discarded_samples: 0,
            };
            runtime.finish_band(outcome, CENTER, &tx).unwrap();
        };
        let (revision, epoch, rejected) = match transition {
            Transition::Gap => {
                silence();
                runtime.gap(&tx).unwrap();
                (1, 1, false)
            }
            Transition::GapWithQueuedEnable => {
                silence();
                control.listen_at(2, true, plan, 0, None);
                runtime.gap(&tx).unwrap();
                (2, 1, true)
            }
            Transition::Band | Transition::FollowDial => {
                silence();
                change_band(&mut runtime);
                (2, 1, false)
            }
            Transition::BandBeforeStatus => {
                // BandRetuned can arrive before the matching VFO snapshot.
                change_band(&mut runtime);
                silence();
                (2, 1, false)
            }
            Transition::BetweenBands => {
                change_band(&mut runtime);
                silence();
                change_band(&mut runtime);
                (2, 2, false)
            }
            Transition::TwoBandsBeforeStatus => {
                change_band(&mut runtime);
                change_band(&mut runtime);
                silence();
                (3, 2, false)
            }
            Transition::RejectedTune => {
                silence();
                let invalid = VfoPlan {
                    dial_hz: CENTER + 300_000,
                    ..plan
                };
                control.listen_at(2, true, invalid, 0, None);
                (2, 0, true)
            }
        };
        apply(&mut runtime);
        runtime.block(Arc::clone(&iq), info, false, &cancel);
        assert_eq!(next_pcm(), mute.then_some(0.0));
        assert_eq!(runtime.state.rf_epoch, epoch);
        assert_eq!(runtime.state.revision, revision);
        assert_eq!(runtime.state.enabled, mute);
        assert_eq!(runtime.state.plan, expected);
        assert_eq!(runtime.state.error.is_some(), rejected);

        control.listen_at(revision + 1, true, plan, epoch, Some(77));
        apply(&mut runtime);
        assert_eq!(runtime.state.revision, revision + 1);
        assert!(runtime.state.error.is_some());
        assert_eq!(runtime.state.enabled, mute);
        assert_eq!(runtime.state.plan, expected);
        if mute {
            runtime.block(Arc::clone(&iq), info, false, &cancel);
            assert_eq!(next_pcm(), Some(0.0));
        }

        // A valid newer tune wins, even when an older copy arrives out of order.
        control.listen_at(revision + 2, false, plan, epoch, None);
        control.listen_at(revision + 3, true, plan, epoch, None);
        control.listen_at(revision + 2, false, plan, epoch, None);
        apply(&mut runtime);
        assert_eq!(runtime.state.revision, revision + 3);
        assert!(runtime.state.error.is_none());
        // An already processed Off must not silence a later, rejected command.
        control.listen_at(revision + 2, false, plan, epoch, None);
        control.listen_at(revision + 4, true, plan, epoch, Some(77));
        apply(&mut runtime);
        assert!(runtime.state.error.is_some());
        runtime.block(iq, info, false, &cancel);
        assert!(next_pcm().unwrap() > 0.001);
    });
}

#[test]
fn listen_off_survives_an_rf_gap() {
    check_silence(Transition::Gap, false);
    check_silence(Transition::Gap, true);
}

#[test]
fn listen_off_survives_a_band_change() {
    check_silence(Transition::Band, false);
    check_silence(Transition::Band, true);
}

#[test]
fn listen_off_or_mute_preserves_the_sideband_when_following_the_dial() {
    check_silence(Transition::FollowDial, false);
    check_silence(Transition::FollowDial, true);
}

#[test]
fn listen_off_before_band_status_reaches_the_controller() {
    check_silence(Transition::BandBeforeStatus, false);
    check_silence(Transition::BandBeforeStatus, true);
}

#[test]
fn silence_between_band_changes_survives_both() {
    check_silence(Transition::BetweenBands, false);
    check_silence(Transition::BetweenBands, true);
}

#[test]
fn silence_after_two_band_changes_survives_delayed_status() {
    check_silence(Transition::TwoBandsBeforeStatus, false);
    check_silence(Transition::TwoBandsBeforeStatus, true);
}

#[test]
fn rejected_enable_cannot_undo_a_pending_stop_or_mute() {
    check_silence(Transition::GapWithQueuedEnable, false);
    check_silence(Transition::GapWithQueuedEnable, true);
}

#[test]
fn rejected_tune_retains_pending_silence() {
    check_silence(Transition::RejectedTune, false);
    check_silence(Transition::RejectedTune, true);
}

#[test]
fn reuse_monitor_control_starts_a_fresh_listen_sequence() {
    let control = MonitorControl::default();
    for revision in [5, 1] {
        let source = Source {
            live: false,
            read: |_: &Cancel| Ok(None),
        };
        let (mut session, mut config) = setup(source, control.clone());
        config.state.enabled = true;
        control.listen(revision, false, config.state.plan);
        let cancel = Cancel::new();
        let (tx, _events) = mpsc::sync_channel(EVENT_CAPACITY);
        let tx = EventSender {
            tx,
            live: None,
            progress: &session.progress,
            lower: false,
        };
        thread::scope(|scope| {
            let mut runtime = monitor::Runtime::start(config, scope, tx.clone(), &cancel);
            runtime
                .commands(&mut *session.source, &[], &cancel, &tx, |_| unreachable!())
                .unwrap();
            assert!(!runtime.state.enabled);
            assert_eq!(runtime.state.revision, revision);
        });
    }
}

#[test]
fn enabling_listener_renders_the_only_iq_block_in_its_revision() {
    use crate::listen::{Demodulator, WavSink};
    let control = MonitorControl::default();
    let commands = control.clone();
    let plan = VfoPlan::new(CENTER, ListenMode::Usb);
    let samples = tone();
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
fn external_dial_keeps_the_listening_filter_until_the_sideband_changes() {
    use crate::radio::{CentreProvenance, RetuneOutcome};

    const NEW: i64 = 7_050_000;
    struct Radio {
        center: i64,
        lower: bool,
        changed: bool,
    }

    impl IqSource for Radio {
        fn info(&self) -> SourceInfo {
            SourceInfo {
                rate_hz: RATE,
                rf_center_hz: self.center,
                start_utc: time::OffsetDateTime::UNIX_EPOCH,
            }
        }

        fn lower_sideband(&self) -> bool {
            self.lower
        }

        fn read_block(&mut self, _: &Cancel) -> Result<Option<IqBlock>> {
            unreachable!()
        }

        fn read_next(&mut self, _: &Cancel) -> Result<ReadOutcome> {
            if self.center == CENTER {
                self.center = NEW;
            } else if !self.lower {
                self.lower = true;
            } else {
                return Ok(ReadOutcome::End);
            }
            self.changed = true;
            Ok(ReadOutcome::Gap {
                kind: GapKind::Discontinuity,
                missing_samples: None,
            })
        }

        fn poll_dial(&mut self) -> Result<Option<RetuneOutcome>> {
            Ok(std::mem::take(&mut self.changed).then_some(RetuneOutcome {
                info: self.info(),
                provenance: CentreProvenance::Verified,
                discarded_samples: 0,
            }))
        }
    }

    let source = Radio {
        center: CENTER,
        lower: false,
        changed: false,
    };
    let (session, mut monitor) = setup(source, MonitorControl::default());
    let cw = VfoPlan {
        low_hz: -125,
        high_hz: 125,
        ..VfoPlan::new(CENTER, ListenMode::Cw)
    };
    monitor.state.enabled = true;
    monitor.state.plan = cw;
    let mut plans = Vec::new();
    session
        .run_monitored(
            &Cancel::new(),
            |event| {
                if let SessionEvent::VfoState(state) = event
                    && state.phase == "tuning"
                {
                    plans.push(state.plan);
                }
            },
            monitor,
        )
        .unwrap();
    assert_eq!(
        plans,
        [
            VfoPlan { dial_hz: NEW, ..cw },
            VfoPlan::new(NEW, ListenMode::Lsb)
        ]
    );
}

#[test]
fn rejected_band_change_preserves_the_audio_failure() {
    let control = MonitorControl::default();
    let requests = control.clone();
    let (failed, observed) = mpsc::channel();
    let mut read = 0;
    let source = Source {
        live: false,
        read: move |_: &Cancel| {
            match read {
                0 => {}
                1 => {
                    observed.recv_timeout(TIMEOUT)?;
                    requests.retune_band(CentreRetune {
                        center_hz: CENTER - 1,
                        slices: vec![],
                    });
                }
                _ => return Ok(None),
            }
            read += 1;
            Ok(Some(block(read - 1)))
        },
    };
    let (session, mut monitor) = setup(source, control.clone());
    control.listen(1, true, monitor.state.plan);
    monitor.offline_drain = true;
    monitor.sink = Box::new(|| Err("device busy".into()));
    let mut latest = None;
    let mut rejected = None;
    let mut failed = Some(failed);
    session
        .run_monitored(
            &Cancel::new(),
            |event| match event {
                SessionEvent::VfoState(state) => {
                    if state.phase == "audioUnavailable"
                        && let Some(failed) = failed.take()
                    {
                        failed.send(()).unwrap();
                    }
                    latest = Some(state);
                }
                SessionEvent::BandRetuneRejected(error) => rejected = Some(error),
                _ => {}
            },
            monitor,
        )
        .unwrap();
    assert!(rejected.unwrap().contains("unsupported"));
    let latest = latest.unwrap();
    assert_eq!((latest.center_hz, latest.rf_epoch), (CENTER, 0));
    assert_eq!(latest.phase, "audioUnavailable");
    assert_eq!(latest.error.as_deref(), Some("device busy"));
}

#[test]
fn audio_failure_survives_source_gaps_until_a_new_listen_revision() {
    let control = MonitorControl::default();
    let source = Source {
        live: false,
        read: |_: &Cancel| Ok(None),
    };
    let (mut session, mut config) = setup(source, control.clone());
    let info = session.source.info();
    let plan = config.state.plan;
    let attempts = Arc::new(AtomicU64::new(0));
    let opens = Arc::clone(&attempts);
    let mut open = config.sink;
    config.sink = Box::new(move || {
        if opens.fetch_add(1, Relaxed) == 0 {
            return Err("device busy".into());
        }
        open()
    });
    config.offline_drain = true;
    let cancel = Cancel::new();
    let (tx, events) = mpsc::sync_channel(EVENT_CAPACITY);
    let tx = EventSender {
        tx,
        live: None,
        progress: &session.progress,
        lower: false,
    };
    let vfo = |item| match item {
        DeliveryItem::Event(SessionEvent::VfoState(state)) => state,
        _ => panic!("expected VFO state"),
    };
    let next = || vfo(events.recv_timeout(TIMEOUT).unwrap());
    thread::scope(|scope| {
        let mut runtime = monitor::Runtime::start(config, scope, tx.clone(), &cancel);
        let mut listen = |runtime: &mut monitor::Runtime, revision| {
            control.listen(revision, true, plan);
            runtime
                .commands(&mut *session.source, &[], &cancel, &tx, |_| Ok(()))
                .unwrap();
            assert_eq!(next().phase, "tuning");
            runtime.block(Arc::new(block(0)), info, false, &cancel);
        };
        listen(&mut runtime, 1);
        let failed = next();
        assert_eq!(failed.phase, "audioUnavailable");
        assert_eq!(failed.error.as_deref(), Some("device busy"));
        for epoch in 1..=2 {
            runtime.gap(&tx).unwrap();
            // Exceed the offline tap capacity so the worker processes post-gap IQ.
            for n in 0..16 {
                runtime.block(Arc::new(block(n)), info, false, &cancel);
            }
            let updates: Vec<_> = events.try_iter().map(vfo).collect();
            let latest = updates.last().unwrap();
            assert_eq!((latest.revision, latest.rf_epoch), (1, epoch));
            assert_eq!(latest.phase, failed.phase);
            assert_eq!(latest.error, failed.error);
            assert_eq!(
                updates.iter().filter(|s| s.phase == failed.phase).count(),
                1
            );
            assert_eq!(attempts.load(Relaxed), 1);
        }
        listen(&mut runtime, 2);
        assert_eq!(next().phase, "listening");
        let playing = next();
        assert_eq!((playing.revision, playing.rf_epoch), (2, 2));
        assert_eq!(playing.phase, "listening");
        assert!(playing.error.is_none());
        assert!(playing.audio_stats.unwrap().observed_frames > 0);
        assert_eq!(attempts.load(Relaxed), 2);
    });
}

#[test]
fn disconnect_after_gap_and_disable_discards_held_audio() {
    check_disconnect_after_gap(false);
}

#[test]
fn failed_write_after_gap_and_disable_discards_held_audio() {
    check_disconnect_after_gap(true);
}

fn check_disconnect_after_gap(fail_write: bool) {
    let (entered, waiting) = mpsc::channel();
    let (release, held) = mpsc::channel();
    let (drained, output) = mpsc::channel();
    let mut sink = Some(held_sink(entered, held, drained, fail_write));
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
        sink: Box::new(move || Ok(sink.take().unwrap())),
        observer: Box::new(|_, _, _, _, _| {}),
        offline_drain: false,
    };
    let cancel = Cancel::new();
    let progress = SessionProgress::new(&[]);
    let (tx, _events) = mpsc::sync_channel(32);
    let tx = EventSender {
        lower: false,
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
        runtime.block(
            Arc::new(IqBlock {
                first_index: 0,
                samples: tone(),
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

#[test]
fn capture_panic_releases_an_idle_decoder() {
    without_rescue(|cancel| {
        let source = Source {
            live: false,
            read: |_: &Cancel| panic!("capture fault"),
        };
        let (session, _) = setup(source, MonitorControl::default());
        let error = session.run_events(cancel, |_| {}, None).unwrap_err();
        assert_eq!(error.to_string(), "capture worker panicked");
    });
}

fn waiting_source() -> (impl IqSource, mpsc::Receiver<()>) {
    let (reading, waiting) = mpsc::channel();
    let mut first = Some(block(0));
    let source = Source {
        live: true,
        read: move |cancel: &Cancel| {
            if let Some(block) = first.take() {
                return Ok(Some(block));
            }
            reading.send(())?;
            while !cancel.is_cancelled() {
                thread::yield_now();
            }
            Ok(None)
        },
    };
    (source, waiting)
}

#[test]
fn subscriber_panic_interrupts_a_live_source_waiting_for_data() {
    without_rescue(|cancel| {
        let (source, waiting) = waiting_source();
        let (session, _) = setup(source, MonitorControl::default());
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            session.run_events(
                cancel,
                |_| {
                    waiting.recv_timeout(TIMEOUT).unwrap();
                    panic!("subscriber fault");
                },
                None,
            )
        }));
        let panic = result.expect_err("subscriber panic was swallowed");
        assert_eq!(panic.downcast_ref::<&str>(), Some(&"subscriber fault"));
    });
}

#[test]
fn spectrum_panic_interrupts_a_live_source_waiting_for_data() {
    without_rescue(|cancel| {
        let (source, waiting) = waiting_source();
        let (session, mut monitor) = setup(source, MonitorControl::default());
        monitor.observer = Box::new(move |_, _, _, _, _| {
            waiting.recv_timeout(TIMEOUT).unwrap();
            panic!("scope fault");
        });
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            session.run_monitored(cancel, |_| {}, monitor)
        }));
        assert!(result.is_err());
        assert!(cancel.is_cancelled());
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
        tune_back_error: Option<&'static str>,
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
            if self.epoch == 1
                && let Some(error) = self.tune_back_error
            {
                assert_eq!(hz, CENTER);
                return Err(error.into());
            }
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
        check_retune(mode, segments, None, expected);
    }

    fn check_retune(
        mode: Mode,
        segments: [(CentreProvenance, usize); 2],
        tune_back_error: Option<&'static str>,
        expected: &[u64],
    ) {
        let start = match mode {
            Mode::Ft4 => datetime!(2026-12-04 12:00:07.5 UTC),
            Mode::Ft8 | Mode::Js8Turbo => datetime!(2026-12-04 12:00 UTC),
            _ => unreachable!(),
        };
        let control = MonitorControl::default();
        let source = Radio {
            control: control.clone(),
            start,
            segments,
            tune_back_error,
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
                decoder: mode.decoder_name().into(),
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
                        assert!(!record.lower_sideband);
                        assert_eq!(record.provenance, Provenance::Live);
                        if mode == Mode::Js8Turbo {
                            assert_eq!(record.message, "TAIL");
                            assert!(record.js8.unwrap().complete);
                        }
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
        // Neither segment reaches EOF before its off-edge Listen command.
        assert_eq!(
            error.to_string(),
            tune_back_error.unwrap_or("live IQ source disconnected")
        );
        assert_eq!(tuned_back, tune_back_error.is_none());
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

    #[test]
    fn ft4_retains_the_second_slot_and_reports_the_failed_return_tune() {
        check_retune(
            Mode::Ft4,
            [(Verified, 90_000); 2],
            Some("receiver failed to tune back"),
            &[0, 1],
        );
    }

    #[test]
    fn js8_retains_only_complete_verified_slots() {
        use std::{env, process::Command};

        // Helper qualification is cached for the life of the process.
        if env::var_os("TDIGI_TEST_LISTEN_JS8").is_none() {
            let helper =
                Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/listen-retune-js8.sh");
            let result = Command::new(env::current_exe().unwrap())
                .args([
                    "--exact",
                    "session::monitor_tests::listen_retune::js8_retains_only_complete_verified_slots",
                ])
                .env("TDIGI_TEST_LISTEN_JS8", "1")
                .env("TDIGI_JS8", &helper)
                .env("TDIGI_JS8_TEXT", &helper)
                .output()
                .unwrap();
            assert!(result.status.success(), "{result:?}");
            assert!(
                String::from_utf8_lossy(&result.stdout).contains("1 passed"),
                "{result:?}"
            );
            return;
        }

        let mode = Mode::Js8Turbo;
        let full = mode.frames_per_slot();
        check(mode, [(Verified, full), (Verified, full - 1)], &[0]);
        check(mode, [(Requested, full), (Verified, full)], &[1]);
    }
}
