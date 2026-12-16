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

fn call(token: &str) -> Option<String> {
    let token = token
        .strip_prefix('<')
        .and_then(|token| token.strip_suffix('>'))
        .unwrap_or(token);
    valid_call(token).then(|| token.to_ascii_uppercase())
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

pub fn parse_message(message: &str) -> Option<ParsedMessage> {
    if !message.is_ascii() || message.len() > 96 || message.chars().any(char::is_control) {
        return None;
    }
    let upper = message.to_ascii_uppercase();
    let tokens: Vec<_> = upper.split_ascii_whitespace().collect();
    match tokens.as_slice() {
        ["CQ", rest @ ..] => {
            let parts = if rest.first().is_some_and(|t| cq_modifier(t)) {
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
        [recipient, sender, "R", grid] => Some(ParsedMessage {
            sender: call(sender)?,
            addressee: Some(call(recipient)?),
            grid: Some((!protocol_token(grid)).then(|| normalize_grid(grid))??),
            cq: false,
        }),
        [recipient, sender, exchange] => {
            let addressee = call(recipient)?;
            let sender = call(sender)?;
            let grid = if report(exchange) || matches!(*exchange, "RRR" | "RR73" | "73") {
                None
            } else {
                Some(normalize_grid(exchange)?)
            };
            Some(ParsedMessage {
                sender,
                addressee: Some(addressee),
                grid,
                cq: false,
            })
        }
        _ => None,
    }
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
