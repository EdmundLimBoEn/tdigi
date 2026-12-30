use serde::Serialize;
use std::{collections::HashMap, fmt, io::Read, path::Path};

const BUNDLED_CTY: &str = include_str!("cty.dat");
const BUNDLED_CODES: &str = include_str!("cty-codes.txt");
const MAX_CTY_BYTES: usize = 5_000_000;
const MAX_CTY_HEADER_BYTES: usize = 512;
const CTY_TOO_LARGE: &str = "Big CTY file exceeds 5,000,000 bytes";

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Entity {
    pub name: String,
    pub prefix: String,
    pub dxcc_code: Option<u16>,
    pub cq_zone: u8,
    pub itu_zone: u8,
    pub continent: String,
    pub dxcc: bool,
    pub latitude: f64,
    pub longitude: f64,
}

#[derive(Debug)]
pub struct ParseError(&'static str);

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }
}

impl std::error::Error for ParseError {}

pub struct CountryFile {
    entities: Vec<Entity>,
    exact: HashMap<String, Alias>,
    prefixes: HashMap<String, Alias>,
}

struct Alias {
    entity: usize,
    cq_zone: Option<u8>,
    itu_zone: Option<u8>,
    continent: Option<&'static str>,
}

#[derive(serde::Deserialize, Serialize)]
pub struct CountryFiles {
    pub dat: String,
    pub csv: String,
}

impl CountryFile {
    /// Prefer the desktop's imported Big CTY snapshot when both files are valid.
    pub fn saved_or_bundled(path: &Path) -> Self {
        crate::regular_file::read(path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<CountryFiles>(&bytes).ok())
            .and_then(|files| Self::parse_big_cty(&files.dat, &files.csv).ok())
            .unwrap_or_else(Self::bundled)
    }

    pub fn bundled() -> Self {
        let mut result = Self::parse(BUNDLED_CTY).expect("bundled CTY data is valid");
        let codes: HashMap<_, _> = BUNDLED_CODES
            .lines()
            .filter_map(|line| {
                let (prefix, code) = line.split_once(' ')?;
                Some((prefix, code.parse::<u16>().ok()?))
            })
            .collect();
        for entity in &mut result.entities {
            entity.dxcc_code = codes.get(entity.prefix.as_str()).copied();
        }
        result
    }

    pub fn parse(data: &str) -> Result<Self, ParseError> {
        let mut file = Self {
            entities: Vec::new(),
            exact: HashMap::new(),
            prefixes: HashMap::new(),
        };
        let mut current: Option<Entity> = None;
        let mut referenced = false;
        for line in data.lines() {
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            if current.is_none() {
                let fields: Vec<_> = line.split(':').map(str::trim).collect();
                if fields.len() != 9 || !fields[8].is_empty() || fields[0].is_empty() {
                    return Err(ParseError("invalid CTY entity header"));
                }
                let prefix = fields[7].to_ascii_uppercase();
                if prefix.is_empty() {
                    return Err(ParseError("empty CTY entity prefix"));
                }
                current = Some(Entity {
                    name: fields[0].to_string(),
                    dxcc: !prefix.starts_with('*'),
                    prefix,
                    dxcc_code: None,
                    cq_zone: zone(fields[1], 40)?,
                    itu_zone: zone(fields[2], 90)?,
                    continent: continent(fields[3])?.to_owned(),
                    latitude: fields[4]
                        .parse()
                        .map_err(|_| ParseError("invalid CTY latitude"))?,
                    // CTY stores west longitude as positive.
                    longitude: -fields[5]
                        .parse::<f64>()
                        .map_err(|_| ParseError("invalid CTY longitude"))?,
                });
                if current.as_ref().is_some_and(|entity| {
                    !entity.latitude.is_finite()
                        || !entity.longitude.is_finite()
                        || entity.latitude.abs() > 90.0
                        || entity.longitude.abs() > 180.0
                }) {
                    return Err(ParseError("invalid CTY coordinates"));
                }
            } else {
                let (aliases, done) = match line.strip_suffix(';') {
                    Some(aliases) => (aliases, true),
                    None => (line, false),
                };
                for token in aliases.split(',').map(str::trim).filter(|v| !v.is_empty()) {
                    let (key, exact, alias) = parse_alias(token, file.entities.len())?;
                    let map = if exact {
                        &mut file.exact
                    } else {
                        &mut file.prefixes
                    };
                    if let std::collections::hash_map::Entry::Vacant(entry) = map.entry(key) {
                        entry.insert(alias);
                        referenced = true;
                    }
                }
                if done {
                    // Empty or fully shadowed headers never require a CSV match.
                    if let Some(entity) = current.take().filter(|_| referenced) {
                        file.entities.push(entity);
                    }
                    referenced = false;
                }
            }
        }
        if current.is_some() || file.prefixes.is_empty() {
            return Err(ParseError("incomplete CTY file"));
        }
        Ok(file)
    }

    /// Parse matching Big CTY DAT and CSV files, including ADIF DXCC codes.
    pub fn parse_with_csv(data: &str, csv: &str) -> Result<Self, ParseError> {
        // The desktop reopens the saved pair through this path on startup.
        let data = data.strip_prefix('\u{feff}').unwrap_or(data);
        let csv = csv.strip_prefix('\u{feff}').unwrap_or(csv);
        let mut countries = Self::parse(data)?;
        let mut codes = HashMap::new();
        for line in csv.lines().filter(|line| !line.trim().is_empty()) {
            let fields = csv_fields(line)?;
            if fields.len() < 3 {
                return Err(ParseError("invalid CTY CSV"));
            }
            let prefix = fields[0].trim().to_ascii_uppercase();
            let code = fields[2]
                .trim()
                .parse::<u16>()
                .map_err(|_| ParseError("invalid CTY DXCC code"))?;
            if prefix.is_empty() || code == 0 || codes.insert(prefix, code).is_some() {
                return Err(ParseError("invalid CTY CSV"));
            }
        }
        for entity in &mut countries.entities {
            entity.dxcc_code = Some(
                *codes
                    .get(&entity.prefix)
                    .ok_or(ParseError("CTY files do not match"))?,
            );
        }
        Ok(countries)
    }

    /// Validate a complete Big CTY import for either frontend.
    pub fn parse_big_cty(dat: &str, csv: &str) -> Result<Self, ParseError> {
        if dat.len() > MAX_CTY_BYTES || csv.len() > MAX_CTY_BYTES {
            return Err(ParseError(CTY_TOO_LARGE));
        }
        // DAT headers end in a colon. The alias list can be much longer,
        // but each alias may copy the header name and country prefix.
        if dat
            .strip_prefix('\u{feff}')
            .unwrap_or(dat)
            .lines()
            .map(str::trim)
            .any(|line| line.len() > MAX_CTY_HEADER_BYTES && line.ends_with(':'))
        {
            return Err(ParseError("Big CTY country header exceeds 512 bytes"));
        }
        let countries = Self::parse_with_csv(dat, csv)?;
        if countries.entity_count() < 300 {
            return Err(ParseError("Big CTY requires at least 300 entities"));
        }
        Ok(countries)
    }

    /// Read a local Big CTY pair without changing the saved desktop data.
    pub fn load_big_cty(dat: &Path, csv: &Path) -> crate::Result<Self> {
        let dat = read_cty_file(dat).map_err(|e| format!("Cannot read Big CTY DAT file ({e})"))?;
        let csv = read_cty_file(csv).map_err(|e| format!("Cannot read Big CTY CSV file ({e})"))?;
        Ok(Self::parse_big_cty(&dat, &csv)?)
    }

    pub fn entity_count(&self) -> usize {
        self.entities
            .iter()
            .map(|entity| &entity.prefix)
            .collect::<std::collections::HashSet<_>>()
            .len()
    }

    /// Recognize exact calls such as 2SZ and RAEM, with the same suffixes as lookup.
    pub fn has_exact_call(&self, call: &str) -> bool {
        let call = call.to_ascii_uppercase();
        let listed = |value: &str| value != "VERSION" && self.exact.contains_key(value);
        listed(&call)
            || call.rsplit_once('/').is_some_and(|(base, suffix)| {
                portable_suffix(suffix) && !base.contains('/') && listed(base)
            })
    }

    pub fn lookup(&self, value: &str) -> Option<Entity> {
        let call = value.trim().to_ascii_uppercase();
        if call.is_empty()
            || call.len() > 100
            || !call.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'/')
        {
            return None;
        }
        let mut parts: Vec<&str> = call.split('/').collect();
        // MM and AM before a callsign are operating prefixes (Scotland and
        // Spain). As suffixes they mean maritime or aeronautical mobile.
        if parts.iter().any(|part| part.is_empty())
            || parts
                .iter()
                .skip(1)
                .any(|part| matches!(*part, "MM" | "AM"))
            || (matches!(parts[0], "MM" | "AM")
                && !parts.get(1).is_some_and(|part| complete_call(part)))
        {
            return None;
        }
        if let Some(alias) = self.exact.get(&call) {
            return self.resolve(alias);
        }
        if parts.len() > 3 {
            return None;
        }
        if let Some((base, suffix)) = call.rsplit_once('/')
            && portable_suffix(suffix)
        {
            parts.pop();
            if let Some(alias) = self.exact.get(base) {
                return self.resolve(alias);
            }
        }
        let operating = match parts.as_slice() {
            [only] => *only,
            [a, b] if complete_call(a) && !complete_call(b) => *b,
            [a, b] if !complete_call(a) && complete_call(b) => *a,
            [a, b]
                if self.prefixes.contains_key(*a)
                    && !self.prefixes.contains_key(*b)
                    && complete_call(b) =>
            {
                *a
            }
            [a, b]
                if self.prefixes.contains_key(*b)
                    && !self.prefixes.contains_key(*a)
                    && complete_call(a) =>
            {
                *b
            }
            _ => return None,
        };
        if parts.len() == 1 && operating.starts_with("KG4") && operating.len() != 5 {
            return self.resolve(self.prefixes.get("K")?);
        }
        let alias = (1..=operating.len())
            .rev()
            .find_map(|len| self.prefixes.get(&operating[..len]))?;
        self.resolve(alias)
    }

    fn resolve(&self, alias: &Alias) -> Option<Entity> {
        let base = &self.entities[alias.entity];
        if !base.dxcc {
            return None;
        }
        let mut entity = base.clone();
        entity.cq_zone = alias.cq_zone.unwrap_or(base.cq_zone);
        entity.itu_zone = alias.itu_zone.unwrap_or(base.itu_zone);
        if let Some(continent) = alias.continent {
            continent.clone_into(&mut entity.continent);
        }
        Some(entity)
    }
}

fn read_cty_file(path: &Path) -> crate::Result<String> {
    let (file, metadata) = match crate::regular_file::open(path, "file") {
        Err(e) if e.kind() == std::io::ErrorKind::InvalidInput => {
            return Err("not a regular file".into());
        }
        other => other?,
    };
    if metadata.len() > MAX_CTY_BYTES as u64 {
        return Err(CTY_TOO_LARGE.into());
    }
    let mut text = String::new();
    file.take(MAX_CTY_BYTES as u64 + 1)
        .read_to_string(&mut text)?;
    Ok(text)
}

fn csv_fields(line: &str) -> Result<Vec<String>, ParseError> {
    let mut fields = vec![String::new()];
    let mut quoted = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                chars.next();
                fields.last_mut().unwrap().push('"');
            }
            '"' => quoted = !quoted,
            ',' if !quoted => fields.push(String::new()),
            c => fields.last_mut().unwrap().push(c),
        }
    }
    if quoted {
        return Err(ParseError("invalid CTY CSV"));
    }
    Ok(fields)
}

fn portable_suffix(value: &str) -> bool {
    matches!(
        value,
        "P" | "M"
            | "A"
            | "Q"
            | "R"
            | "QRP"
            | "FD"
            | "FF"
            | "LH"
            | "LT"
            | "LGT"
            | "0"
            | "1"
            | "2"
            | "3"
            | "4"
            | "5"
            | "6"
            | "7"
            | "8"
            | "9"
    )
}

fn complete_call(value: &str) -> bool {
    value.bytes().any(|c| c.is_ascii_digit())
        && value
            .bytes()
            .last()
            .is_some_and(|c| c.is_ascii_alphabetic())
}

fn zone(value: &str, max: u8) -> Result<u8, ParseError> {
    value
        .parse::<u8>()
        .ok()
        .filter(|&n| n > 0 && n <= max)
        .ok_or(ParseError("invalid CTY zone"))
}

fn continent(value: &str) -> Result<&'static str, ParseError> {
    ["AF", "AN", "AS", "EU", "NA", "OC", "SA"]
        .into_iter()
        .find(|code| value.eq_ignore_ascii_case(code))
        .ok_or(ParseError("invalid CTY continent"))
}

fn parse_alias(token: &str, entity: usize) -> Result<(String, bool, Alias), ParseError> {
    let (exact, token) = match token.strip_prefix('=') {
        Some(value) => (true, value),
        None => (false, token),
    };
    let end = token.find(['(', '[', '{', '<', '~']).unwrap_or(token.len());
    let key = &token[..end];
    if key.is_empty() || !key.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'/') {
        return Err(ParseError("invalid CTY alias"));
    }
    let mut alias = Alias {
        entity,
        cq_zone: None,
        itu_zone: None,
        continent: None,
    };
    let mut rest = &token[end..];
    while !rest.is_empty() {
        let start = rest.as_bytes()[0] as char;
        let close = match start {
            '(' => ')',
            '[' => ']',
            '{' => '}',
            '<' => '>',
            '~' => '~',
            _ => return Err(ParseError("invalid CTY override")),
        };
        let index = rest[1..]
            .find(close)
            .ok_or(ParseError("unterminated CTY override"))?
            + 1;
        let value = &rest[1..index];
        match start {
            '(' => alias.cq_zone = Some(zone(value, 40)?),
            '[' => alias.itu_zone = Some(zone(value, 90)?),
            '{' => alias.continent = Some(continent(value)?),
            _ => {}
        }
        rest = &rest[index + 1..];
    }
    Ok((key.to_ascii_uppercase(), exact, alias))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_file_resolves_real_exceptions_and_portable_calls() {
        let cty = CountryFile::bundled();
        for (call, prefix) in [
            ("9M6/N1UR", "1S"),
            ("9M6/N1UR/QRP", "1S"),
            ("9M2/PG5M", "1S"),
            ("9M2/PG5M/6", "9M6"),
            ("GM0GFL/P", "GM"),
            ("9M6AAA", "9M6"),
            ("OR4TN", "CE9"),
            ("OR4TN/P", "CE9"),
            ("VP2E/K0EDL", "VP2E"),
            ("K0EDL/VP2E/P", "VP2E"),
            ("K0EDL/P", "K"),
            ("EA8/W1AW/P", "EA8"),
            ("W1AW", "K"),
            ("W1AW/P", "K"),
            ("9A/K1ABC", "9A"),
            ("K1ABC/9A", "9A"),
            ("9A/K1ABC/P", "9A"),
            ("K1ABC/9A/P", "9A"),
            ("VP2V/K1ABC", "VP2V"),
            ("K1ABC/VP2V", "VP2V"),
            ("VP2V/K1ABC/P", "VP2V"),
            ("K1ABC/VP2V/P", "VP2V"),
            ("W1A/VE3", "VE"),
            ("VE3/W1A", "VE"),
            ("W1A/VE3/P", "VE"),
            ("W1A/P", "K"),
            ("W1A/M", "K"),
            ("W1A/QRP", "K"),
            ("W1A/4", "K"),
            ("KG4ZZ", "KG4"),
            ("KG4ABC", "K"),
            ("RX6DL/8/P/QRP", "UA9"),
        ] {
            assert_eq!(
                cty.lookup(call).map(|e| e.prefix),
                Some(prefix.into()),
                "{call}"
            );
        }
        for call in [
            "K0EDL/MM",
            "K0EDL/AM",
            "W1AW/MM",
            "W1AW/AM",
            "IT9ABC",
            "000000",
            "",
            "/",
            "K0EDL//P",
            "GM0GFL",
            "!",
            "K0EDL/AM/P",
        ] {
            assert!(cty.lookup(call).is_none(), "{call}");
        }
        let antarctica = cty.lookup("OR4TN").unwrap();
        assert_eq!((antarctica.cq_zone, antarctica.itu_zone), (38, 67));
        assert_eq!(antarctica.dxcc_code, Some(13));
        assert_eq!(cty.lookup("9V1AA").unwrap().continent, "AS");
        assert_eq!(cty.lookup("9V1AA").unwrap().dxcc_code, Some(381));
    }

    #[test]
    fn mobile_suffixes_can_be_operating_prefixes_before_a_call() {
        let file = CountryFile::bundled();
        for (call, prefix) in [
            ("MM/F5BLC/P", "GM"),
            ("MM/DL5SE/LH", "GM"),
            ("mm/k0edl", "GM"),
            ("AM/K0EDL", "EA"),
            ("AM/K0EDL/QRP", "EA"),
        ] {
            assert_eq!(
                file.lookup(call).map(|e| e.prefix),
                Some(prefix.into()),
                "{call}"
            );
        }
        for call in [
            "MM",
            "AM",
            "MM/P",
            "AM/1",
            "MM/AM",
            "MM/DJ6OZ", // Exact non-DXCC Shetland entry takes precedence over Scotland.
            "MM/DJ6OZ/P",
            "mm/dj6oz/qrp",
            "AM/K0EDL/MM",
            "K0EDL/AM/P",
            "N2NL/MM",
            "NQ4I/AM",
        ] {
            assert!(file.lookup(call).is_none(), "{call}");
        }
    }

    #[test]
    fn parser_respects_first_duplicate_and_rejects_truncated_input() {
        let data = "One: 14: 27: EU: 0: 0: 0: F:\n F,=F1ABC(15)[28]{AF};\nTwo: 5: 8: NA: 0: 0: 0: K:\n K,=F1ABC;\n";
        let file = CountryFile::parse(data).unwrap();
        let entity = file.lookup("F1ABC").unwrap();
        assert_eq!(
            (
                entity.prefix.as_str(),
                entity.cq_zone,
                entity.itu_zone,
                entity.continent.as_str()
            ),
            ("F", 15, 28, "AF")
        );
        for input in [
            "",
            "One: 14: 27: EU: 0: 0: 0: F:\nF,",
            "One: 14: 27: EU: 0: 0: 0: F:\nF(99);",
            "One: 14: 27: EU: 0: 0: 0: F:\nF[3;",
            "One: 14: 27: EU: 0: 0: 0: F:\nF,f[91];",
        ] {
            assert!(CountryFile::parse(input).is_err(), "{input}");
        }
    }

    #[test]
    fn lookup_applies_only_the_winning_alias_overrides() {
        let data = "Home: 5: 8: na: 37: 95: 0: K:\n\
                    k(4)[7]{oc},K1[9]<ignored>~local~,=k1abc(31)(32)[11]{as}{eu},\n\
                    =K1ABC/P{SA};\n\
                    Bay: 8: 11: NA: 20: 75: 0: KG4:\n\
                    KG4,=KG4XYZ[12];\n\
                    Other: 3: 6: NA: 0: 0: 0: *W:\n\
                    K19,=K1ZZZ;";
        let file = CountryFile::parse(data).unwrap();
        for (call, prefix, cq, itu, continent) in [
            ("K1ABC/P", "K", 5, 8, "SA"),
            ("k1abc/qrp", "K", 32, 11, "EU"),
            ("K1DEF", "K", 5, 9, "NA"),
            ("KG4ZZ", "KG4", 8, 11, "NA"),
            ("KG4XYZ", "KG4", 8, 12, "NA"),
            ("KG4ABC", "K", 4, 7, "OC"),
        ] {
            let entity = file.lookup(call).unwrap();
            assert_eq!(
                (
                    entity.prefix.as_str(),
                    entity.cq_zone,
                    entity.itu_zone,
                    entity.continent.as_str()
                ),
                (prefix, cq, itu, continent),
                "{call}"
            );
        }
        let entity = file.lookup("K1DEF").unwrap();
        assert_eq!((entity.latitude, entity.longitude), (37.0, -95.0));
        assert!(file.lookup("K19ABC").is_none());
        assert!(file.lookup("K1ZZZ").is_none());
    }

    #[test]
    fn csv_and_entity_count_use_distinct_prefixes_of_referenced_headers() {
        let data = "First: 14: 27: EU: 0: 0: 0: F:\n\
                    F(15),=F1ABC[28],\n\
                    f;\n\
                    Shadowed: 5: 8: NA: 0: 0: 0: Y:\n\
                    f,=f1abc;\n\
                    Empty: 5: 8: NA: 0: 0: 0: Z:\n\
                    ;\n\
                    Second: 16: 29: EU: 0: 0: 0: f:\n\
                    F,FG{af};\n\
                    Exact only: 5: 8: NA: 0: 0: 0: K:\n\
                    =F1XYZ;\n\
                    Other: 3: 6: NA: 0: 0: 0: *W:\n\
                    W;";
        let csv = "f,France,227\nK,United States,291\n*W,Other,123\nEX,Extra,99\n";
        let file = CountryFile::parse_with_csv(data, csv).unwrap();
        assert_eq!(file.entities.len(), 4);
        assert_eq!(file.entity_count(), 3);
        for (call, name, code, cq, itu, continent) in [
            ("F2A", "First", 227, 15, 27, "EU"),
            ("F1ABC", "First", 227, 14, 28, "EU"),
            ("FG2A", "Second", 227, 16, 29, "AF"),
            ("F1XYZ", "Exact only", 291, 5, 8, "NA"),
        ] {
            let entity = file.lookup(call).unwrap();
            assert_eq!(
                (
                    entity.name.as_str(),
                    entity.dxcc_code,
                    entity.cq_zone,
                    entity.itu_zone,
                    entity.continent.as_str()
                ),
                (name, Some(code), cq, itu, continent),
                "{call}"
            );
        }
        assert!(CountryFile::parse_with_csv(data, "F,First,227\n*W,Other,123").is_err());
        assert!(CountryFile::parse_with_csv(data, "F,First,227\nK,Exact,291").is_err());
        assert!(CountryFile::parse_with_csv(data, &format!("{csv}F,Duplicate,227")).is_err());
    }

    #[test]
    fn refreshed_csv_supplies_codes_and_rejects_mismatched_data() {
        let data = "One: 14: 27: EU: 0: 0: 0: F:\n F;\n";
        let file = CountryFile::parse_with_csv(data, "F,\"France, test\",227,EU\n").unwrap();
        assert_eq!(file.lookup("F1ABC").unwrap().dxcc_code, Some(227));
        assert!(CountryFile::parse_with_csv(data, "K,United States,291,NA\n").is_err());
        assert!(CountryFile::parse_big_cty(data, "F,France,227\n").is_err());
        let saved =
            CountryFile::parse_with_csv(&format!("\u{feff}{data}"), "\u{feff}F,France,227\r\n")
                .unwrap();
        assert_eq!(saved.lookup("F1ABC"), file.lookup("F1ABC"));
    }

    #[test]
    fn big_cty_import_accepts_the_byte_limit_for_each_file() {
        let mut dat = BUNDLED_CTY.to_owned();
        let mut csv = BUNDLED_CODES
            .lines()
            .map(|line| {
                let (prefix, code) = line.split_once(' ').unwrap();
                format!("{prefix},entity,{code}\n")
            })
            .collect::<String>();
        for text in [&mut dat, &mut csv] {
            text.extend(std::iter::repeat_n(' ', 5_000_000 - text.len()));
        }
        let actual = CountryFile::parse_big_cty(&dat, &csv).unwrap();
        assert!(actual.entity_count() >= 300);
        assert_eq!(actual.lookup("OR4TN").unwrap().dxcc_code, Some(13));
        dat.push(' ');
        assert!(CountryFile::parse_big_cty(&dat, &csv).is_err());
        dat.pop();
        csv.push(' ');
        assert!(CountryFile::parse_big_cty(&dat, &csv).is_err());
    }

    #[test]
    fn malformed_input_and_calls_do_not_panic() {
        let sample = b"One: 14: 27: EU: 0: 0: 0: F:\n F,=F1ABC(15)[28]{AF};\n";
        let mut seed = 0x41c64e6du32;
        let cty = CountryFile::bundled();
        for _ in 0..2000 {
            let mut bytes = sample.to_vec();
            for _ in 0..4 {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                let index = seed as usize % bytes.len();
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                bytes[index] = (seed >> 24) as u8;
            }
            let input = String::from_utf8_lossy(&bytes);
            let _ = CountryFile::parse(&input);
            let _ = cty.lookup(&input);
        }
    }
}
