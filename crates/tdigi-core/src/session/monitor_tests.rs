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
        let (release_decoder, gate) = mpsc::channel();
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
                    release_decoder.send(()).unwrap();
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
        let mut expected = plan;
        if mute {
            stale.volume = 0.0;
            expected.volume = 0.0;
        }
        let silence = || control.listen_at(1, mute, stale, 0, None);
        let change_band = |runtime: &mut monitor::Runtime| {
            runtime.begin_band(CENTER, &tx).unwrap();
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
            Transition::Band => {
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
fn disconnect_after_gap_and_disable_discards_held_audio() {
    let (entered, waiting) = mpsc::channel();
    let (release, held) = mpsc::channel();
    let (drained, output) = mpsc::channel();
    let mut sink = Some(held_sink(entered, held, drained, false));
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
