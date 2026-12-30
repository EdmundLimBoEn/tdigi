use super::{Client, message, saved_key};
use crate::{Result, adif, dxcc::CountryFile, wsjt_udp::logged::LoggedQso};
use rusqlite::{Connection, OptionalExtension, params};
use std::{fs, path::Path, time::Duration};

pub struct Outbox {
    db: Connection,
    sender: fs::File,
}

#[derive(serde::Serialize, Debug)]
pub struct Upload {
    pub id: i64,
    pub call: String,
    pub date: String,
    pub time: String,
    pub band: String,
    pub state: String,
    pub reason: Option<String>,
}

impl Outbox {
    pub fn open() -> Result<Self> {
        Self::at(
            &dirs::data_dir()
                .ok_or("Missing application data directory")?
                .join("org.tdigi.desktop"),
        )
    }

    fn at(dir: &Path) -> Result<Self> {
        fs::create_dir_all(dir)?;
        let sender = fs::File::options()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(dir.join("qrz-send.lock"))?;
        let db = Connection::open(dir.join("qrz-outbox.sqlite3"))?;
        db.busy_timeout(Duration::from_secs(3))?;
        db.execute_batch(
            "CREATE TABLE IF NOT EXISTS uploads(
            id INTEGER PRIMARY KEY, call TEXT NOT NULL, date TEXT NOT NULL,
            time TEXT NOT NULL, band TEXT NOT NULL, adif TEXT,
            attempts INTEGER NOT NULL DEFAULT 0, due INTEGER NOT NULL DEFAULT 0,
            reason TEXT, UNIQUE(call,date,time,band));
            CREATE INDEX IF NOT EXISTS pending ON uploads(due) WHERE adif IS NOT NULL;",
        )?;
        Ok(Self { db, sender })
    }

    pub fn log(qso: &LoggedQso, immediate: bool) -> Result<()> {
        let mut queue = Self::open()?;
        let id = queue.enqueue(&qso.qrz_record()?)?[0];
        if immediate {
            queue.send(&mut Client::new().map_err(message)?, Some(id))?;
        }
        Ok(())
    }

    pub fn enqueue(&mut self, input: &str) -> Result<Vec<i64>> {
        static COUNTRIES: std::sync::LazyLock<CountryFile> =
            std::sync::LazyLock::new(CountryFile::bundled);
        let records = adif::parse_records(input, &COUNTRIES)?;
        let tx = self.db.transaction()?;
        let mut ids = Vec::new();
        for mut record in records.into_iter().filter(|r| !r.swl) {
            let q = &mut record.qso;
            q.normalize()?;
            if q.time.len() == 4 {
                q.time.push_str("00");
            }
            let values = params![q.call, q.date, q.time, q.band, input[record.range].trim()];
            tx.execute(
                "INSERT INTO uploads(call,date,time,band,adif) VALUES(?,?,?,?,?)
                ON CONFLICT(call,date,time,band) DO NOTHING",
                values,
            )?;
            ids.push(tx.query_row(
                "SELECT id FROM uploads WHERE call=? AND date=? AND time=? AND band=?",
                params![q.call, q.date, q.time, q.band],
                |r| r.get(0),
            )?);
        }
        if ids.is_empty() {
            return Err("No contacts found. Check the ADIF file.".into());
        }
        tx.commit()?;
        Ok(ids)
    }

    pub fn list(&self, call: Option<&str>) -> Result<Vec<Upload>> {
        let mut stmt = self.db.prepare(
            "SELECT id,call,date,time,band,
            CASE WHEN adif IS NULL THEN 'uploaded' WHEN reason IS NULL THEN 'queued' ELSE 'failed' END,reason
            FROM uploads WHERE (?1 IS NULL AND adif IS NOT NULL) OR call=upper(?1)
            ORDER BY date DESC,time DESC LIMIT CASE WHEN ?1 IS NULL THEN -1 ELSE 100 END",
        )?;
        Ok(stmt
            .query_map([call], |r| {
                Ok(Upload {
                    id: r.get(0)?,
                    call: r.get(1)?,
                    date: r.get(2)?,
                    time: r.get(3)?,
                    band: r.get(4)?,
                    state: r.get(5)?,
                    reason: r.get(6)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub fn retry(&self) -> Result<()> {
        self.db
            .execute("UPDATE uploads SET due=0 WHERE adif IS NOT NULL", [])?;
        Ok(())
    }

    // A separate process lock serializes senders without blocking new logs during HTTP.
    pub fn send(&self, client: &mut Client, id: Option<i64>) -> Result<bool> {
        self.send_with(id, |record| client.insert(&saved_key()?, record))
    }

    fn send_with(
        &self,
        id: Option<i64>,
        post: impl FnOnce(&str) -> std::result::Result<(), String>,
    ) -> Result<bool> {
        self.sender.lock()?;
        let result = self.dispatch(id, post);
        self.sender.unlock()?;
        result
    }

    fn dispatch(
        &self,
        id: Option<i64>,
        post: impl FnOnce(&str) -> std::result::Result<(), String>,
    ) -> Result<bool> {
        let row = self
            .db
            .query_row(
                "SELECT id,adif,attempts FROM uploads WHERE adif IS NOT NULL AND
            ((?1 IS NULL AND due<=unixepoch()) OR id=?1) ORDER BY due,id LIMIT 1",
                [id],
                |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, u32>(2)?,
                    ))
                },
            )
            .optional()?;
        let Some((id, record, attempts)) = row else {
            return Ok(false);
        };
        match post(&record) {
            Ok(()) => {
                self.db
                    .execute("UPDATE uploads SET adif=NULL,reason=NULL WHERE id=?", [id])?;
            }
            Err(reason) => {
                let delay = (30_i64 << attempts.min(7)).min(3600);
                self.db.execute(
                    "UPDATE uploads SET attempts=attempts+1,due=unixepoch()+?,reason=? WHERE id=?",
                    params![delay, reason, id],
                )?;
                return Err(reason.into());
            }
        }
        Ok(true)
    }
}

pub fn test_key(key: Option<&str>) -> std::result::Result<String, String> {
    let mut client = Client::new().map_err(message)?;
    match key {
        Some(k) => client.status(k),
        None => client.status(&saved_key()?),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::qrz::tests::{mock_client, server};
    use std::sync::atomic::{AtomicBool, Ordering};
    const KEY: &str = "fixture-key-839574";
    const RECORD: &str =
        "<call:5>K1ABC<qso_date:8>20261209<time_on:4>1234<band:3>20m<mode:3>FT8<eor>";
    struct LeakDetector(AtomicBool);
    impl log::Log for LeakDetector {
        fn enabled(&self, _: &log::Metadata) -> bool {
            true
        }
        fn log(&self, record: &log::Record) {
            if record.args().to_string().contains(KEY) {
                self.0.store(true, Ordering::Relaxed);
            }
        }
        fn flush(&self) {}
    }

    #[test]
    fn import_preserves_record_boundaries_and_skips_listening_reports() {
        let dir = tempfile::tempdir().unwrap();
        let mut queue = Outbox::at(dir.path()).unwrap();
        let swl = RECORD.replace("<eor>", "<swl:1>Y<eor>");
        let other = RECORD
            .replace("K1ABC", "K1XYZ")
            .replace("<eor>", "<comment:5><eor><eor>");
        let input = format!("TDIGI<eoh>{swl}{RECORD}\n{other}");
        assert_eq!(queue.enqueue(&input).unwrap().len(), 2);
        for expected in [RECORD, &other] {
            assert!(
                queue
                    .send_with(None, |record| {
                        assert_eq!(record, expected);
                        Ok(())
                    })
                    .unwrap()
            );
        }
        assert!(queue.list(None).unwrap().is_empty());
    }

    #[test]
    fn mock_upload_restarts_retries_and_never_logs_key() {
        static DETECTOR: LeakDetector = LeakDetector(AtomicBool::new(false));
        log::set_logger(&DETECTOR).unwrap();
        log::set_max_level(log::LevelFilter::Trace);
        let dir = tempfile::tempdir().unwrap();
        let (endpoint, thread) = server(vec![
            "RESULT=OK&DATA=OWNER%3DK1XYZ%26QSOS%3D42".into(),
            format!("RESULT=FAIL&REASON=invalid+{KEY}"),
            "RESULT=AUTH&REASON=denied".into(),
            "RESULT=FAIL&REASON=Duplicate+contact".into(),
            "RESULT=OK".into(),
            "RESULT=REPLACE".into(),
        ]);
        let mut client = mock_client(endpoint);
        assert_eq!(client.status(KEY).unwrap(), "K1XYZ · 42 QSOs");
        let mut queue = Outbox::at(dir.path()).unwrap();
        queue.enqueue(RECORD).unwrap();
        drop(queue);
        let mut queue = Outbox::at(dir.path()).unwrap();
        let mut send = |record: &str| client.insert(KEY, record);
        assert!(
            !queue
                .send_with(None, &mut send)
                .unwrap_err()
                .to_string()
                .contains(KEY)
        );
        assert!(!format!("{:?}", queue.list(None).unwrap()).contains(KEY));
        assert!(!queue.send_with(None, &mut send).unwrap());
        queue.retry().unwrap();
        assert!(
            queue
                .send_with(None, &mut send)
                .unwrap_err()
                .to_string()
                .contains("denied")
        );
        queue.retry().unwrap();
        assert!(queue.send_with(None, &mut send).unwrap());
        for band in ["40m", "80m"] {
            queue.enqueue(&RECORD.replace("20m", band)).unwrap();
            assert!(queue.send_with(None, &mut send).unwrap());
        }
        drop(queue);
        let mut queue = Outbox::at(dir.path()).unwrap();
        queue
            .enqueue(
                &RECORD
                    .replace("K1ABC", "k1abc")
                    .replace(":4>1234", ":6>123400"),
            )
            .unwrap();
        assert!(!queue.send_with(None, |_| panic!("duplicate sent")).unwrap());
        assert_eq!(queue.list(Some("K1ABC")).unwrap().len(), 3);
        let requests = thread.join().unwrap();
        let fields = url::form_urlencoded::parse(requests[1].as_bytes())
            .into_owned()
            .collect::<std::collections::HashMap<_, _>>();
        assert_eq!(fields["ACTION"], "INSERT");
        assert_eq!(fields["ADIF"], RECORD);
        assert!(fields["KEY"] == KEY);
        assert_eq!(fields.len(), 3);
        log::set_max_level(log::LevelFilter::Off);
        assert!(!DETECTOR.0.load(Ordering::Relaxed));
    }
}
