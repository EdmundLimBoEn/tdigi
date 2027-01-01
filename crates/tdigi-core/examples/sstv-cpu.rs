//! Replay 60 seconds of deterministic 192 kHz IQ without file I/O.
use num_complex::Complex32;
use tdigi_core::{
    Cancel, Result, Session,
    config::Slice,
    decoder::Mode,
    source::{IqBlock, IqSource, SourceInfo},
};
use time::OffsetDateTime;
struct Input(u64, Vec<Complex32>);
impl IqSource for Input {
    fn info(&self) -> SourceInfo {
        SourceInfo {
            rate_hz: 192000,
            rf_center_hz: 14_200_000,
            start_utc: OffsetDateTime::UNIX_EPOCH,
        }
    }
    fn read_block(&mut self, _: &Cancel) -> Result<Option<IqBlock>> {
        if self.0 >= 60 * 192000 {
            return Ok(None);
        }
        let first_index = self.0;
        self.0 += self.1.len() as u64;
        Ok(Some(IqBlock {
            first_index,
            samples: self.1.clone(),
        }))
    }
}
fn main() -> Result<()> {
    let mut seed = 1234_u32;
    let mut noise = || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        seed as i32 as f32 / i32::MAX as f32
    };
    let input = Input(
        0,
        (0..9600)
            .map(|_| Complex32::new(noise(), noise()))
            .collect(),
    );
    let mut modes = vec![(Mode::Cw, -40000), (Mode::Rtty, -20000)];
    if std::env::args().any(|arg| arg == "--sstv") {
        modes.push((Mode::Sstv, 30000));
    }
    let slices: Vec<_> = modes
        .into_iter()
        .map(|(mode, offset_hz)| Slice {
            name: mode.to_string(),
            decoder: mode.decoder_name().into(),
            mode,
            offset_hz,
        })
        .collect();
    let session = Session::new_multi(Box::new(input), &slices, "jt9".as_ref())?;
    let stats = session.run_events(
        &Cancel::new(),
        |event| {
            std::hint::black_box(event);
        },
        None,
    )?;
    eprintln!("{stats:?}");
    Ok(())
}
