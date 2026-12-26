use std::{collections::BTreeMap, fmt};
use tdigi_core::session::{CwRecord, ReceiveRecord, TextRecord};
use time::OffsetDateTime;

const MAX_BYTES: usize = 1024;

pub(super) struct Line<'a>(pub(super) &'a ReceiveRecord);

impl fmt::Display for Line<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            ReceiveRecord::Digital(decode) => decode.fmt(f),
            ReceiveRecord::Text(r) => write!(
                f,
                "{} {} {} {} {} Hz {}",
                r.event.utc,
                r.mode,
                r.slice,
                r.dial_hz,
                i64::from(r.event.audio_hz) * if r.lower_sideband { -1 } else { 1 },
                r.event.text
            ),
            ReceiveRecord::Cw(r) => write!(
                f,
                "{} CW {} {} {:.0} Hz {:.1} WPM {:.2} {}",
                r.event.utc,
                r.slice,
                r.dial_hz,
                if r.lower_sideband {
                    -r.event.tone_hz
                } else {
                    r.event.tone_hz
                },
                r.event.wpm,
                r.event.confidence,
                r.event.text
            ),
        }
    }
}

struct Pending {
    first: ReceiveRecord,
    last_utc: OffsetDateTime,
    word_space: bool,
}

impl Pending {
    fn continues_text(&self, next: &TextRecord) -> bool {
        let ReceiveRecord::Text(first) = &self.first else {
            return false;
        };
        next.mode == first.mode
            && next.segment == first.segment
            && next.dial_hz == first.dial_hz
            && next.lower_sideband == first.lower_sideband
            && next.event.audio_hz.abs_diff(first.event.audio_hz) <= 100
            && next.event.utc - self.last_utc <= time::Duration::seconds(3)
            && first.event.fragment_index.checked_add(1) == Some(next.event.fragment_index)
    }
}

pub(super) struct Output<F> {
    group: bool,
    pending: BTreeMap<String, Pending>,
    emit: F,
}

impl<F: FnMut(&ReceiveRecord, Option<u64>)> Output<F> {
    pub(super) fn new(group: bool, emit: F) -> Self {
        Self {
            group,
            pending: BTreeMap::new(),
            emit,
        }
    }

    pub(super) fn receive(&mut self, record: &ReceiveRecord, rf_epoch: Option<u64>) {
        if !self.group {
            return (self.emit)(record, rf_epoch);
        }
        // Grouping is available only for untagged IQ replay.
        match record {
            ReceiveRecord::Digital(_) => (self.emit)(record, rf_epoch),
            ReceiveRecord::Cw(cw) => self.cw(cw.clone()),
            ReceiveRecord::Text(text) => self.text(text.clone()),
        }
    }

    fn cw(&mut self, record: CwRecord) {
        let event = &record.event;
        let pending = self.pending.get_mut(&record.slice);
        // A CW space is timestamped on the following mark. It must not mask a long silence.
        if event.text == " " {
            if let Some(line) = pending {
                line.word_space = true;
            }
            return;
        }
        let gap = if event.wpm > 0.0 {
            (16.8 / f64::from(event.wpm)).max(3.0)
        } else {
            3.0
        };
        if let Some(line) = pending
            && let ReceiveRecord::Cw(first) = &mut line.first
            && record.segment == first.segment
            && record.dial_hz == first.dial_hz
            && record.lower_sideband == first.lower_sideband
            && (event.tone_hz.round() - first.event.tone_hz.round()).abs() <= 100.0
            && (event.mark_start_utc - line.last_utc).as_seconds_f64() <= gap
            && first.event.text.len() + usize::from(line.word_space) + event.text.len() <= MAX_BYTES
        {
            if line.word_space {
                first.event.text.push(' ');
                line.word_space = false;
            }
            first.event.text.push_str(&event.text);
            first.event.confidence = first.event.confidence.min(event.confidence);
            line.last_utc = event.utc;
            return;
        }
        self.flush(&record.slice);
        self.pending.insert(
            record.slice.clone(),
            Pending {
                last_utc: event.utc,
                first: ReceiveRecord::Cw(record),
                word_space: false,
            },
        );
    }

    fn text(&mut self, mut record: TextRecord) {
        let text = std::mem::take(&mut record.event.text);
        let event = &record.event;
        if let Some(line) = self.pending.get(&record.slice)
            && !line.continues_text(&record)
        {
            self.flush(&record.slice);
        }
        for ch in text.chars() {
            if matches!(ch, '\r' | '\n') {
                self.flush(&record.slice);
                continue;
            }
            if let Some(line) = self.pending.get_mut(&record.slice)
                && let ReceiveRecord::Text(first) = &mut line.first
                && first.event.text.len() + ch.len_utf8() <= MAX_BYTES
            {
                first.event.text.push(ch);
                first.event.fragment_index = event.fragment_index;
                line.last_utc = event.utc;
                continue;
            }
            self.flush(&record.slice);
            let mut first = record.clone();
            first.event.text.push(ch);
            self.pending.insert(
                record.slice.clone(),
                Pending {
                    last_utc: event.utc,
                    first: ReceiveRecord::Text(first),
                    word_space: false,
                },
            );
        }
    }

    fn flush(&mut self, slice: &str) {
        if let Some(line) = self.pending.remove(slice) {
            (self.emit)(&line.first, None);
        }
    }

    pub(super) fn finish(mut self) {
        for line in self.pending.into_values() {
            (self.emit)(&line.first, None);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tdigi_core::{
        cw::CwEvent,
        decoder::{Mode, Provenance},
        text::TextEvent,
    };
    use time::{Duration, macros::datetime};

    const START: OffsetDateTime = datetime!(2026-12-04 12:00 UTC);

    fn cw(text: &str) -> CwRecord {
        CwRecord {
            segment: 1,
            slice: "key".into(),
            dial_hz: 14_059_300,
            lower_sideband: false,
            provenance: Provenance::Replay,
            event: CwEvent {
                utc: START,
                mark_start_utc: START,
                tone_hz: 700.0,
                wpm: 20.0,
                confidence: 0.91,
                text: text.into(),
            },
        }
    }

    fn text(index: u64, text: &str) -> TextRecord {
        TextRecord {
            mode: Mode::Rtty,
            slice: "rx".into(),
            dial_hz: 14_083_000,
            lower_sideband: false,
            provenance: Provenance::Replay,
            segment: 1,
            event: TextEvent {
                utc: START,
                audio_hz: 1500,
                fragment_index: index,
                text: text.into(),
            },
        }
    }

    #[test]
    fn default_keeps_separate_records_in_delivery_order() {
        let mut lines = Vec::new();
        let mut output = Output::new(false, |record, _| lines.push(Line(record).to_string()));
        for record in [
            ReceiveRecord::Text(text(0, "C")),
            ReceiveRecord::Cw(cw("E")),
            ReceiveRecord::Cw(cw(" ")),
            ReceiveRecord::Text(text(1, "Q")),
        ] {
            output.receive(&record, None);
        }
        output.finish();
        assert_eq!(
            lines,
            [
                "2026-12-04 12:00:00.0 +00:00:00 RTTY rx 14083000 1500 Hz C",
                "2026-12-04 12:00:00.0 +00:00:00 CW key 14059300 700 Hz 20.0 WPM 0.91 E",
                "2026-12-04 12:00:00.0 +00:00:00 CW key 14059300 700 Hz 20.0 WPM 0.91  ",
                "2026-12-04 12:00:00.0 +00:00:00 RTTY rx 14083000 1500 Hz Q",
            ]
        );
    }

    #[test]
    fn lines_preserve_the_sideband_and_signed_audio_frequency() {
        let mut lines = Vec::new();
        let mut output = Output::new(true, |record, _| lines.push(Line(record).to_string()));
        output.text(text(0, "A"));
        let mut lower = text(1, "B");
        lower.lower_sideband = true;
        output.text(lower);
        output.cw(cw("E"));
        let mut lower = cw("T");
        lower.lower_sideband = true;
        output.cw(lower);
        output.finish();
        assert_eq!(lines.len(), 4);
        for suffix in [
            " 1500 Hz A",
            " -1500 Hz B",
            " 700 Hz 20.0 WPM 0.91 E",
            " -700 Hz 20.0 WPM 0.91 T",
        ] {
            assert!(lines.iter().any(|line| line.ends_with(suffix)), "{lines:?}");
        }
    }

    #[test]
    fn cw_uses_mark_start_first_header_and_weakest_confidence() {
        let mut lines = Vec::new();
        let mut output = Output::new(true, |record, _| lines.push(Line(record).to_string()));
        output.cw(cw(" "));
        output.cw(cw("Ä"));
        let mut weak = cw("!");
        weak.event.confidence = 0.42;
        output.cw(weak);
        output.cw(cw(" "));
        output.cw(cw(" "));
        let mut slow = cw("<SK>");
        slow.event.mark_start_utc += Duration::milliseconds(3300);
        slow.event.utc += Duration::seconds(5);
        slow.event.tone_hz = 800.0;
        slow.event.wpm = 5.0;
        output.cw(slow);
        let mut next = cw("?");
        next.event.utc += Duration::seconds(6);
        next.event.mark_start_utc = next.event.utc;
        next.event.tone_hz = 801.0;
        output.cw(next);
        let mut space = cw(" ");
        space.event.utc += Duration::seconds(10);
        output.cw(space);
        let mut last = cw("E");
        last.event.utc += Duration::seconds(10);
        last.event.mark_start_utc = last.event.utc;
        last.event.tone_hz = 801.0;
        output.cw(last);
        output.cw(cw(" "));
        output.finish();
        assert_eq!(
            lines,
            [
                "2026-12-04 12:00:00.0 +00:00:00 CW key 14059300 700 Hz 20.0 WPM 0.42 Ä! <SK>",
                "2026-12-04 12:00:06.0 +00:00:00 CW key 14059300 801 Hz 20.0 WPM 0.91 ?",
                "2026-12-04 12:00:10.0 +00:00:00 CW key 14059300 801 Hz 20.0 WPM 0.91 E",
            ]
        );
    }

    #[test]
    fn independent_slices_keep_spaces_and_finish_in_name_order() {
        let mut lines = Vec::new();
        let mut output = Output::new(true, |record, _| lines.push(Line(record).to_string()));
        output.text(text(0, "CQ "));
        let mut other = text(0, "DE");
        other.slice = "a".into();
        output.text(other.clone());
        output.text(text(1, " TEST!"));
        other.event.fragment_index = 1;
        other.event.text = " K1ABC".into();
        output.text(other);
        output.finish();
        assert_eq!(
            lines,
            [
                "2026-12-04 12:00:00.0 +00:00:00 RTTY a 14083000 1500 Hz DE K1ABC",
                "2026-12-04 12:00:00.0 +00:00:00 RTTY rx 14083000 1500 Hz CQ  TEST!",
            ]
        );
    }

    #[test]
    fn text_splits_on_discontinuity_or_decoded_line_break() {
        let changes: [fn(&mut TextRecord); 7] = [
            |r| r.segment += 1,
            |r| r.mode = Mode::Olivia16,
            |r| r.dial_hz += 1,
            |r| r.event.audio_hz += 101,
            |r| r.event.utc += Duration::milliseconds(3001),
            |r| r.event.fragment_index += 1,
            |r| r.event.fragment_index = 0,
        ];
        for change in changes {
            let mut lines = Vec::new();
            let mut output = Output::new(true, |record, _| lines.push(Line(record).to_string()));
            let mut first = text(0, "A");
            first.mode = Mode::Olivia;
            output.text(first);
            let mut next = text(1, "B\r\nC");
            next.mode = Mode::Olivia;
            change(&mut next);
            output.text(next);
            output.finish();
            assert_eq!(lines.len(), 3, "{lines:?}");
            assert_eq!(
                lines[0],
                "2026-12-04 12:00:00.0 +00:00:00 Olivia rx 14083000 1500 Hz A"
            );
            assert!(lines[1].ends_with(" Hz B") && lines[2].ends_with(" Hz C"));
        }
    }

    #[test]
    fn bounded_lines_keep_whole_utf8_characters_and_following_fragments() {
        let mut lines = Vec::new();
        let mut output = Output::new(true, |record, _| lines.push(Line(record).to_string()));
        let prefix = "x".repeat(MAX_BYTES - 1);
        let mut long = text(0, &format!("{prefix}É"));
        long.mode = Mode::Psk31;
        output.text(long);
        let mut next = text(1, "?");
        next.mode = Mode::Psk31;
        output.text(next);
        output.finish();
        let header = "2026-12-04 12:00:00.0 +00:00:00 PSK31 rx 14083000 1500 Hz";
        assert_eq!(
            lines,
            [format!("{header} {prefix}"), format!("{header} É?")]
        );
    }

    #[test]
    fn continuous_cw_flushes_before_eof_without_splitting_a_prosign() {
        let lines = std::cell::RefCell::new(Vec::new());
        let mut output = Output::new(true, |record, _| {
            lines.borrow_mut().push(Line(record).to_string())
        });
        for _ in 0..MAX_BYTES - 1 {
            output.cw(cw("E"));
        }
        output.cw(cw("<SK>"));
        let header = "2026-12-04 12:00:00.0 +00:00:00 CW key 14059300 700 Hz 20.0 WPM 0.91";
        let first = format!("{header} {}", "E".repeat(MAX_BYTES - 1));
        assert_eq!(lines.borrow().as_slice(), std::slice::from_ref(&first));
        output.finish();
        assert_eq!(lines.into_inner(), [first, format!("{header} <SK>")]);
    }
}
