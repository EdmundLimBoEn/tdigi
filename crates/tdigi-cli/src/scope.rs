use std::{
    io::{self, Write},
    time::{Duration, Instant},
};
use tdigi_core::{
    Cancel, Result,
    radio::{
        ic7760::{self, Ic7760, SerialTransport, SharedRadio, scope::ScopeStream},
        interfaces::ReceiverId,
    },
};

#[derive(clap::Args)]
pub struct Args {
    #[arg(long, value_parser = ["ic7760"])]
    radio: String,
    /// Controller USB CI-V serial device (virtual port A by default).
    #[arg(long)]
    port: String,
    /// Emit one JSON object per sweep, with 689 raw display levels (0–200).
    #[arg(long)]
    json: bool,
}

impl Args {
    pub fn run(self) -> Result<()> {
        let cancel = Cancel::new();
        let stop = cancel.clone();
        ctrlc::set_handler(move || stop.cancel())?;
        let serial = SerialTransport::open_scope(&self.port, 19_200)?;
        let radio = SharedRadio::new(Ic7760::new(serial, ic7760::ADDRESS));
        let mut scope = ScopeStream::start(radio, &ReceiverId(ic7760::MAIN.into()))?;
        let mut out = io::stdout().lock();
        while !cancel.is_cancelled() {
            let Some(row) = scope.next_row(Instant::now() + Duration::from_millis(100))? else {
                continue;
            };
            if self.json {
                serde_json::to_writer(&mut out, &row)?;
                writeln!(out)?;
            } else {
                let receiver = if row.receiver == 0 { "Main" } else { "Sub" };
                writeln!(
                    out,
                    "{receiver} {:?} {}..{} Hz {:?}",
                    row.mode, row.low_hz, row.high_hz, row.amplitudes
                )?;
            }
            out.flush()?;
        }
        scope.restore()
    }
}
