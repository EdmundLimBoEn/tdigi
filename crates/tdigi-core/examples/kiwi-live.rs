//! Manual 20 m check. Run only with permission to use the supplied receiver.
use std::{path::PathBuf, time::Duration};
use tdigi_core::{
    Cancel, Result, Session,
    settings::Settings,
    source::{
        IqSource,
        kiwi::{KiwiIqConfig, KiwiIqSource},
    },
};

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let url = args.next().ok_or("usage: kiwi-live RECEIVER [JT9]")?;
    let decoder = PathBuf::from(args.next().unwrap_or_else(|| "jt9".into()));
    let cancel = Cancel::new();
    let settings = Settings::default();
    let js8 = tdigi_core::js8::available();
    let (dial_hz, _) = settings.kiwi_slices(20, None, 12_000, js8)?;
    let mut source = KiwiIqSource::connect(
        KiwiIqConfig {
            url,
            password: None,
            callsign: String::new(),
            dial_hz,
            low_cut_hz: -5000,
            high_cut_hz: 5000,
            opted_in: true,
        },
        &cancel,
    )?;
    let (center, slices) = settings.kiwi_slices(20, None, source.info().rate_hz, js8)?;
    if center != source.info().rf_center_hz {
        source.set_rx_center(center, &cancel)?;
    }
    eprintln!("IQ {:?} {slices:?}", source.info());
    let session = Session::new_multi(Box::new(source), &slices, &decoder)?;
    let stop = cancel.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(85));
        stop.cancel();
    });
    let stats = session.run_with_diagnostics(&cancel, |d| println!("{d}"), |e| eprintln!("{e}"))?;
    eprintln!("{stats:?}");
    Ok(())
}
