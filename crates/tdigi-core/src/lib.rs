pub mod adif;
pub mod awards;
pub mod bands;
pub mod callsigns;
pub mod civ;
pub mod cluster;
pub mod config;
pub mod cw;
pub mod decoder;
mod decoder_process;
pub mod dx_info;
pub mod dxcc;
pub mod js8;
pub mod listen;
pub mod logbook;
pub mod qrz;
pub mod radio;
pub mod recording;
pub mod regular_file;
pub mod reporter;
pub mod session;
pub mod settings;
pub mod slice;
pub mod slot;
pub mod source;
pub mod spectrum;
#[cfg(all(test, unix))]
#[path = "../../test-support/script.rs"]
mod test_script;
pub mod text;
pub mod transmit;
pub mod wsjt_udp;

pub use decoder::Decode;
pub use session::{Session, SessionStats};

use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

pub type Error = Box<dyn std::error::Error + Send + Sync>;
pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug)]
pub struct Cancelled;

impl std::fmt::Display for Cancelled {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("cancelled by operator")
    }
}

impl std::error::Error for Cancelled {}

/// A one-way loss signal for one input channel or tracked dial.
/// A new connection or dial gets a fresh signal.
#[derive(Clone)]
pub struct CaptureLoss(Arc<CaptureState>);

struct CaptureState {
    start: Instant,
    // Nanoseconds since start. Untimed sources leave this at MAX. Zero is
    // terminal, including when an error races an incoming audio callback.
    deadline: AtomicU64,
}

impl Default for CaptureLoss {
    fn default() -> Self {
        Self(Arc::new(CaptureState {
            start: Instant::now(),
            deadline: AtomicU64::new(u64::MAX),
        }))
    }
}

impl CaptureLoss {
    pub fn report(&self) {
        self.0.deadline.store(0, Ordering::Release);
    }

    pub fn is_reported(&self) -> bool {
        self.check_at(Instant::now(), None)
    }

    // Check the old deadline before renewing. A resumed stream must not
    // revive a queued job, even if nobody polled during the interruption.
    fn check_at(&self, at: Instant, renew_for: Option<Duration>) -> bool {
        let elapsed = at.saturating_duration_since(self.0.start);
        let mut deadline = self.0.deadline.load(Ordering::Acquire);
        loop {
            if deadline == 0 {
                return true;
            }
            let next = if elapsed.as_nanos() >= u128::from(deadline) {
                0
            } else if let Some(interval) = renew_for {
                u64::try_from((elapsed + interval).as_nanos()).unwrap_or(u64::MAX)
            } else {
                return false;
            };
            match self.0.deadline.compare_exchange(
                deadline,
                next,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => return next == 0,
                Err(actual) => deadline = actual,
            }
        }
    }
}

#[derive(Default)]
struct CancelState {
    capture_losses: Box<[CaptureLoss]>,
    cancelled: AtomicBool,
    parent: Option<Arc<CancelState>>,
}

#[derive(Clone, Default)]
pub struct Cancel(Arc<CancelState>);

// A scoped join cannot report a panic until every peer has exited. Cancel
// while unwinding, before a producer or consumer can strand the other.
struct CancelOnPanic<'a>(&'a Cancel);

impl Drop for CancelOnPanic<'_> {
    fn drop(&mut self) {
        if std::thread::panicking() {
            self.0.cancel();
        }
    }
}

impl Cancel {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn cancel(&self) {
        self.0.cancelled.store(true, Ordering::Relaxed);
    }

    /// Parent cancellation propagates to the child, not the other way around.
    pub fn child(&self) -> Self {
        self.child_with_capture_losses(Vec::new())
    }

    fn child_with_capture_losses(&self, losses: Vec<CaptureLoss>) -> Self {
        Self(Arc::new(CancelState {
            capture_losses: losses.into_boxed_slice(),
            cancelled: AtomicBool::new(false),
            parent: Some(self.0.clone()),
        }))
    }

    pub fn is_cancelled(&self) -> bool {
        let mut state = Some(&*self.0);
        while let Some(current) = state {
            if current.cancelled.load(Ordering::Relaxed)
                || current.capture_losses.iter().any(CaptureLoss::is_reported)
            {
                return true;
            }
            state = current.parent.as_deref();
        }
        false
    }
}

#[cfg(test)]
mod cancel_tests {
    use super::*;
    use std::{sync::mpsc, thread, time::Duration};

    // A regression can strand a scoped thread, so the timeout must be outside
    // the scope that joins it. Only the failure path needs the rescue signal.
    pub(super) fn without_rescue(run: impl FnOnce(&Cancel)) {
        let cancel = Cancel::new();
        thread::scope(|scope| {
            let (done, wait) = mpsc::channel();
            let rescue = cancel.clone();
            let watchdog = scope.spawn(move || {
                if matches!(
                    wait.recv_timeout(Duration::from_secs(10)),
                    Err(mpsc::RecvTimeoutError::Timeout)
                ) {
                    rescue.cancel();
                    panic!("session required external cancellation");
                }
            });
            run(&cancel);
            let _ = done.send(());
            watchdog.join().unwrap();
        });
    }

    #[test]
    fn capture_activity_expires_in_flight_jobs_without_cancelling_the_receiver() {
        let parent = Cancel::new();
        let loss = CaptureLoss::default();
        let job = parent.child_with_capture_losses(vec![loss.clone()]).child();
        let interval = Duration::from_secs(5);
        let start = loss.0.start;
        let first = start + Duration::from_secs(1);
        let second = first + Duration::from_secs(4);
        loss.check_at(first, Some(interval));
        loss.check_at(second, Some(interval));
        assert!(!loss.check_at(second + interval - Duration::from_nanos(1), None));
        assert!(loss.check_at(second + interval, None));
        assert!(job.is_cancelled());
        loss.check_at(second + interval + Duration::from_secs(1), Some(interval));
        assert!(parent.child_with_capture_losses(vec![loss]).is_cancelled());
        assert!(!parent.is_cancelled());
    }

    #[test]
    fn capture_activity_cannot_revive_a_missed_deadline_or_an_explicit_failure() {
        for failed in [false, true] {
            let parent = Cancel::new();
            let loss = CaptureLoss::default();
            let job = parent.child_with_capture_losses(vec![loss.clone()]);
            let interval = Duration::from_secs(5);
            let start = loss.0.start;
            loss.check_at(start, Some(interval));
            let gap = if failed {
                loss.report();
                Duration::from_millis(1)
            } else {
                interval
            };
            loss.check_at(start + gap, Some(interval));
            assert!(job.is_cancelled());
        }

        let untimed = CaptureLoss::default();
        assert!(!untimed.check_at(untimed.0.start + Duration::from_secs(600), None));
    }

    #[test]
    fn child_cancellation_is_isolated_and_parent_cancellation_propagates() {
        let parent = Cancel::new();
        let first = parent.child();
        let grandchild = first.child();
        let second = parent.child();
        first.cancel();
        assert!(first.is_cancelled() && grandchild.is_cancelled());
        assert!(!parent.is_cancelled() && !second.is_cancelled());
        parent.cancel();
        assert!(second.is_cancelled());
    }
}
