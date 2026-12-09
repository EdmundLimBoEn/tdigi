pub mod adif;
pub mod awards;
pub mod bands;
pub mod civ;
pub mod config;
pub mod cw;
pub mod decoder;
mod decoder_process;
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
