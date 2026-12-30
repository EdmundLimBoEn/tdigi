use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

fn main() -> tdigi_ic7760_iq::Result<()> {
    let stop = Arc::new(AtomicBool::new(false));
    let signal = stop.clone();
    ctrlc::set_handler(move || signal.store(true, Ordering::Release))?;
    tdigi_ic7760_iq::probe(&mut std::io::stdout().lock(), || {
        stop.load(Ordering::Acquire)
    })
}
