//! Recent FT8/FT4 identities shared by the decoders in one receive session.
mod payload;

use crate::{Decode, reporter::ft_call};
use esftx::CallsignHash;
use std::{
    collections::{HashMap, VecDeque},
    fs,
    io::{self, BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};
use time::OffsetDateTime;

const CAPACITY: usize = 1000; // packjt77 MAXHASH
const MAX_AGE: i64 = 24 * 60 * 60;

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
enum Key {
    H10(u16),
    H12(u16),
    H22(u32),
}

fn keys(call: &str) -> Option<[Key; 3]> {
    // ihashcall uses the left-aligned, space-padded 11-character call,
    // unlike the right-aligned base-38 field in a type 4 message.
    let hash = CallsignHash::new(call)?;
    Some([
        Key::H10(hash.bits10()),
        Key::H12(hash.bits12()),
        Key::H22(hash.bits22()),
    ])
}

#[derive(Default)]
struct Table {
    entries: VecDeque<(String, i64)>,
    index: HashMap<Key, String>,
    station: Option<(String, [Key; 3])>,
    pending: VecDeque<(String, i64)>,
    path: Option<PathBuf>,
}

impl Table {
    fn evict(&mut self) {
        let (call, _) = self.entries.pop_front().unwrap();
        for key in keys(&call).unwrap() {
            if self.index.get(&key) == Some(&call) {
                self.index.remove(&key);
            }
        }
    }

    fn expire(&mut self, now: i64) {
        while self
            .entries
            .front()
            .is_some_and(|(_, seen)| *seen <= now - MAX_AGE)
        {
            self.evict();
        }
    }

    fn insert(&mut self, call: &str, now: i64) -> bool {
        let call = call.trim().to_ascii_uppercase();
        let Some(keys) = keys(&call).filter(|_| ft_call(&call)) else {
            return false;
        };
        if self.index.contains_key(&keys[2]) {
            self.entries.retain(|(name, _)| name != &call);
        }
        if self.entries.len() == CAPACITY {
            self.evict();
        }
        for key in keys {
            self.index.insert(key, call.clone());
        }
        self.entries.push_back((call, now));
        true
    }

    fn learn(&mut self, call: &str, now: i64) -> bool {
        if !self.insert(call, now) {
            return false;
        }
        if self.path.is_some() {
            if self.pending.len() == CAPACITY {
                self.pending.pop_front();
            }
            self.pending.push_back((call.to_owned(), now));
        }
        true
    }

    fn lookup(&self, key: Key) -> Option<&str> {
        if let Some((call, keys)) = &self.station
            && keys.contains(&key)
        {
            return Some(call);
        }
        self.index.get(&key).map(String::as_str)
    }

    fn load(path: &Path, now: i64) -> Self {
        let mut table = Self::default();
        if let Ok(reader) = crate::regular_file::reader(path) {
            for line in BufReader::new(reader.take(64 * 1024))
                .lines()
                .map_while(Result::ok)
            {
                if let Some((stamp, call)) = line.split_once(' ')
                    && let Ok(seen) = stamp.parse::<i64>()
                    && (now - MAX_AGE..=now).contains(&seen)
                    && table.entries.back().is_none_or(|(_, last)| *last <= seen)
                {
                    table.insert(call, seen);
                }
            }
        }
        table.expire(now);
        table.path = Some(path.to_owned());
        table
    }

    // A second receiver may have added calls since startup. Merge only this
    // batch under the lock so a stale session cannot resurrect old entries.
    fn persist(&mut self, now: i64) -> io::Result<()> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        if self.pending.is_empty() {
            return Ok(());
        }
        let dir = path.parent().unwrap();
        fs::create_dir_all(dir)?;
        let lock = fs::File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(path.with_extension("lock"))?;
        lock.try_lock()?;
        let mut latest = Self::load(path, now);
        for (name, seen) in &self.pending {
            if *seen > now - MAX_AGE
                && !latest
                    .entries
                    .iter()
                    .any(|(entry, time)| entry == name && time > seen)
            {
                latest.insert(name, *seen);
            }
        }
        latest
            .entries
            .make_contiguous()
            .sort_by_key(|(_, time)| *time);
        let mut file = tempfile::NamedTempFile::new_in(dir)?;
        {
            let mut out = io::BufWriter::new(&mut file);
            for (call, time) in latest.entries {
                writeln!(out, "{time} {call}")?;
            }
            out.flush()?;
        }
        file.persist(path)?;
        self.pending.clear();
        Ok(())
    }
}

#[derive(Clone, Default)]
pub struct Callsigns(Arc<Mutex<Table>>);

fn now() -> i64 {
    OffsetDateTime::now_utc().unix_timestamp()
}

impl Callsigns {
    /// The CLI and desktop share a local, disposable cache. A missing or
    /// read-only cache directory must never interrupt reception.
    pub fn open() -> Self {
        let base = if cfg!(windows) {
            std::env::var_os("LOCALAPPDATA").map(PathBuf::from)
        } else {
            std::env::var_os("XDG_CACHE_HOME")
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
                .or_else(|| std::env::var_os("HOME").map(|p| PathBuf::from(p).join(".cache")))
        };
        base.filter(|p| p.is_absolute())
            .map(|dir| {
                Self(Arc::new(Mutex::new(Table::load(
                    &dir.join("tdigi/callsigns.txt"),
                    now(),
                ))))
            })
            .unwrap_or_default()
    }

    pub fn set_station(&self, call: &str) {
        let mut table = self.0.lock().unwrap();
        let call = call.trim().to_ascii_uppercase();
        table.station = keys(&call)
            .filter(|_| ft_call(&call))
            .map(|keys| (call, keys));
    }

    pub fn remember(&self, call: &str) -> bool {
        let mut table = self.0.lock().unwrap();
        let now = now();
        table.expire(now);
        let accepted = table.learn(call, now);
        let _ = table.persist(now);
        accepted
    }

    pub fn remember_message(&self, text: &str) {
        let mut table = self.0.lock().unwrap();
        let now = now();
        table.expire(now);
        let text = text.to_ascii_uppercase();
        let words: Vec<_> = text.split_ascii_whitespace().take(5).collect();
        for &i in payload::call_positions(&words) {
            table.learn(words[i].trim_matches(['<', '>']), now);
        }
        let _ = table.persist(now);
    }

    pub(crate) fn process(
        &self,
        records: &mut [Decode],
        mut bits: Vec<Option<u128>>,
        pcm: &[i16],
        cancel: &crate::Cancel,
    ) {
        if records.is_empty() {
            return;
        }
        payload::recover(records, &mut bits, pcm, cancel);
        let mut table = self.0.lock().unwrap();
        let now = now();
        table.expire(now);
        for (record, payload) in records.iter_mut().zip(bits) {
            table.process_message(&mut record.message, payload, now);
        }
        let _ = table.persist(now);
    }
}

#[cfg(test)]
mod tests;
