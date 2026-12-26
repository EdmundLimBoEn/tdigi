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
pub mod reporter;
pub mod session;
pub mod settings;
pub mod slice;
pub mod slot;
pub mod source;
pub mod spectrum;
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

/// A one-way capture failure shared by the device callback and its receivers.
/// A new device connection gets a fresh signal.
#[derive(Clone, Default)]
pub struct CaptureLoss(Arc<AtomicBool>);

impl CaptureLoss {
    pub fn report(&self) {
        self.0.store(true, Ordering::Release);
    }

    pub fn is_reported(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
}

#[derive(Default)]
struct CancelState {
    capture_loss: Option<CaptureLoss>,
    cancelled: AtomicBool,
    parent: Option<Arc<CancelState>>,
}

#[derive(Clone, Default)]
pub struct Cancel(Arc<CancelState>);

impl Cancel {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn cancel(&self) {
        self.0.cancelled.store(true, Ordering::Relaxed);
    }

    /// Parent cancellation propagates to the child, not the other way around.
    pub fn child(&self) -> Self {
        self.child_with_capture_loss(None)
    }

    fn child_with_capture_loss(&self, capture_loss: Option<CaptureLoss>) -> Self {
        Self(Arc::new(CancelState {
            capture_loss,
            cancelled: AtomicBool::new(false),
            parent: Some(self.0.clone()),
        }))
    }

    pub fn is_cancelled(&self) -> bool {
        let mut state = Some(&*self.0);
        while let Some(current) = state {
            if current.cancelled.load(Ordering::Relaxed)
                || current
                    .capture_loss
                    .as_ref()
                    .is_some_and(CaptureLoss::is_reported)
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
