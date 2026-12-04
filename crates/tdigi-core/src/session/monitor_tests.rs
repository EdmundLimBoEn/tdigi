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
            let next = block(reads);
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
    assert_eq!(stats.captured_samples, (count * BLOCK) as u64);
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
        Some(dir.path().join("absent-jt9")),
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
                    assert!(error.contains("absent-jt9"));
                    rejected = true;
                }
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
