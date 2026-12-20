use serde::Serialize;
use std::{collections::HashMap, fmt, fs::OpenOptions, io::Read, path::Path};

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
    exact: HashMap<String, Entity>,
    prefixes: HashMap<String, Entity>,
}

impl CountryFile {
    pub fn bundled() -> Self {
        let mut result = Self::parse(BUNDLED_CTY).expect("bundled CTY data is valid");
        let codes: HashMap<_, _> = BUNDLED_CODES
            .lines()
            .filter_map(|line| {
                let (prefix, code) = line.split_once(' ')?;
                Some((prefix, code.parse::<u16>().ok()?))
            })
            .collect();
        for entity in result
            .exact
            .values_mut()
            .chain(result.prefixes.values_mut())
        {
            entity.dxcc_code = codes.get(entity.prefix.as_str()).copied();
        }
        result
    }

    pub fn parse(data: &str) -> Result<Self, ParseError> {
        let mut file = Self {
            exact: HashMap::new(),
            prefixes: HashMap::new(),
        };
        let mut current: Option<Entity> = None;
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
                    continent: continent(fields[3])?,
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
                    let (key, exact, entity) = parse_alias(token, current.as_ref().unwrap())?;
                    let map = if exact {
                        &mut file.exact
                    } else {
                        &mut file.prefixes
                    };
                    map.entry(key).or_insert(entity);
                }
                if done {
                    current = None;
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
        for entity in countries
            .exact
            .values_mut()
            .chain(countries.prefixes.values_mut())
        {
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
        self.exact
            .values()
            .chain(self.prefixes.values())
            .map(|entity| &entity.prefix)
            .collect::<std::collections::HashSet<_>>()
            .len()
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
        if parts.iter().any(|part| part.is_empty())
            || parts.iter().any(|part| matches!(*part, "MM" | "AM"))
        {
            return None;
        }
        if let Some(entity) = self.exact.get(&call) {
            return entity.dxcc.then(|| entity.clone());
        }
        if parts.len() > 3 {
            return None;
        }
        if parts.len() > 1 && portable_suffix(parts[parts.len() - 1]) {
            parts.pop();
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
        if parts.len() == 1 {
            if let Some(entity) = self.exact.get(operating) {
                return entity.dxcc.then(|| entity.clone());
            }
            if operating.starts_with("KG4") && operating.len() != 5 {
                return self.prefixes.get("K").filter(|entity| entity.dxcc).cloned();
            }
        }
        (1..=operating.len())
            .rev()
            .find_map(|len| self.prefixes.get(&operating[..len]))
            .filter(|entity| entity.dxcc)
            .cloned()
    }
}

fn read_cty_file(path: &Path) -> crate::Result<String> {
    if !path.metadata()?.is_file() {
        return Err("not a regular file".into());
    }
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        // A FIFO substituted after the path check must not wait for a writer.
        options.custom_flags(libc::O_NONBLOCK);
    }
    let file = options.open(path)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() {
        return Err("not a regular file".into());
    }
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

fn continent(value: &str) -> Result<String, ParseError> {
    let value = value.to_ascii_uppercase();
    if ["AF", "AN", "AS", "EU", "NA", "OC", "SA"].contains(&value.as_str()) {
        Ok(value)
    } else {
        Err(ParseError("invalid CTY continent"))
    }
}

fn parse_alias(token: &str, base: &Entity) -> Result<(String, bool, Entity), ParseError> {
    let token = token.to_ascii_uppercase();
    let (exact, token) = match token.strip_prefix('=') {
        Some(value) => (true, value),
        None => (false, token.as_str()),
    };
    let end = token.find(['(', '[', '{', '<', '~']).unwrap_or(token.len());
    let key = &token[..end];
    if key.is_empty() || !key.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'/') {
        return Err(ParseError("invalid CTY alias"));
    }
    let mut result = base.clone();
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
            '(' => result.cq_zone = zone(value, 40)?,
            '[' => result.itu_zone = zone(value, 90)?,
            '{' => result.continent = continent(value)?,
            _ => {}
        }
        rest = &rest[index + 1..];
    }
    Ok((key.to_string(), exact, result))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_file_resolves_real_exceptions_and_portable_calls() {
        let cty = CountryFile::bundled();
        for (call, prefix) in [
            ("9M6/N1UR", "1S"),
            ("9M6AAA", "9M6"),
            ("OR4TN", "CE9"),
            ("VP2E/K0EDL", "VP2E"),
            ("K0EDL/VP2E/P", "VP2E"),
            ("K0EDL/P", "K"),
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
            "",
            "/",
            "K0EDL//P",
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
        ] {
            assert!(CountryFile::parse(input).is_err(), "{input}");
        }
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
