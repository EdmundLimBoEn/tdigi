use std::{fs, io::Write, path::PathBuf};
use tdigi_core::{
    Result,
    qrz::{self, Outbox},
    settings::Settings,
    wsjt_udp::logged::LoggedQso,
};

#[derive(clap::Subcommand)]
pub enum Command {
    /// Check the saved API key and show the selected logbook.
    Status,
    /// Submit all contacts in an ADIF file, skipping previous successes.
    Upload { adif_file: PathBuf },
    /// List pending contacts or immediately retry them.
    Outbox {
        #[arg(long)]
        retry: bool,
    },
}

pub fn run(command: Command) -> Result<()> {
    let mut out = std::io::stdout().lock();
    if matches!(command, Command::Status) {
        writeln!(out, "{}", qrz::test_key(None)?)?;
        return Ok(());
    }
    let mut queue = Outbox::open()?;
    let mut failed = false;
    match command {
        Command::Status => unreachable!(),
        Command::Upload { adif_file } => {
            let mut ids = queue.enqueue(&tdigi_core::adif::read_file(&adif_file)?)?;
            ids.sort_unstable();
            ids.dedup();
            let mut client = qrz::Client::new().map_err(qrz::message)?;
            for id in ids {
                match queue.send(&mut client, Some(id)) {
                    Ok(true) => writeln!(out, "{id} uploaded")?,
                    Ok(false) => writeln!(out, "{id} already uploaded")?,
                    Err(error) => {
                        writeln!(out, "{id} failed: {error}")?;
                        failed = true;
                    }
                }
            }
        }
        Command::Outbox { retry } => {
            if retry {
                queue.retry()?;
                let mut client = qrz::Client::new().map_err(qrz::message)?;
                for item in queue.list(None)? {
                    if queue.send(&mut client, Some(item.id)).is_err() {
                        failed = true;
                    }
                }
            }
            for item in queue.list(None)? {
                writeln!(
                    out,
                    "{} {} {} {} {} {}",
                    item.call,
                    item.date,
                    item.time,
                    item.band,
                    item.state,
                    item.reason.unwrap_or_default()
                )?;
            }
        }
    }
    if failed {
        return Err("QRZ uploads remain in the outbox.".into());
    }
    Ok(())
}

pub fn log(settings: PathBuf, contact: PathBuf, logbook: PathBuf) -> Result<()> {
    let settings = Settings::load(&settings, true)?;
    let mut qso: LoggedQso = serde_json::from_reader(fs::File::open(contact)?)?;
    if qso.my_call.trim().is_empty() {
        qso.my_call = settings.station.call;
    }
    if qso.my_grid.trim().is_empty() {
        qso.my_grid = settings.station.grid;
    }
    qso.validate()?;
    let mut file = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(logbook)?;
    let adif = qso.adif(env!("CARGO_PKG_VERSION"));
    writeln!(file, "{}", adif.split_once("<EOH>").unwrap().1.trim())?;
    file.sync_all()?;
    if settings.reporting.qrz_upload {
        Outbox::log(&qso, true)?;
    }
    Ok(())
}
