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
