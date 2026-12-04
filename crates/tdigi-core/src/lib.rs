pub mod decoder;
pub mod session;
pub mod slice;
pub mod slot;
pub mod source;
pub mod wsjt_udp;

pub use decoder::Decode;
pub use session::{Session, SessionStats};

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

pub type Error = Box<dyn std::error::Error + Send + Sync>;
pub type Result<T> = std::result::Result<T, Error>;

#[derive(Clone, Default)]
pub struct Cancel(Arc<AtomicBool>);

impl Cancel {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn cancel(&self) {
        self.0.store(true, Ordering::Relaxed);
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}
