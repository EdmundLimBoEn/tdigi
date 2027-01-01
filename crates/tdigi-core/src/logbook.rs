//! Local contacts are independent of the QRZ outbox and the award index.
use crate::{Result, adif, awards::grid_prefix, wsjt_udp::logged::LoggedQso};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::Serialize;
use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    path::{Path, PathBuf},
    time::Duration,
};
use tempfile::NamedTempFile;
use time::{Date, Time, macros::format_description};

pub type Fields = BTreeMap<String, String>;

#[derive(Debug, Serialize)]
pub struct Contact {
    pub id: i64,
    pub revision: i64,
    pub fields: Fields,
}

#[derive(Default, Debug, Serialize)]
pub struct Summary {
    pub added: usize,
    pub duplicates: usize,
    pub skipped: usize,
}

const EDITABLE: &[&str] = &[
    "CALL",
    "BAND",
    "FREQ",
    "MODE",
    "SUBMODE",
    "QSO_DATE",
    "TIME_ON",
    "QSO_DATE_OFF",
    "TIME_OFF",
    "RST_SENT",
    "RST_RCVD",
    "GRIDSQUARE",
    "MY_GRIDSQUARE",
    "STATION_CALLSIGN",
    "OPERATOR",
    "COMMENT",
    "QSL_SENT",
    "QSL_RCVD",
];

fn date(value: &str) -> Result<Date> {
    Date::parse(value, format_description!("[year][month][day]"))
        .ok()
        .filter(|d| value.len() == 8 && d.year() >= 1930)
        .ok_or_else(|| "Use a UTC date in YYYYMMDD format from 1930 onwards.".into())
}

fn clock(value: &str) -> Result<Time> {
    let format = match value.len() {
        4 => format_description!("[hour][minute]"),
        6 => format_description!("[hour][minute][second]"),
        _ => return Err("Use HHMM or HHMMSS in UTC.".into()),
    };
    Time::parse(value, format).map_err(|_| "Use HHMM or HHMMSS in UTC.".into())
}

fn normalize(fields: &mut Fields) -> Result<String> {
    fields.retain(|_, v| !v.is_empty());
    for (name, value) in fields.iter_mut() {
        if value
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\r' | '\n'))
            || (EDITABLE.contains(&name.as_str()) && value.contains(['\r', '\n']))
        {
            return Err(format!("Invalid text in {name}.").into());
        }
        if EDITABLE.contains(&name.as_str())
            && !matches!(name.as_str(), "COMMENT" | "RST_SENT" | "RST_RCVD")
        {
            *value = value.trim().to_ascii_uppercase();
            if value.is_empty() {
                return Err(format!("Blank {name}.").into());
            }
        }
        if name == "QSL_SENT" || name.ends_with("_QSL_SENT") {
            value.make_ascii_uppercase();
            if !matches!(value.as_str(), "Y" | "N" | "I" | "R" | "Q") {
                return Err("QSL sent must be Y, N, I, R or Q.".into());
            }
        }
        if name == "QSL_RCVD" || name.ends_with("_QSL_RCVD") {
            value.make_ascii_uppercase();
            if !matches!(value.as_str(), "Y" | "N" | "I" | "R" | "V") {
                return Err("QSL received must be Y, N, I or R.".into());
            }
        }
    }
    for name in ["CALL", "MODE", "QSO_DATE", "TIME_ON"] {
        if !fields.contains_key(name) {
            return Err(format!("Missing {name}.").into());
        }
    }
    for name in ["CALL", "STATION_CALLSIGN", "OPERATOR"] {
        if let Some(call) = fields.get(name)
            && !call
                .split('/')
                .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_alphanumeric()))
        {
            return Err(format!("Invalid {name}.").into());
        }
    }
    for name in ["GRIDSQUARE", "MY_GRIDSQUARE"] {
        if let Some(grid) = fields.get(name)
            && (grid.len() > 8 || grid_prefix(grid) != grid)
        {
            return Err(format!(
                "Invalid {name}. Use a 2, 4, 6 or 8 character Maidenhead locator."
            )
            .into());
        }
    }
    let on_date = date(&fields["QSO_DATE"])?;
    let on_time = clock(&fields["TIME_ON"])?;
    let off_time = fields.get("TIME_OFF").map(|s| clock(s)).transpose()?;
    if let Some(end) = fields.get("QSO_DATE_OFF") {
        let end = date(end)?;
        if end < on_date || (end == on_date && off_time.is_some_and(|t| t < on_time)) {
            return Err("End of contact precedes the start.".into());
        }
    } else if off_time.is_some_and(|t| t < on_time) {
        let next = on_date.next_day().ok_or("Invalid UTC end date.")?;
        fields.insert(
            "QSO_DATE_OFF".into(),
            next.format(format_description!("[year][month][day]"))?,
        );
    }
    if let Some(freq) = fields.get("FREQ") {
        if !freq.bytes().all(|c| c.is_ascii_digit() || c == b'.') {
            return Err("Use a decimal frequency in MHz.".into());
        }
        let band = adif::band_from_frequency(freq)
            .ok_or("Frequency outside ADIF bands. Use MHz.")?
            .to_ascii_uppercase();
        if fields.entry("BAND".into()).or_insert_with(|| band.clone()) != &band {
            return Err("Band and frequency in MHz disagree.".into());
        }
    }
    if !fields
        .get("BAND")
        .is_some_and(|b| adif::is_standard_band(b))
    {
        return Err("Enter a valid ADIF band or frequency in MHz.".into());
    }
    if !fields.contains_key("SUBMODE")
        && let Some(parent) = adif::submode_parent(&fields["MODE"])
    {
        let sub = fields.insert("MODE".into(), parent.into()).unwrap();
        fields.insert("SUBMODE".into(), sub);
    }
    let mode = &fields["MODE"];
    let sub = fields.get("SUBMODE");
    if !adif::standard_mode(mode) || sub.is_some_and(|s| adif::submode_parent(s) != Some(mode)) {
        return Err("Check MODE and SUBMODE. FT4 and JS8 use MFSK.".into());
    }
    let station = fields
        .get("STATION_CALLSIGN")
        .or_else(|| fields.get("OPERATOR"));
    Ok(serde_json::to_string(&(
        station,
        &fields["CALL"],
        &fields["QSO_DATE"],
        format!("{:0<6}", fields["TIME_ON"]),
        &fields["BAND"],
        mode,
        sub,
    ))?)
}

pub struct Logbook(Connection);

impl Logbook {
    pub fn open() -> Result<Self> {
        let dir = dirs::data_dir()
            .ok_or("Missing application data directory")?
            .join("org.tdigi.desktop");
        fs::create_dir_all(&dir)?;
        Self::at(&dir.join("contacts.sqlite3"))
    }

    fn at(path: &Path) -> Result<Self> {
        let db = Connection::open(path)?;
        db.busy_timeout(Duration::from_secs(3))?;
        db.execute_batch(
            "PRAGMA journal_mode=WAL;
            PRAGMA synchronous=FULL;
            CREATE TABLE IF NOT EXISTS contacts(
               id INTEGER PRIMARY KEY AUTOINCREMENT, revision INTEGER NOT NULL DEFAULT 1,
               identity TEXT NOT NULL UNIQUE, fields TEXT NOT NULL
            );",
        )?;
        Ok(Self(db))
    }

    pub fn add(&mut self, qso: &LoggedQso) -> Result<()> {
        qso.validate()?;
        let result = self.import(&qso.adif(env!("CARGO_PKG_VERSION")), false)?;
        if result.duplicates != 0 {
            return Err("This contact is already in the QSO log.".into());
        }
        Ok(())
    }

    pub fn import(&mut self, input: &str, check_only: bool) -> Result<Summary> {
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut summary = Summary::default();
        let mut insert = tx.prepare(
            "INSERT INTO contacts(identity, fields) VALUES(?,?) ON CONFLICT(identity) DO NOTHING",
        )?;
        adif::scan(input, true, |values, _| {
            let mut fields = Fields::from_iter(values);
            if fields
                .get("SWL")
                .is_some_and(|v| v.eq_ignore_ascii_case("Y"))
            {
                summary.skipped += 1;
                return Ok(());
            }
            let key = normalize(&mut fields).map_err(|e| {
                format!(
                    "Record {}: {e}",
                    summary.added + summary.duplicates + summary.skipped + 1
                )
            })?;
            if insert.execute(params![key, serde_json::to_string(&fields)?])? == 1 {
                summary.added += 1;
            } else {
                summary.duplicates += 1;
            }
            Ok(())
        })?;
        if summary.added + summary.duplicates + summary.skipped == 0 {
            return Err("No contacts found. Check the ADIF file.".into());
        }
        drop(insert);
        if !check_only {
            tx.commit()?;
        }
        Ok(summary)
    }

    pub fn search(&self, query: &str, offset: usize, limit: usize) -> Result<Vec<Contact>> {
        let mut stmt = self.0.prepare("SELECT id,revision,fields FROM contacts
            WHERE ?1='' OR EXISTS(SELECT 1 FROM json_each(contacts.fields) WHERE instr(upper(value),upper(?1))>0)
            ORDER BY id DESC LIMIT ?2 OFFSET ?3")?;
        let mut rows = stmt.query(params![query, limit, offset])?;
        let mut result = Vec::new();
        while let Some(row) = rows.next()? {
            result.push(Contact {
                id: row.get(0)?,
                revision: row.get(1)?,
                fields: serde_json::from_str(&row.get::<_, String>(2)?)?,
            });
        }
        Ok(result)
    }

    pub fn change(&mut self, id: i64, revision: i64, patch: Option<Fields>) -> Result<()> {
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let data: String = tx
            .query_row(
                "SELECT fields FROM contacts WHERE id=? AND revision=?",
                params![id, revision],
                |row| row.get(0),
            )
            .optional()?
            .ok_or("Contact changed or deleted. Refresh the QSO log.")?;
        if let Some(patch) = patch {
            let mut fields: Fields = serde_json::from_str(&data)?;
            for (name, value) in patch {
                if !EDITABLE.contains(&name.as_str()) {
                    return Err(format!("Cannot edit {name}.").into());
                }
                if name == "QSL_RCVD" && value.trim().eq_ignore_ascii_case("V") {
                    return Err("Verified is import-only.".into());
                }
                fields.insert(name, value);
            }
            let key = normalize(&mut fields)?;
            if tx.execute(
                "UPDATE OR IGNORE contacts SET fields=?,identity=?,revision=revision+1 WHERE id=?",
                params![serde_json::to_string(&fields)?, key, id],
            )? != 1
            {
                return Err("This contact is already in the QSO log.".into());
            }
        } else {
            tx.execute("DELETE FROM contacts WHERE id=?", [id])?;
        }
        tx.commit()?;
        Ok(())
    }

    /// VACUUM INTO includes transactions still in the WAL.
    pub fn backup(&self, path: &Path) -> Result<()> {
        let tmp = NamedTempFile::new_in(parent(path))?;
        // Unix paths are byte strings. Preserve the exact directory used for the temporary file.
        #[cfg(unix)]
        let name = std::os::unix::ffi::OsStrExt::as_bytes(tmp.path().as_os_str());
        #[cfg(not(unix))]
        let name = tmp.path().to_str().ok_or("Invalid backup path.")?;
        self.0.execute("VACUUM INTO CAST(? AS TEXT)", [name])?;
        publish(tmp, path, false)
    }

    pub fn export(&self, path: &Path) -> Result<usize> {
        let mut tmp = NamedTempFile::new_in(parent(path))?;
        write!(tmp, "{}", adif::header("TDIGI", env!("CARGO_PKG_VERSION")))?;
        let mut stmt = self.0.prepare("SELECT fields FROM contacts ORDER BY id")?;
        let mut rows = stmt.query([])?;
        let mut substitutions = 0;
        while let Some(row) = rows.next()? {
            let fields: Fields = serde_json::from_str(&row.get::<_, String>(0)?)?;
            let mut line = String::new();
            for (name, mut value) in fields {
                if matches!(
                    name.as_str(),
                    "PROGRAMID" | "PROGRAMVERSION" | "ADIF_VER" | "CREATED_TIMESTAMP"
                ) {
                    continue;
                }
                if name.ends_with("QSL_RCVD") && value == "V" {
                    value = "Y".into();
                }
                if !value.is_ascii() {
                    substitutions += 1;
                    value = value
                        .chars()
                        .map(|c| if c.is_ascii() { c } else { '?' })
                        .collect();
                }
                adif::write_field(&mut line, &name, &value);
            }
            writeln!(tmp, "{line}<EOR>")?;
        }
        publish(tmp, path, false)?;
        Ok(substitutions)
    }
}

fn parent(path: &Path) -> &Path {
    path.parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
}

fn publish(tmp: NamedTempFile, path: &Path, replace: bool) -> Result<()> {
    tmp.as_file().sync_all()?;
    if replace {
        tmp.persist(path)?;
    } else {
        tmp.persist_noclobber(path)?;
    }
    #[cfg(unix)]
    fs::File::open(parent(path))?.sync_all()?;
    Ok(())
}

pub fn download_path(backup: bool) -> Result<PathBuf> {
    let dir = dirs::download_dir()
        .or_else(|| dirs::home_dir().map(|p| p.join("Downloads")))
        .ok_or("Missing Downloads directory.")?;
    fs::create_dir_all(&dir)?;
    let ext = if backup { "sqlite3" } else { "adi" };
    Ok(dir.join(format!(
        "TDIGI-{}.{}",
        time::OffsetDateTime::now_utc().unix_timestamp(),
        ext
    )))
}

/// Preserve the CLI's explicit ADI destination, including its existing header.
pub fn append(path: &Path, qso: &LoggedQso) -> Result<()> {
    qso.validate()?;
    let lock = fs::File::options()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(path.with_added_extension("lock"))?;
    lock.try_lock()?;
    if path.is_symlink() {
        return Err("Choose a regular ADIF log file.".into());
    }
    let original = if path.try_exists()? {
        adif::read_file(path)?
    } else {
        String::new()
    };
    let record = qso.adif(env!("CARGO_PKG_VERSION"));
    if !record.is_ascii() {
        return Err(
            "Use ASCII for an ADIF file or omit the destination to save the original text locally."
                .into(),
        );
    }
    let body = record
        .split_once("<EOH>")
        .ok_or("Missing ADIF header.")?
        .1
        .trim();
    if original.len() + body.len() + 2 > adif::MAX_BYTES {
        return Err("The ADIF file would exceed 64 MiB.".into());
    }
    let mut key = String::new();
    adif::scan(&record, true, |values, _| {
        key = normalize(&mut Fields::from_iter(values))?;
        Ok(())
    })?;
    adif::scan(&original, true, |values, _| {
        if !values
            .get("SWL")
            .is_some_and(|v| v.eq_ignore_ascii_case("Y"))
            && normalize(&mut Fields::from_iter(values))? == key
        {
            return Err("This contact is already in the QSO log.".into());
        }
        Ok(())
    })?;
    let mut tmp = NamedTempFile::new_in(parent(path))?;
    if !original.is_empty() {
        let mut backup = NamedTempFile::new_in(parent(path))?;
        backup.write_all(original.as_bytes())?;
        publish(backup, &path.with_added_extension("bak"), true)?;
        writeln!(tmp, "{original}")?;
    }
    writeln!(tmp, "{body}")?;
    publish(tmp, path, true)
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: &str =
        "<CALL:4>W1AW<QSO_DATE:8>20240229<TIME_ON:4>2359<FREQ:6>14.081<MODE:4>MFSK<SUBMODE:3>FT4";
    const END: &str = "<TIME_OFF:4>0001<COMMENT:8> <eor>  <QSL_SENT:1>Q<QSL_RCVD:1>V<EOR>";

    #[test]
    fn check_and_failed_batches_do_not_mutate_the_log() {
        let mut log = Logbook::at(Path::new(":memory:")).unwrap();
        let input = format!("{BASE}{END}{BASE}<SWL:1>Y<EOR>{BASE}<EOR>");
        let preview = log.import(&input, true).unwrap();
        assert_eq!(
            (preview.added, preview.duplicates, preview.skipped),
            (1, 1, 1)
        );
        assert!(log.search("", 0, 10).unwrap().is_empty());
        for bad in [
            "<call:4>W1AW",
            "<QSO_DATE_OFF:8>20230229<EOR>",
            "<QSO_DATE_OFF:8>20240229<TIME_OFF:4>0001<EOR>",
            "<TIME_OFF:6>235960<EOR>",
            "<BAND:3>40m<EOR>",
            "<MY_GRIDSQUARE:6>ZZ99zz<EOR>",
            "<GRIDSQUARE:5>FN31A<EOR>",
            "<QSL_SENT:1>V<EOR>",
            "<QSL_RCVD:1>Q<EOR>",
            "<COMMENT:99>short<EOR>",
            "<COMMENT:+2>hi<EOR>",
            "<COMMENT:4>a\r\nb<EOR>",
        ] {
            assert!(
                log.import(&format!("{BASE}{END}{BASE}{bad}"), false)
                    .is_err(),
                "{bad}"
            );
            assert!(log.search("", 0, 10).unwrap().is_empty());
        }
        let record = format!("{BASE}{END}");
        for cut in 1..record.len() {
            assert!(log.import(&record[..cut], false).is_err(), "cut {cut}");
        }
        assert_eq!(log.import(&input, false).unwrap().added, 1);
        let duplicate =
            "<call:4>w1aw<qso_date:8>20240229<time_on:6>235900<band:3>20m<mode:3>ft4<eor>";
        assert_eq!(log.import(duplicate, false).unwrap().duplicates, 1);
        assert_eq!(log.search("", 0, 10).unwrap()[0].fields["QSL_SENT"], "Q");
    }

    #[test]
    fn interchange_matches_independent_expected_fields() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("export.adi");
        let mut log = Logbook::at(Path::new(":memory:")).unwrap();
        log.import(&format!("{BASE}{END}"), false).unwrap();
        assert_eq!(log.export(&path).unwrap(), 0);
        let body = fs::read_to_string(&path).unwrap();
        assert_eq!(
            body.split_once("<EOH>\n").unwrap().1,
            "<BAND:3>20M <CALL:4>W1AW <COMMENT:8> <eor>   <FREQ:6>14.081 <MODE:4>MFSK <QSL_RCVD:1>Y <QSL_SENT:1>Q <QSO_DATE:8>20240229 <QSO_DATE_OFF:8>20240301 <SUBMODE:3>FT4 <TIME_OFF:4>0001 <TIME_ON:4>2359 <EOR>\n"
        );
        assert!(log.export(&path).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), body);
        let mut other = Logbook::at(Path::new(":memory:")).unwrap();
        other.import(&body, false).unwrap();
        let row = &other.search("W1AW", 0, 2).unwrap()[0];
        assert_eq!(row.fields["QSO_DATE_OFF"], "20240301");
        assert_eq!(row.fields["COMMENT"], " <eor>  ");
        assert_eq!(row.fields["QSL_RCVD"], "Y");
    }

    #[test]
    fn modes_use_the_spec_parent_and_reject_inconsistent_pairs() {
        let mut log = Logbook::at(Path::new(":memory:")).unwrap();
        let prefix = BASE.split_once("<MODE").unwrap().0;
        for (tags, mode) in [
            ("<MODE:3>JS8", "MFSK"),
            ("<MODE:3>FT4", "MFSK"),
            ("<MODE:3>FT8", "FT8"),
            ("<MODE:4>RTTY", "RTTY"),
            ("<MODE:2>CW", "CW"),
            ("<MODE:4>RTTY<SUBMODE:4>ASCI", "RTTY"),
            ("<MODE:2>CW<SUBMODE:3>PCW", "CW"),
            ("<MODE:3>SSB<SUBMODE:3>USB", "SSB"),
        ] {
            assert_eq!(
                log.import(&format!("{prefix}{tags}<eor>"), false)
                    .unwrap()
                    .added,
                1
            );
            assert_eq!(log.search("", 0, 1).unwrap()[0].fields["MODE"], mode);
        }
        for tags in [
            "<MODE:3>FT8<SUBMODE:3>FT4",
            "<MODE:2>CW<SUBMODE:3>JS8",
            "<MODE:3>XXX",
            "<MODE:4>MFSK<SUBMODE:3>XYZ",
        ] {
            assert!(log.import(&format!("{prefix}{tags}<eor>"), false).is_err());
        }
    }

    #[test]
    fn sqlite_backup_captures_wal_and_stale_edits_never_replace_another_row() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("log.sqlite3");
        let backup = dir.path().join("copy.sqlite3");
        let mut log = Logbook::at(&path).unwrap();
        let mut other = Logbook::at(&path).unwrap();
        assert_eq!(
            log.0
                .query_row("PRAGMA journal_mode", [], |row| row.get::<_, String>(0))
                .unwrap(),
            "wal"
        );
        let raw =
            format!("Log <PROGRAMID:7>LOG4OM2<EOH>{BASE}<NAME:4>Zoë!<APP_L4ONG_CONTEST:1>N<EOR>");
        log.import(&raw, false).unwrap();
        log.import(&format!("{}<EOR>", BASE.replace("W1AW", "K1AA")), false)
            .unwrap();
        let row = &other.search("w1aw", 0, 10).unwrap()[0];
        assert_eq!(row.fields["NAME"], "Zoë!");
        assert_eq!(row.fields["APP_L4ONG_CONTEST"], "N");
        let edit =
            |key: &str, value: &str| Some(Fields::from([(key.to_owned(), value.to_owned())]));
        assert!(log.change(row.id, 1, edit("CALL", "K1AA")).is_err());
        assert!(log.change(row.id, 1, edit("NOT_A_FIELD", "X")).is_err());
        log.change(row.id, 1, edit("COMMENT", "Local edit"))
            .unwrap();
        assert!(other.change(row.id, 1, None).is_err());
        assert!(other.change(row.id, 1, edit("CALL", "K2AA")).is_err());
        log.backup(&backup).unwrap();
        assert!(log.backup(&backup).is_err());
        other.change(row.id, 2, None).unwrap();
        assert!(log.search("local edit", 0, 10).unwrap().is_empty());
        let copy = Logbook::at(&backup).unwrap();
        assert_eq!(
            copy.search("local edit", 0, 10).unwrap()[0].fields["NAME"],
            "Zoë!"
        );
        assert_eq!(copy.export(&dir.path().join("ascii.adi")).unwrap(), 1);
        assert!(
            fs::read_to_string(dir.path().join("ascii.adi"))
                .unwrap()
                .contains("<NAME:4>Zo?!")
        );
    }
}
