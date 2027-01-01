use crate::{Console, diagnostic};
use std::{fs::OpenOptions, io::BufWriter, path::PathBuf};
use tdigi_core::{
    Result,
    settings::Settings,
    transmit::digital::{Profile, Request},
};

#[derive(clap::Args)]
pub struct Args {
    #[arg(long)]
    settings: PathBuf,
    /// js8, js8-fast, js8-turbo, js8-slow, rtty, olivia-8-250, olivia-8-500, olivia-16-500 or olivia-32-1000
    #[arg(long)]
    mode: Profile,
    #[arg(long)]
    dial_hz: i64,
    #[arg(long)]
    message: String,
    /// Last received JS8 frame in RFC 3339 UTC. Reply in the opposite period.
    #[arg(long)]
    reply_to_utc: Option<String>,
    /// Maximum continuous transmission including idle and FEC padding
    #[arg(long, default_value_t = 45)]
    max_seconds: u8,
    /// Write verified 12 kHz mono PCM to a new WAV file
    #[arg(long, required_unless_present = "simulate")]
    wav: Option<PathBuf>,
    /// Send through in-memory loopback only
    #[arg(long, requires = "arm")]
    simulate: bool,
    /// Confirm licence coverage and arm one simulated message
    #[arg(long, requires = "simulate")]
    arm: bool,
}

impl Args {
    pub fn run(self, console: &Console) -> Result<()> {
        console.install_interrupt_handler()?;
        let cancel = console.session_cancel();
        let settings = Settings::load(&self.settings, true)?;
        let request = Request {
            profile: self.mode,
            message: self.message,
            reply_to_utc: self.reply_to_utc,
            dial_hz: self.dial_hz,
            max_seconds: self.max_seconds,
        };
        let wave = if self.simulate {
            request.simulate(&settings, self.arm, &cancel, |_| {
                diagnostic!(console, "Loopback ready. Press Ctrl+C to stop.");
                Ok(())
            })?
        } else {
            request.generate(&settings, &cancel)?
        };
        if let Some(path) = self.wav {
            let file = OpenOptions::new().create_new(true).write(true).open(path)?;
            wave.write_wav(BufWriter::new(file))?;
        }
        if self.simulate {
            diagnostic!(console, "Loopback audio captured and PTT released.");
        }
        diagnostic!(console, "Decoded {}", wave.decoded);
        Ok(())
    }
}
