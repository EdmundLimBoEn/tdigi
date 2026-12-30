//! Sender identity from FT8/FT4 tokens or JS8 frame metadata.
use serde::Serialize;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ParsedMessage {
    pub sender: String,
    pub addressee: Option<String>,
    pub grid: Option<String>,
    pub cq: bool,
}

impl ParsedMessage {
    /// JS8 free text can look like an FT exchange without identifying its sender.
    pub fn from_decode(decode: &crate::Decode) -> Option<Self> {
        use crate::decoder::Mode;

        match decode.mode {
            Mode::Ft8 | Mode::Ft4 => parse_message(&decode.message),
            mode if mode.js8_speed().is_some() => {
                let meta = decode.js8.as_ref()?;
                let sender = meta.sender.as_deref()?;
                if !meta.complete || decode.low_confidence || !valid_call(sender) {
                    return None;
                }
                Some(Self {
                    sender: sender.trim().to_ascii_uppercase(),
                    addressee: None,
                    grid: None,
                    cq: meta.cq,
                })
            }
            _ => None,
        }
    }
}

pub fn normalize_grid(grid: &str) -> Option<String> {
    if grid.chars().any(char::is_control) {
        return None;
    }
    let grid = grid.trim();
    let b = grid.as_bytes();
    if !matches!(b.len(), 4 | 6)
        || !b[..2]
            .iter()
            .all(|x| matches!(x.to_ascii_uppercase(), b'A'..=b'R'))
        || !b[2..4].iter().all(u8::is_ascii_digit)
        || !b[4..]
            .iter()
            .all(|x| matches!(x.to_ascii_uppercase(), b'A'..=b'X'))
    {
        return None;
    }
    Some(format!(
        "{}{}",
        grid[..4].to_ascii_uppercase(),
        grid[4..].to_ascii_lowercase()
    ))
}

fn protocol_token(token: &str) -> bool {
    matches!(token, "RR73" | "RRR" | "73" | "CQ" | "DE" | "QRZ")
}

pub fn valid_call(call: &str) -> bool {
    if call.chars().any(char::is_control) {
        return false;
    }
    let call = call.trim().to_ascii_uppercase();
    !call.is_empty()
        && call.len() <= 32
        && !protocol_token(&call)
        && call
            .split('/')
            .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_alphanumeric()))
        && call.split('/').any(|part| {
            part.as_bytes().iter().enumerate().any(|(i, b)| {
                b.is_ascii_digit()
                    && part.as_bytes()[..i].iter().any(u8::is_ascii_alphabetic)
                    && part.as_bytes()[i + 1..].iter().any(u8::is_ascii_alphabetic)
            })
        })
}

pub(crate) fn ft_call(call: &str) -> bool {
    use crate::dxcc::CountryFile;
    static COUNTRIES: std::sync::LazyLock<CountryFile> =
        std::sync::LazyLock::new(CountryFile::bundled);
    valid_call(call) || ((3..=11).contains(&call.len()) && COUNTRIES.has_exact_call(call))
}

fn call(token: &str) -> Option<String> {
    let token = token
        .strip_prefix('<')
        .and_then(|token| token.strip_suffix('>'))
        .unwrap_or(token);
    ft_call(token).then(|| token.to_ascii_uppercase())
}

fn addressee(token: &str) -> Option<Option<String>> {
    match token {
        "<...>" | "DE" | "QRZ" => Some(None),
        _ => call(token).map(Some),
    }
}

fn contest_exchange(class: &str, section: &str) -> bool {
    let letters = section.bytes().all(|b| b.is_ascii_uppercase());
    match class.as_bytes() {
        [b'5', b'2'..=b'9', b'9'] => {
            (section.len() == 2 && letters)
                || (section.len() == 4 && section.bytes().all(|b| b.is_ascii_digit()))
        }
        [number @ .., b'A'..=b'H'] => {
            (1..=2).contains(&number.len())
                && number.iter().all(u8::is_ascii_digit)
                && (2..=3).contains(&section.len())
                && letters
        }
        _ => false,
    }
}

fn cq_modifier(token: &str) -> bool {
    (token.len() <= 4 && token.bytes().all(|b| b.is_ascii_uppercase()))
        || (token.len() == 3 && token.bytes().all(|b| b.is_ascii_digit()))
}

fn report(token: &str) -> bool {
    let token = token.strip_prefix('R').unwrap_or(token);
    token.len() == 3
        && token.starts_with(['+', '-'])
        && token.as_bytes()[1..].iter().all(u8::is_ascii_digit)
}

// Standard messages have at most two prefix characters and three suffix
// letters around the area digit.
fn fits_standard_call(call: &str) -> bool {
    let base = call
        .strip_suffix("/P")
        .or_else(|| call.strip_suffix("/R"))
        .unwrap_or(call);
    // WSJT-X reserves Q prefixes other than its QU1RK placeholder.
    if base.starts_with('Q') && !base.starts_with("QU1RK") {
        return false;
    }
    let Some(area) = base.rfind(|c: char| c.is_ascii_digit()) else {
        return false;
    };
    let prefix = &base[..area];
    let suffix = &base[area + 1..];
    matches!(area, 1 | 2)
        && prefix.bytes().all(|b| b.is_ascii_alphanumeric())
        && (1..=3).contains(&suffix.len())
        && suffix.bytes().all(|b| b.is_ascii_uppercase())
}

pub fn parse_message(message: &str) -> Option<ParsedMessage> {
    if !message.is_ascii() || message.len() > 96 || message.chars().any(char::is_control) {
        return None;
    }
    let upper = message.to_ascii_uppercase();
    let tokens: Vec<_> = upper.split_ascii_whitespace().collect();
    let parsed = match tokens.as_slice() {
        ["CQ", rest @ ..] => {
            let parts = if rest.len() > 1 && cq_modifier(rest[0]) && !ft_call(rest[0]) {
                &rest[1..]
            } else {
                rest
            };
            let (sender, grid) = match parts {
                [sender] => (call(sender)?, None),
                [sender, grid] if !protocol_token(grid) => {
                    (call(sender)?, Some(normalize_grid(grid)?))
                }
                _ => return None,
            };
            Some(ParsedMessage {
                sender,
                addressee: None,
                grid,
                cq: true,
            })
        }
        [first, "RR73;", recipient, fox, snr] if fox.starts_with('<') && report(snr) => {
            addressee(first)?;
            Some(ParsedMessage {
                sender: call(fox)?,
                addressee: addressee(recipient)?,
                grid: None,
                cq: false,
            })
        }
        [sender, grid, power @ ..]
            if sender.starts_with('<')
                && !protocol_token(grid)
                && normalize_grid(grid).is_some()
                && (power.is_empty()
                    || matches!(power, [dbm] if grid.len() == 4 && dbm.parse::<u8>().is_ok_and(|n| n <= 60))) =>
        {
            Some(ParsedMessage {
                sender: call(sender)?,
                addressee: None,
                grid: normalize_grid(grid),
                cq: false,
            })
        }
        ["TU;", recipient, sender, exchange @ ..] | [recipient, sender, exchange @ ..] => {
            let grid = match exchange {
                [] if recipient.starts_with('<') || sender.starts_with('<') => None,
                [token] if report(token) || matches!(*token, "RRR" | "RR73" | "73") => None,
                [grid] | ["R", grid] if !protocol_token(grid) => Some(normalize_grid(grid)?),
                [serial, grid] | ["R", serial, grid]
                    if recipient.starts_with('<')
                        && sender.starts_with('<')
                        && grid.len() == 6
                        && serial.len() == 6
                        && serial.bytes().all(|b| b.is_ascii_digit())
                        && (52..=59).contains(&serial[..2].parse::<u8>().ok()?)
                        && serial[2..].parse::<u16>().ok()? <= 2047 =>
                {
                    Some(normalize_grid(grid)?)
                }
                [class, section] | ["R", class, section]
                    if (recipient.starts_with('<') || sender.starts_with('<'))
                        && contest_exchange(class, section) =>
                {
                    None
                }
                _ => return None,
            };
            Some(ParsedMessage {
                sender: call(sender)?,
                addressee: addressee(recipient)?,
                grid,
                cq: false,
            })
        }
        _ => None,
    }?;

    // jt9 doesn't label free text. Within its 13-character limit a word like
    // QSY2M can look like a station. Bare type 4 CQs need at least five
    // characters except exact CTY entries. Brackets identify resolved hashes.
    if upper.trim().len() <= 13
        && !upper.contains(['<', '>'])
        && !matches!(tokens.as_slice(), ["CQ", sender] if sender.len() >= 5 || !valid_call(sender))
    {
        // A modified CQ cannot encode /P or /R without a grid.
        if parsed.cq && parsed.grid.is_none() && parsed.sender.contains('/') {
            return None;
        }
        if !fits_standard_call(&parsed.sender)
            || parsed
                .addressee
                .as_deref()
                .is_some_and(|call| !fits_standard_call(call))
        {
            return None;
        }
    }
    Some(parsed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn directed_sender_and_grid_are_never_reversed() {
        let m = parse_message("K1ABC W1AW -13").unwrap();
        assert_eq!(m.sender, "W1AW");
        assert_eq!(m.addressee.as_deref(), Some("K1ABC"));
        assert_eq!(m.grid, None);
        assert_eq!(parse_message("K1ABC W1AW RR73").unwrap().grid, None);
        assert_eq!(
            parse_message("CQ DX W1AW FN31").unwrap().grid.as_deref(),
            Some("FN31")
        );
        assert_eq!(
            parse_message("CQ 123 3DA0XYZ/P KG53ab").unwrap().sender,
            "3DA0XYZ/P"
        );
        assert_eq!(parse_message("CQ W1AW FN31").unwrap().sender, "W1AW");
        assert_eq!(
            parse_message("CQ DX <EA8/W1AW> FN31").unwrap().sender,
            "EA8/W1AW"
        );
        assert_eq!(
            parse_message("K1ABC W1AW R FN31").unwrap().grid.as_deref(),
            Some("FN31")
        );
        for message in [
            "CQ W1AW RR73",
            "CQ W1AW",
            "CQ W1AW FN31 73",
            "CQ <...> FN31",
            "CQ FN31",
            "W1AW HELLO FN31",
            "HELLO W1AW",
            "K1ABC W1AW ?????",
            "CQ DX <...> FN31",
        ] {
            if message == "CQ W1AW" {
                assert!(parse_message(message).is_some());
            } else {
                assert!(parse_message(message).is_none(), "{message}");
            }
        }
    }

    #[test]
    fn short_free_text_must_not_identify_a_sender() {
        for message in [
            "W1AW QSY2M 73",
            "W1AW QRP5W 73",
            "QSY2M W1AW 73",
            "CQ Q1A",
            "CQ Q5W",
            "CQ QR5W",
            "CQ DX 3DA0A",
            "CQ DX 3XA1ABC",
            "3DA0A W1AW 73",
            "K1A 3XA1A 73",
            "CQ DX FN42AA",
            "CQ DX GB22GD",
            "cq dx GB22GD ",
            "CQ DX E51D/P",
            "CQ DX W1A/R",
            "K1A Q5W 73",
            "W1A QR5W 73",
            "K1A W1ABCD 73",
        ] {
            assert_eq!(parse_message(message), None, "{message}");
        }
        for (message, sender) in [
            ("CQ 3DA0A", "3DA0A"),
            ("CQ 3XA1ABC", "3XA1ABC"),
            ("CQ K1A", "K1A"),
            ("CQ W1AW", "W1AW"),
            ("CQ 3X1ABC KG53", "3X1ABC"),
            ("CQ GB22GD", "GB22GD"),
            ("CQ FN42AA", "FN42AA"),
            ("CQ DX A61AA", "A61AA"),
            ("CQ DX 3X1ABC", "3X1ABC"),
            ("CQ E51D/P", "E51D/P"),
            ("CQ DX E51D/P BG08", "E51D/P"),
            ("CQ W1A/R FN42", "W1A/R"),
            ("K1A QU1RK 73", "QU1RK"),
            ("CQ W1ABCD", "W1ABCD"),
            ("K1A W1AW/P 73", "W1AW/P"),
            ("W1AW <GB22GD> 73", "GB22GD"),
            ("<W1AW> GB22GD 73", "GB22GD"),
        ] {
            assert_eq!(parse_message(message).unwrap().sender, sender, "{message}");
        }
    }

    #[test]
    fn accepted_identity_preserves_complete_compound_call() {
        for call in ["3DA0XYZ/P", "N1DQ", "EA8/W1AW", "t603u"] {
            assert!(valid_call(call));
        }
        for call in [
            "RR73",
            "ABC",
            "1234",
            "W1AW//P",
            "W1AW\nXYZ",
            "FN31",
            "ABC123",
        ] {
            assert!(!valid_call(call), "{call}");
        }
        assert_eq!(normalize_grid("fn42HN").as_deref(), Some("FN42hn"));
        for grid in ["SS12", "FN42zy", "FN42h", "FN_2", ""] {
            assert_eq!(normalize_grid(grid), None, "{grid}");
        }
    }
}
