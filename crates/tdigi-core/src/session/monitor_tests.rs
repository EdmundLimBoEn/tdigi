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

#[cfg(unix)]
#[test]
fn stop_during_band_probe_does_not_reject_the_request_or_change_epoch() {
    use std::{fs, os::unix::fs::PermissionsExt, time::Instant};

    let dir = tempfile::tempdir().unwrap();
    let decoder = dir.path().join("slow-jt9");
    let ready = decoder.with_extension("ready");
    fs::write(&decoder, "#!/bin/sh\n: > \"$0.ready\"\nexec sleep 30\n").unwrap();
    fs::set_permissions(&decoder, fs::Permissions::from_mode(0o755)).unwrap();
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
