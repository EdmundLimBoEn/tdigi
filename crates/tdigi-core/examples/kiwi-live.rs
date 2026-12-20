//! Manual 20 m check. Run only with permission to use the supplied receivers.
//! Comma-separated addresses select digital, CW and RTTY slices, respectively.
use std::{path::PathBuf, time::Duration};
use tdigi_core::{
    Cancel, Result,
    decoder::{Depth, Mode},
    settings::Settings,
    source::{
        kiwi::KiwiIqConfig,
        multi_kiwi::{MultiKiwiEvent, MultiKiwiSource, SlicePlan},
    },
};

fn main() -> Result<()> {
    let mut args: Vec<_> = std::env::args().skip(1).collect();
    let allow_shared = args.iter().any(|arg| arg == "--allow-shared");
    args.retain(|arg| arg != "--allow-shared");
    let urls = args
        .first()
        .ok_or("usage: kiwi-live RECEIVER[,RECEIVER[,RECEIVER]] [JT9] [--allow-shared]")?;
    let decoder = PathBuf::from(args.get(1).map_or("jt9", String::as_str));
    let cancel = Cancel::new();
    let settings = Settings::default();
    let plans = urls
        .split(',')
        .enumerate()
        .map(|(id, url)| {
            let focus = match id {
                0 => None,
                1 => Some(Mode::Cw),
                _ => Some(Mode::Rtty),
            };
            let (dial_hz, slices) =
                settings.kiwi_slices(20, focus, 12_000, tdigi_core::js8::available())?;
            Ok(SlicePlan {
                receiver: KiwiIqConfig {
                    url: url.into(),
                    password: None,
                    callsign: String::new(),
                    dial_hz,
                    low_cut_hz: -5000,
                    high_cut_hz: 5000,
                    opted_in: true,
                },
                slices,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    let source = MultiKiwiSource::new(plans, allow_shared)?;
    let stop = cancel.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(85));
        stop.cancel();
    });
    let stats = source.run(&cancel, 1, &decoder, Depth::Normal, |event| match event {
        MultiKiwiEvent::Status(status) => eprintln!("{status:?}"),
        MultiKiwiEvent::Session(event) => println!("{event:?}"),
        MultiKiwiEvent::Spectrum { .. } | MultiKiwiEvent::ReceiverEnded { .. } => {}
    })?;
    eprintln!("{stats:?}");
    Ok(())
}
