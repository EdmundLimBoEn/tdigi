//! WSJT-X UDP protocol: a type-2 Decode parser and, in [encode], the
//! outgoing message encoders. No socket is created here.

pub mod encode;
pub mod logged;

use crate::decoder::Mode;
use std::{error::Error, fmt};

pub const MAGIC: u32 = 0xADBC_CBDA;
const DECODE_TYPE: u32 = 2;

#[derive(Clone, Debug, PartialEq)]
pub struct WsjtDecode {
    pub schema: u32,
    pub id: String,
    pub new: bool,
    /// Milliseconds since UTC midnight; the datagram supplies no date.
    pub time_ms: u32,
    pub snr_db: i32,
    pub dt_s: f64,
    pub df_hz: u32,
    pub mode: Mode,
    pub message: String,
    pub low_confidence: Option<bool>,
    pub off_air: Option<bool>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ParseError {
    Truncated,
    BadMagic,
    UnsupportedSchema(u32),
    InvalidField(&'static str),
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Truncated => f.write_str("truncated WSJT-X datagram"),
            Self::BadMagic => f.write_str("invalid WSJT-X protocol magic"),
            Self::UnsupportedSchema(schema) => write!(f, "unsupported WSJT-X schema {schema}"),
            Self::InvalidField(name) => write!(f, "invalid WSJT-X field {name}"),
        }
    }
}

impl Error for ParseError {}

type Parsed<T> = std::result::Result<T, ParseError>;

fn valid_decode_text(value: &str) -> bool {
    !value.is_empty() && !value.chars().any(char::is_control)
}

struct Cursor<'a> {
    rest: &'a [u8],
}

impl<'a> Cursor<'a> {
    fn take(&mut self, count: usize) -> Parsed<&'a [u8]> {
        let (field, rest) = self
            .rest
            .split_at_checked(count)
            .ok_or(ParseError::Truncated)?;
        self.rest = rest;
        Ok(field)
    }

    fn u32(&mut self) -> Parsed<u32> {
        Ok(u32::from_be_bytes(self.take(4)?.try_into().unwrap()))
    }

    fn i32(&mut self) -> Parsed<i32> {
        Ok(i32::from_be_bytes(self.take(4)?.try_into().unwrap()))
    }

    fn f64(&mut self) -> Parsed<f64> {
        Ok(f64::from_be_bytes(self.take(8)?.try_into().unwrap()))
    }

    fn boolean(&mut self, name: &'static str) -> Parsed<bool> {
        match self.take(1)?[0] {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(ParseError::InvalidField(name)),
        }
    }

    fn optional_bool(&mut self, name: &'static str) -> Parsed<Option<bool>> {
        if self.rest.is_empty() {
            Ok(None)
        } else {
            self.boolean(name).map(Some)
        }
    }

    fn required_string(&mut self, name: &'static str) -> Parsed<String> {
        let len = self.u32()?;
        if len == u32::MAX {
            return Err(ParseError::InvalidField(name));
        }
        let bytes = self.take(usize::try_from(len).map_err(|_| ParseError::Truncated)?)?;
        let value = std::str::from_utf8(bytes).map_err(|_| ParseError::InvalidField(name))?;
        if !valid_decode_text(value) {
            return Err(ParseError::InvalidField(name));
        }
        Ok(value.to_owned())
    }
}

// WSJT-X reads Decode delta time into a float even though QDataStream
// carries a double. Narrow only for validation, preserving the wire value.
fn valid_decode_dt(dt_s: f64) -> bool {
    (dt_s as f32).is_finite()
}

pub fn parse_decode(datagram: &[u8]) -> Parsed<Option<WsjtDecode>> {
    let mut input = Cursor { rest: datagram };
    if input.u32()? != MAGIC {
        return Err(ParseError::BadMagic);
    }
    let schema = input.u32()?;
    if !matches!(schema, 2 | 3) {
        return Err(ParseError::UnsupportedSchema(schema));
    }
    if input.u32()? != DECODE_TYPE {
        return Ok(None);
    }

    let id = input.required_string("id")?;
    let new = input.boolean("new")?;
    let time_ms = input.u32()?;
    if time_ms >= 86_400_000 {
        return Err(ParseError::InvalidField("time"));
    }
    let snr_db = input.i32()?;
    let dt_s = input.f64()?;
    if !valid_decode_dt(dt_s) {
        return Err(ParseError::InvalidField("dt"));
    }
    let df_hz = input.u32()?;
    let mode = match input.required_string("mode")?.as_str() {
        "~" | "FT8" => Mode::Ft8,
        "+" | "FT4" => Mode::Ft4,
        _ => return Err(ParseError::InvalidField("mode")),
    };
    let message = input.required_string("message")?;
    let low_confidence = input.optional_bool("low_confidence")?;
    let off_air = input.optional_bool("off_air")?;

    Ok(Some(WsjtDecode {
        schema,
        id,
        new,
        time_ms,
        snr_db,
        dt_s,
        df_hz,
        mode,
        message,
        low_confidence,
        off_air,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn golden(schema: u32, mode: &str, flags: &[u8]) -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend(0xADBCCBDAu32.to_be_bytes());
        bytes.extend(schema.to_be_bytes());
        bytes.extend(2u32.to_be_bytes());
        bytes.extend(9u32.to_be_bytes());
        bytes.extend(b"tdigi-ft8");
        bytes.push(0);
        bytes.extend(0u32.to_be_bytes());
        bytes.extend((-23i32).to_be_bytes());
        bytes.extend((-0.25f64).to_be_bytes());
        bytes.extend(1839u32.to_be_bytes());
        bytes.extend((mode.len() as u32).to_be_bytes());
        bytes.extend(mode.as_bytes());
        bytes.extend(14u32.to_be_bytes());
        bytes.extend(b"K1ABC W9XYZ 73");
        bytes.extend(flags);
        bytes
    }

    #[test]
    fn schemas_and_flags() {
        for schema in [2, 3] {
            for mode in ["~", "FT8"] {
                for (flags, low, off) in [
                    (&[][..], None, None),
                    (&[1][..], Some(true), None),
                    (&[0, 1][..], Some(false), Some(true)),
                    (&[1, 0, 255][..], Some(true), Some(false)),
                ] {
                    let record = parse_decode(&golden(schema, mode, flags)).unwrap().unwrap();
                    assert_eq!(record.schema, schema);
                    assert_eq!(record.id, "tdigi-ft8");
                    assert!(!record.new);
                    assert_eq!(record.time_ms, 0);
                    assert_eq!(record.snr_db, -23);
                    assert_eq!(record.dt_s, -0.25);
                    assert_eq!(record.df_hz, 1839);
                    assert_eq!(record.mode, Mode::Ft8);
                    assert_eq!(record.message, "K1ABC W9XYZ 73");
                    assert_eq!(record.low_confidence, low);
                    assert_eq!(record.off_air, off);
                }
            }
        }
    }

    #[test]
    fn malformed_and_truncated_fields() {
        let bytes = golden(3, "~", &[]);
        for len in 0..bytes.len() {
            assert!(
                parse_decode(&bytes[..len]).is_err(),
                "accepted prefix {len}"
            );
        }
        for (start, field) in [
            (0, [0, 0, 0, 0]),
            (4, [0, 0, 0, 4]),
            (12, [255, 255, 255, 255]),
            (12, [0, 255, 255, 255]),
            (26, [255, 255, 255, 255]),
            (26, 86_400_000u32.to_be_bytes()),
        ] {
            let mut mutated = bytes.clone();
            mutated[start..start + 4].copy_from_slice(&field);
            assert!(
                parse_decode(&mutated).is_err(),
                "accepted mutation at {start}"
            );
        }
        let mut invalid = bytes.clone();
        invalid[25] = 2;
        assert!(parse_decode(&invalid).is_err());
        let mut invalid = bytes.clone();
        invalid[34..42].copy_from_slice(&f64::NAN.to_be_bytes());
        assert!(parse_decode(&invalid).is_err());
        let mut invalid = bytes.clone();
        invalid[16] = 0xff;
        assert!(parse_decode(&invalid).is_err());
        assert!(parse_decode(&golden(3, "~", &[2])).is_err());
        assert!(parse_decode(&golden(3, "~", &[1, 2])).is_err());
    }

    #[test]
    fn ignores_other_types_but_not_unknown_schema() {
        let mut bytes = golden(3, "~", &[]);
        bytes[8..12].copy_from_slice(&1u32.to_be_bytes());
        assert_eq!(parse_decode(&bytes[..12]), Ok(None));
        bytes[4..8].copy_from_slice(&4u32.to_be_bytes());
        assert_eq!(parse_decode(&bytes), Err(ParseError::UnsupportedSchema(4)));
    }

    #[test]
    fn last_millisecond_before_midnight() {
        let mut bytes = golden(2, "~", &[]);
        bytes[25] = 1;
        bytes[26..30].copy_from_slice(&86_399_999u32.to_be_bytes());
        let record = parse_decode(&bytes).unwrap().unwrap();
        assert!(record.new);
        assert_eq!(record.time_ms, 86_399_999);
        bytes[26..30].copy_from_slice(&86_400_000u32.to_be_bytes());
        assert_eq!(parse_decode(&bytes), Err(ParseError::InvalidField("time")));
    }
}
