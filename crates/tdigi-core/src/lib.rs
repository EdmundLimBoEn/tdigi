pub mod adif;
pub mod awards;
pub mod bands;
pub mod civ;
pub mod config;
pub mod cw;
pub mod decoder;
mod decoder_process;
pub mod dx_info;
pub mod dxcc;
pub mod js8;
pub mod listen;
pub mod radio;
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

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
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

#[derive(Default)]
struct CancelState {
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
        Self(Arc::new(CancelState {
            cancelled: AtomicBool::new(false),
            parent: Some(self.0.clone()),
        }))
    }

    pub fn is_cancelled(&self) -> bool {
        let mut state = Some(&*self.0);
        while let Some(current) = state {
            if current.cancelled.load(Ordering::Relaxed) {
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
