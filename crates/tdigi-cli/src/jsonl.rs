use serde::Serialize;
use std::io::{self, Write};
use tdigi_core::{
    decoder::{Mode, Provenance},
    dx_info::DxInfo,
    session::ReceiveRecord,
};
use time::{OffsetDateTime, UtcOffset, format_description::well_known::Rfc3339};

#[derive(Serialize)]
struct Fields<'a> {
    utc: String,
    slice: &'a str,
    mode: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    profile: Option<&'static str>,
    dial_hz: i64,
    df_hz: u32,
    rf_hz: Option<i64>,
    provenance: &'static str,
    message: &'a str,
}

fn utc(time: OffsetDateTime) -> io::Result<String> {
    time.checked_to_offset(UtcOffset::UTC)
        .and_then(|value| value.format(&Rfc3339).ok())
        .ok_or_else(|| io::Error::other("Decode timestamp is outside the RFC 3339 range"))
}

impl<'a> Fields<'a> {
    fn new(
        time: OffsetDateTime,
        slice: &'a str,
        mode: Mode,
        dial_hz: i64,
        df_hz: u32,
        provenance: Provenance,
        message: &'a str,
    ) -> io::Result<Self> {
        Ok(Self {
            utc: utc(time)?,
            slice,
            mode: mode.to_string(),
            profile: mode.profile(),
            dial_hz,
            df_hz,
            rf_hz: dial_hz.checked_add(i64::from(df_hz)),
            provenance: match provenance {
                Provenance::Live => "live",
                Provenance::Replay => "replay",
            },
            message,
        })
    }
}

#[derive(Serialize)]
struct Dx<'a> {
    call: &'a str,
    dxcc: &'a str,
    prefix: &'a str,
    distance_km: Option<u32>,
    bearing_deg: Option<u16>,
    approx: bool,
}

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Record<'a> {
    Digital {
        #[serde(flatten)]
        fields: Fields<'a>,
        snr_db: i32,
        dt_s: f64,
        low_confidence: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        partial: Option<bool>,
        #[serde(skip_serializing_if = "Option::is_none")]
        dx: Option<Dx<'a>>,
    },
    Cw {
        #[serde(flatten)]
        fields: Fields<'a>,
        segment: u64,
        mark_start_utc: String,
        tone_hz: f32,
        wpm: f32,
        confidence: f32,
    },
    Text {
        #[serde(flatten)]
        fields: Fields<'a>,
        segment: u64,
        fragment_index: u64,
    },
}

#[derive(Serialize)]
struct Row<'a> {
    #[serde(flatten)]
    record: Record<'a>,
    #[serde(skip_serializing_if = "Option::is_none")]
    rf_epoch: Option<u64>,
}

pub(super) fn write(
    writer: &mut impl Write,
    record: &ReceiveRecord,
    dx: Option<&DxInfo>,
    rf_epoch: Option<u64>,
) -> io::Result<()> {
    let record = match record {
        ReceiveRecord::Digital(d) => Record::Digital {
            fields: Fields::new(
                d.slot_utc,
                &d.slice,
                d.mode,
                d.dial_hz,
                d.df_hz,
                d.provenance,
                &d.message,
            )?,
            snr_db: d.snr_db,
            dt_s: d.dt_s,
            low_confidence: d.low_confidence,
            partial: d.js8.as_ref().map(|meta| !meta.complete),
            dx: dx.map(|info| Dx {
                call: &info.call,
                dxcc: &info.entity,
                prefix: &info.prefix,
                distance_km: info.distance_km,
                bearing_deg: info.bearing_deg,
                approx: info.approximate,
            }),
        },
        ReceiveRecord::Cw(c) => Record::Cw {
            fields: Fields::new(
                c.event.utc,
                &c.slice,
                Mode::Cw,
                c.dial_hz,
                c.event.tone_hz.round() as u32,
                c.provenance,
                &c.event.text,
            )?,
            segment: c.segment,
            mark_start_utc: utc(c.event.mark_start_utc)?,
            tone_hz: c.event.tone_hz,
            wpm: c.event.wpm,
            confidence: c.event.confidence,
        },
        ReceiveRecord::Text(t) => Record::Text {
            fields: Fields::new(
                t.event.utc,
                &t.slice,
                t.mode,
                t.dial_hz,
                t.event.audio_hz,
                t.provenance,
                &t.event.text,
            )?,
            segment: t.segment,
            fragment_index: t.event.fragment_index,
        },
    };
    let mut line = serde_json::to_vec(&Row { record, rf_epoch })?;
    line.push(b'\n');
    writer.write_all(&line)?;
    writer.flush()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};
    use tdigi_core::{
        cw::CwEvent,
        session::{CwRecord, TextRecord},
        text::TextEvent,
    };
    use time::macros::datetime;

    #[test]
    fn cw_and_text_keep_precision_and_escape_line_breaks() {
        let time = datetime!(2026-12-04 20:00:00.123456789 +08:00);
        let mut output = Vec::new();
        let cw = ReceiveRecord::Cw(CwRecord {
            segment: 9,
            slice: "key".into(),
            dial_hz: 14_039_300,
            provenance: Provenance::Live,
            event: CwEvent {
                mark_start_utc: datetime!(2026-12-04 19:59:59.75 +08:00),
                utc: time,
                tone_hz: 700.75,
                wpm: 20.25,
                confidence: 0.875,
                text: " ".into(),
            },
        });
        let text = ReceiveRecord::Text(TextRecord {
            mode: Mode::Olivia16,
            slice: "RX\nβ".into(),
            dial_hz: 14_107_000,
            provenance: Provenance::Replay,
            segment: 2,
            event: TextEvent {
                utc: time,
                audio_hz: 1500,
                fragment_index: 42,
                text: "\"\\\r\n\t\0CQ".into(),
            },
        });
        write(&mut output, &cw, None, Some(3)).unwrap();
        write(&mut output, &text, None, None).unwrap();
        let output = String::from_utf8(output).unwrap();
        assert!(output.ends_with('\n'));
        let rows: Vec<Value> = output
            .lines()
            .map(|s| serde_json::from_str(s).unwrap())
            .collect();
        assert_eq!(
            rows,
            [
                json!({
                    "kind": "cw", "utc": "2026-12-04T12:00:00.123456789Z",
                    "mark_start_utc": "2026-12-04T11:59:59.75Z", "mode": "CW", "slice": "key",
                    "dial_hz": 14039300, "df_hz": 701, "rf_hz": 14040001,
                    "provenance": "live", "message": " ", "tone_hz": 700.75,
                    "wpm": 20.25, "confidence": 0.875, "segment": 9, "rf_epoch": 3
                }),
                json!({
                    "kind": "text", "utc": "2026-12-04T12:00:00.123456789Z",
                    "mode": "Olivia", "profile": "16/500", "slice": "RX\nβ",
                    "dial_hz": 14107000, "df_hz": 1500, "rf_hz": 14108500,
                    "provenance": "replay", "message": "\"\\\r\n\t\0CQ",
                    "segment": 2, "fragment_index": 42
                }),
            ]
        );
    }
}
