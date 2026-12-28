//! Encoders for the WSJT-X UDP message protocol (NetworkMessage.hpp).
//!
//! Every datagram is a big-endian Qt QDataStream: magic, schema, type, client
//! id, then the type's fields. Schema 2 (Qt 5.2 stream) and schema 3 (Qt 5.4
//! stream) serialise these types identically; TDIGI sends schema 2 like an
//! unnegotiated WSJT-X client and advertises schema 3 in its heartbeat.
//! No socket is created here.

use std::{error::Error, fmt};
use time::{OffsetDateTime, UtcOffset};

use super::{MAGIC, valid_decode_dt, valid_decode_text};

/// Schema number written in every header.
pub const SCHEMA: u32 = 2;
/// Highest schema advertised in Heartbeat.
pub const MAX_SCHEMA: u32 = 3;
/// Largest IPv4 UDP payload.
pub const MAX_DATAGRAM: usize = 65_507;
/// Qt::UTC as stored by QDateTime's stream operator.
const QT_UTC: u8 = 1;
/// Julian day number of 1970-01-01 (QDate::toJulianDay).
pub const UNIX_EPOCH_JULIAN_DAY: i64 = 2_440_588;

pub const HEARTBEAT: u32 = 0;
pub const STATUS: u32 = 1;
pub const DECODE: u32 = 2;
pub const QSO_LOGGED: u32 = 5;
pub const CLOSE: u32 = 6;
pub const LOGGED_ADIF: u32 = 12;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EncodeError {
    InvalidField(&'static str),
    TooLarge(usize),
}

impl fmt::Display for EncodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidField(name) => write!(f, "invalid WSJT-X field {name}"),
            Self::TooLarge(len) => write!(f, "WSJT-X datagram too large ({len} bytes)"),
        }
    }
}

impl Error for EncodeError {}

type Encoded<T> = std::result::Result<T, EncodeError>;

#[derive(Clone, Debug, PartialEq)]
pub struct Heartbeat {
    pub max_schema: u32,
    pub version: String,
    pub revision: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Status {
    pub dial_hz: u64,
    pub mode: String,
    pub dx_call: String,
    pub report: String,
    pub tx_mode: String,
    pub tx_enabled: bool,
    pub transmitting: bool,
    pub decoding: bool,
    pub rx_df: u32,
    pub tx_df: u32,
    pub de_call: String,
    pub de_grid: String,
    pub dx_grid: String,
    pub tx_watchdog: bool,
    pub sub_mode: String,
    pub fast_mode: bool,
    /// 0 = none, as WSJT-X's SpecialOperatingActivity.
    pub special_op_mode: u8,
    /// None is sent as quint32 max ("not applicable"), as WSJT-X does for FT8.
    pub frequency_tolerance: Option<u32>,
    /// T/R period in seconds; None is sent as quint32 max.
    pub tr_period: Option<u32>,
    pub config_name: String,
    pub tx_message: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Decode {
    pub new: bool,
    /// Milliseconds since UTC midnight.
    pub time_ms: u32,
    pub snr_db: i32,
    pub dt_s: f64,
    pub df_hz: u32,
    /// WSJT-X mode symbol, e.g. "~" for FT8 and "+" for FT4.
    pub mode: String,
    pub message: String,
    pub low_confidence: bool,
    pub off_air: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct QsoLogged {
    pub time_off: OffsetDateTime,
    pub dx_call: String,
    pub dx_grid: String,
    pub tx_frequency_hz: u64,
    pub mode: String,
    pub report_sent: String,
    pub report_received: String,
    pub tx_power: String,
    pub comments: String,
    pub name: String,
    pub time_on: OffsetDateTime,
    pub operator_call: String,
    pub my_call: String,
    pub my_grid: String,
    pub exchange_sent: String,
    pub exchange_received: String,
    pub propagation_mode: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    Heartbeat(Heartbeat),
    Status(Status),
    Decode(Decode),
    QsoLogged(QsoLogged),
    Close,
    LoggedAdif(String),
}

impl Message {
    pub const fn kind(&self) -> u32 {
        match self {
            Self::Heartbeat(_) => HEARTBEAT,
            Self::Status(_) => STATUS,
            Self::Decode(_) => DECODE,
            Self::QsoLogged(_) => QSO_LOGGED,
            Self::Close => CLOSE,
            Self::LoggedAdif(_) => LOGGED_ADIF,
        }
    }
}

/// QDataStream writer for the subset of types the protocol uses.
#[derive(Default)]
pub struct Writer {
    bytes: Vec<u8>,
}

impl Writer {
    pub fn into_bytes(self) -> Vec<u8> {
        self.bytes
    }

    pub fn u8(&mut self, value: u8) {
        self.bytes.push(value);
    }

    pub fn bool(&mut self, value: bool) {
        self.bytes.push(u8::from(value));
    }

    pub fn u32(&mut self, value: u32) {
        self.bytes.extend(value.to_be_bytes());
    }

    pub fn i32(&mut self, value: i32) {
        self.bytes.extend(value.to_be_bytes());
    }

    pub fn u64(&mut self, value: u64) {
        self.bytes.extend(value.to_be_bytes());
    }

    pub fn i64(&mut self, value: i64) {
        self.bytes.extend(value.to_be_bytes());
    }

    pub fn f64(&mut self, value: f64) {
        self.bytes.extend(value.to_be_bytes());
    }

    /// QByteArray holding UTF-8 (WSJT-X's QString::toUtf8 fields). None is
    /// Qt's null array, length 0xFFFFFFFF; Some("") is an empty array.
    pub fn utf8(&mut self, value: Option<&str>) -> Encoded<()> {
        match value {
            None => self.u32(u32::MAX),
            Some(text) => {
                let len = u32::try_from(text.len())
                    .ok()
                    .filter(|len| *len != u32::MAX)
                    .ok_or(EncodeError::TooLarge(text.len()))?;
                self.u32(len);
                self.bytes.extend(text.as_bytes());
            }
        }
        Ok(())
    }

    fn text(&mut self, value: &str) -> Encoded<()> {
        self.utf8(Some(value))
    }

    /// QTime: milliseconds since midnight.
    pub fn qtime(&mut self, ms: u32) -> Encoded<()> {
        if ms >= 86_400_000 {
            return Err(EncodeError::InvalidField("time"));
        }
        self.u32(ms);
        Ok(())
    }

    /// QDateTime in UTC: QDate as qint64 Julian day, QTime as quint32
    /// milliseconds since midnight, then the qint8 time spec (Qt::UTC).
    pub fn qdatetime_utc(&mut self, value: OffsetDateTime) -> Encoded<()> {
        let utc = value
            .checked_to_offset(UtcOffset::UTC)
            .ok_or(EncodeError::InvalidField("time"))?;
        self.i64(i64::from(utc.date().to_julian_day()));
        self.qtime(ms_since_midnight(utc))?;
        self.u8(QT_UTC);
        Ok(())
    }
}

/// Milliseconds since UTC midnight, truncating sub-millisecond precision.
pub fn ms_since_midnight(value: OffsetDateTime) -> u32 {
    // QTime has no date. It stays representable even when converting the
    // calendar date to UTC would overflow. Keep pre-epoch fractions positive.
    let seconds = value.unix_timestamp().rem_euclid(86_400) as u32;
    seconds * 1_000 + u32::from(value.millisecond())
}

fn required(name: &'static str, value: &str) -> Encoded<()> {
    if value.is_empty() {
        Err(EncodeError::InvalidField(name))
    } else {
        Ok(())
    }
}

/// Encode one complete datagram for client id.
/// Decode requires a nonempty id, mode and message without control characters.
pub fn encode(id: &str, message: &Message) -> Encoded<Vec<u8>> {
    if let Message::Decode(decode) = message {
        for (name, value) in [
            ("id", id),
            ("mode", &decode.mode),
            ("message", &decode.message),
        ] {
            if !valid_decode_text(value) {
                return Err(EncodeError::InvalidField(name));
            }
        }
    } else {
        required("id", id)?;
    }
    let mut out = Writer::default();
    out.u32(MAGIC);
    out.u32(SCHEMA);
    out.u32(message.kind());
    out.text(id)?;
    match message {
        Message::Heartbeat(beat) => {
            out.u32(beat.max_schema);
            out.text(&beat.version)?;
            out.text(&beat.revision)?;
        }
        Message::Status(status) => {
            out.u64(status.dial_hz);
            out.text(&status.mode)?;
            out.text(&status.dx_call)?;
            out.text(&status.report)?;
            out.text(&status.tx_mode)?;
            out.bool(status.tx_enabled);
            out.bool(status.transmitting);
            out.bool(status.decoding);
            out.u32(status.rx_df);
            out.u32(status.tx_df);
            out.text(&status.de_call)?;
            out.text(&status.de_grid)?;
            out.text(&status.dx_grid)?;
            out.bool(status.tx_watchdog);
            out.text(&status.sub_mode)?;
            out.bool(status.fast_mode);
            out.u8(status.special_op_mode);
            out.u32(status.frequency_tolerance.unwrap_or(u32::MAX));
            out.u32(status.tr_period.unwrap_or(u32::MAX));
            out.text(&status.config_name)?;
            out.text(&status.tx_message)?;
        }
        Message::Decode(decode) => {
            if !valid_decode_dt(decode.dt_s) {
                return Err(EncodeError::InvalidField("dt"));
            }
            out.bool(decode.new);
            out.qtime(decode.time_ms)?;
            out.i32(decode.snr_db);
            out.f64(decode.dt_s);
            out.u32(decode.df_hz);
            out.text(&decode.mode)?;
            out.text(&decode.message)?;
            out.bool(decode.low_confidence);
            out.bool(decode.off_air);
        }
        Message::QsoLogged(qso) => {
            required("dx_call", &qso.dx_call)?;
            out.qdatetime_utc(qso.time_off)?;
            out.text(&qso.dx_call)?;
            out.text(&qso.dx_grid)?;
            out.u64(qso.tx_frequency_hz);
            out.text(&qso.mode)?;
            out.text(&qso.report_sent)?;
            out.text(&qso.report_received)?;
            out.text(&qso.tx_power)?;
            out.text(&qso.comments)?;
            out.text(&qso.name)?;
            out.qdatetime_utc(qso.time_on)?;
            out.text(&qso.operator_call)?;
            out.text(&qso.my_call)?;
            out.text(&qso.my_grid)?;
            out.text(&qso.exchange_sent)?;
            out.text(&qso.exchange_received)?;
            out.text(&qso.propagation_mode)?;
        }
        Message::Close => {}
        Message::LoggedAdif(adif) => {
            required("adif", adif)?;
            out.text(adif)?;
        }
    }
    let bytes = out.into_bytes();
    if bytes.len() > MAX_DATAGRAM {
        return Err(EncodeError::TooLarge(bytes.len()));
    }
    Ok(bytes)
}

/// WSJT-X Decode mode symbol for a TDIGI mode, if WSJT-X has one.
pub fn decode_symbol(mode: crate::decoder::Mode) -> Option<&'static str> {
    use crate::decoder::Mode;
    match mode {
        Mode::Ft8 => Some("~"),
        Mode::Ft4 => Some("+"),
        _ => None,
    }
}

/// WSJT-X Status mode name for a TDIGI mode, if WSJT-X has one.
pub fn status_mode(mode: crate::decoder::Mode) -> Option<&'static str> {
    use crate::decoder::Mode;
    match mode {
        Mode::Ft8 => Some("FT8"),
        Mode::Ft4 => Some("FT4"),
        _ => None,
    }
}

#[cfg(test)]
mod tests;
