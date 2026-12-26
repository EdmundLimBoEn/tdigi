use super::{AwardStore, Qso, valid_source_name};
use serde::{Deserialize, de};
use std::{
    collections::HashSet,
    fmt,
    fs::OpenOptions,
    io::{self, BufReader},
    path::Path,
};

impl AwardStore {
    /// Read and validate one existing snapshot without creating a store or taking a writer lock.
    pub fn load_for_lookup(path: &Path) -> io::Result<Self> {
        if !path.metadata()?.is_file() {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let mut options = OpenOptions::new();
        options.read(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            // A FIFO could replace the file between the path check and open.
            options.custom_flags(libc::O_NONBLOCK);
        }
        let file = options.open(path)?;
        if !file.metadata()?.is_file() {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let Snapshot::Sources(store) = serde_json::from_reader(BufReader::new(file))?;
        Ok(store)
    }
}

// Require the named "sources" object. Serde structs also accept positional arrays.
#[derive(Deserialize)]
enum Snapshot {
    #[serde(rename = "sources")]
    Sources(#[serde(deserialize_with = "read_sources")] AwardStore),
}

// A positional array could turn a change to the Qso field order into different
// contact data. Require the writer's object format and let Qso check the fields.
struct Contact(Qso);

impl<'de> Deserialize<'de> for Contact {
    fn deserialize<D: de::Deserializer<'de>>(input: D) -> Result<Self, D::Error> {
        struct Object;
        impl<'de> de::Visitor<'de> for Object {
            type Value = Contact;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a saved contact object")
            }

            fn visit_map<M: de::MapAccess<'de>>(self, map: M) -> Result<Contact, M::Error> {
                Qso::deserialize(de::value::MapAccessDeserializer::new(map)).map(Contact)
            }
        }
        input.deserialize_map(Object)
    }
}

// A plain HashMap would silently discard all but the last occurrence of a source.
fn read_sources<'de, D: de::Deserializer<'de>>(input: D) -> Result<AwardStore, D::Error> {
    struct Sources;
    impl<'de> de::Visitor<'de> for Sources {
        type Value = AwardStore;

        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("a map of award sources")
        }

        fn visit_map<M: de::MapAccess<'de>>(self, mut map: M) -> Result<AwardStore, M::Error> {
            let mut store = AwardStore::default();
            while let Some(name) = map.next_key::<String>()? {
                if !valid_source_name(&name) || store.sources.contains_key(&name) {
                    return Err(de::Error::custom("invalid or duplicate award source"));
                }
                let mut contacts: Vec<_> = map
                    .next_value::<Vec<Contact>>()?
                    .into_iter()
                    .map(|q| q.0)
                    .collect();
                // The writer already merged each source. Validate its keys in
                // place without cloning the calls, dates, times, bands or modes.
                let mut keys = HashSet::with_capacity(contacts.len());
                for qso in &mut contacts {
                    qso.normalize().map_err(de::Error::custom)?;
                    if !keys.insert(qso.key_parts()) {
                        return Err(de::Error::custom("duplicate contact in award source"));
                    }
                }
                store.sources.insert(name, contacts);
            }
            Ok(store)
        }
    }
    input.deserialize_map(Sources)
}
