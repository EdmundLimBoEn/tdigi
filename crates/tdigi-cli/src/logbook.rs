use std::{io::Write, path::PathBuf};
use tdigi_core::{
    Result, adif,
    logbook::{Fields, Logbook},
};

#[derive(clap::Subcommand)]
pub enum Command {
    /// List contacts as JSON, newest additions first. Search any field.
    #[command(visible_alias = "search")]
    List {
        #[arg(default_value = "")]
        query: String,
        #[arg(long, default_value_t = 0)]
        offset: usize,
        #[arg(long, default_value_t = 100)]
        limit: usize,
    },
    /// Import ADIF, skipping duplicates and SWL reports.
    Import {
        file: PathBuf,
        /// Validate and count duplicates without saving.
        #[arg(long)]
        check: bool,
    },
    /// Edit a contact using ADIF FIELD=value pairs. FIELD= clears an optional value.
    Edit {
        id: i64,
        revision: i64,
        #[arg(required = true)]
        changes: Vec<String>,
    },
    /// Delete a local contact by ID and revision from list.
    Delete { id: i64, revision: i64 },
    /// Export all contacts to a new ADIF file.
    Export { file: PathBuf },
    /// Save a complete SQLite snapshot to a new file.
    Backup { file: PathBuf },
}

pub fn run(command: Command) -> Result<()> {
    let mut log = Logbook::open()?;
    let mut out = std::io::stdout().lock();
    match command {
        Command::List {
            query,
            offset,
            limit,
        } => {
            serde_json::to_writer(&mut out, &log.search(&query, offset, limit)?)?;
            writeln!(out)?;
        }
        Command::Import { file, check } => {
            let summary = log.import(&adif::read_file(&file)?, check)?;
            writeln!(
                out,
                "{} {} · {} duplicates · {} SWL",
                summary.added,
                if check { "new (check only)" } else { "added" },
                summary.duplicates,
                summary.skipped
            )?;
        }
        Command::Edit {
            id,
            revision,
            changes,
        } => {
            let mut patch = Fields::new();
            for change in changes {
                let (name, value) = change.split_once('=').ok_or("Expected FIELD=value.")?;
                if patch
                    .insert(name.to_ascii_uppercase(), value.into())
                    .is_some()
                {
                    return Err("Repeated field.".into());
                }
            }
            log.change(id, revision, Some(patch))?;
        }
        Command::Delete { id, revision } => log.change(id, revision, None)?,
        Command::Backup { file } => log.backup(&file)?,
        Command::Export { file } => {
            let n = log.export(&file)?;
            if n > 0 {
                writeln!(
                    out,
                    "Replaced non-ASCII text with ? in {n} fields. Use backup to retain all text."
                )?;
            }
        }
    }
    Ok(())
}
