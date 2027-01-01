use crate::output::{Console, DecodeOutput, diagnostic};
use std::{io::Write, path::PathBuf};
use tdigi_core::{
    Result, adif,
    grind::{Options, sim},
};

#[derive(clap::Args)]
#[command(group(clap::ArgGroup::new("operation").required(true).args(["simulate","supervised"])))]
pub struct Args {
    /// Run accelerated loopback only. STOP with Ctrl-C. No radio, audio devices or uploads.
    #[arg(long)]
    simulate: bool,
    /// Open the supervised desktop panel. Each live send requires local licence confirmation and Arm.
    #[arg(long)]
    supervised: bool,
    /// Patched jt9 with --tdigi-tx-wave support.
    #[arg(long, default_value = "jt9", conflicts_with = "supervised")]
    jt9: PathBuf,
    /// Create a separate SIM-only ADIF file.
    #[arg(long, conflicts_with = "supervised")]
    adif: Option<PathBuf>,
    /// Reply only to directed calls.
    #[arg(long)]
    auto_reply: bool,
    /// Call CQ on an idle band.
    #[arg(long)]
    idle_cq: bool,
    /// Choose the period for our own idle CQ. By default use the quieter period.
    #[arg(long,requires="idle_cq",value_parser=["even","odd"])]
    cq_period: Option<String>,
    /// FT8 only (20 m in simulation).
    #[arg(long, conflicts_with = "ft4")]
    ft8: bool,
    /// FT4 only (40 m in simulation).
    #[arg(long)]
    ft4: bool,
    /// Stop after this many contacts. Zero removes this limit in simulation.
    #[arg(long, default_value_t = 5)]
    max_qsos: u32,
    /// Wall time limit. Zero removes this limit in simulation.
    #[arg(long, default_value_t = 900)]
    seconds: u32,
    /// Consecutive non-advancing replies before giving up.
    #[arg(long, default_value_t = 3)]
    repeats: u16,
    /// Addressed TX and reply slots without progress.
    #[arg(long, default_value_t = 6)]
    slots: u16,
    /// Skip a failed partner on this band and mode for this long.
    #[arg(long, default_value_t = 10)]
    cooldown_minutes: u16,
}

impl Args {
    pub fn run(self, console: &Console) -> Result<()> {
        let options = Options {
            ft8: !self.ft4,
            ft4: !self.ft8,
            auto_reply: self.auto_reply,
            idle_cq: self.idle_cq,
            cq_odd: self.cq_period.map(|p| p == "odd"),
            max_qsos: self.max_qsos,
            seconds: self.seconds,
            repeats: self.repeats,
            slots: self.slots,
            cooldown_minutes: self.cooldown_minutes,
        };
        options.validate(self.simulate)?;
        if self.supervised {
            let path = std::env::current_exe()?
                .with_file_name(format!("tdigi-desktop{}", std::env::consts::EXE_SUFFIX));
            if !path.is_file() {
                return Err("Supervised operation requires tdigi-desktop beside tdigi.".into());
            }
            let mut desktop = std::process::Command::new(path);
            // A console interrupt must not kill the desktop mid-release.
            #[cfg(unix)]
            std::os::unix::process::CommandExt::process_group(&mut desktop, 0);
            #[cfg(windows)]
            std::os::windows::process::CommandExt::creation_flags(&mut desktop, 0x0000_0200);
            if !desktop
                .arg("--grind-panel")
                .arg(serde_json::to_string(&options)?)
                .status()?
                .success()
            {
                return Err("Supervised desktop session failed.".into());
            }
            return Ok(());
        }
        console.install_interrupt_handler()?;
        let cancel = console.session_cancel();
        diagnostic!(console, "Experimental Grind · SIM only · STOP with Ctrl-C");
        let mut log = self.adif.map(std::fs::File::create_new).transpose()?;
        if let Some(file) = log.as_mut() {
            file.write_all(adif::header("TDIGI", env!("CARGO_PKG_VERSION")).as_bytes())?;
        }
        let mut output = DecodeOutput::new(console);
        let result = sim::run(&self.jt9, options, &cancel, |event| {
            if let (Some(file), Some(qso)) = (log.as_mut(), event.log.as_ref()) {
                writeln!(file, "{}", qso.qrz_record()?)?;
            }
            output.line(Ok(serde_json::to_string(&event)?));
            Ok(())
        });
        output.finish(result)
    }
}
