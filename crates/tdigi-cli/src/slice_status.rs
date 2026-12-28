use super::receiver_status::Labels;
use std::{borrow::Cow, io::Write};
use tdigi_core::SessionStats;
use tdigi_core::session::{Diagnostic, ReceiveRecord, SessionEvent, SlicePhase};

pub(super) fn handle<'a>(
    event: &'a SessionEvent,
    show_status: bool,
    multi_kiwi: bool,
    labels: &Labels,
    mut stderr: impl Write,
) -> Option<(&'a ReceiveRecord, Option<u64>)> {
    match event {
        SessionEvent::Decode(record) => return Some((record, None)),
        SessionEvent::DecodeInEpoch { record, context } => {
            return Some((record, Some(context.rf_epoch)));
        }
        SessionEvent::SliceState(state) if show_status => {
            let phase = match state.phase {
                SlicePhase::Capturing => "Capturing",
                SlicePhase::Gap => "Gap",
                SlicePhase::CaptureEnded => "Capture ended",
                SlicePhase::OutsideUsableSpan => "Outside usable span",
                SlicePhase::CentreUnverified => "Centre unverified",
            };
            let profile = state
                .mode
                .profile()
                .map(|name| format!(" ({name})"))
                .unwrap_or_default();
            let _ = writeln!(
                stderr,
                "slice status: \"{}\" {}{profile} dial={} Hz epoch={} ({phase})",
                slice_name(labels.name(&state.slice), true),
                state.mode,
                state.dial_hz,
                state.rf_epoch,
            );
        }
        SessionEvent::Diagnostic(warning) => {
            let mut warning = labels.diagnostic(warning.clone());
            // Keep legacy single-source diagnostics byte-for-byte by default.
            if multi_kiwi || show_status {
                let name = match &mut warning {
                    Diagnostic::DroppedSlot { slice, .. }
                    | Diagnostic::ChecksumRejected { slice, .. } => slice,
                    Diagnostic::ContinuousFailed { slice, error, .. }
                    | Diagnostic::DecoderFailed { slice, error, .. } => {
                        *error = field(error);
                        slice
                    }
                };
                *name = slice_name(name, true).into_owned();
            }
            let _ = writeln!(stderr, "warning: {warning}");
        }
        _ => {}
    }
    None
}

fn slice_name(value: &str, show_status: bool) -> Cow<'_, str> {
    // MultiKiwiSource prepends the receiver number to the operator's label.
    if show_status
        && let Some((receiver, name)) = value.split_once('-')
        && matches!(receiver, "kiwi1" | "kiwi2" | "kiwi3")
    {
        return Cow::Owned(format!("{receiver}-{}", field(name)));
    }
    label(value, show_status)
}

pub(super) fn label(value: &str, show_status: bool) -> Cow<'_, str> {
    if show_status {
        Cow::Owned(field(value))
    } else {
        Cow::Borrowed(value)
    }
}

pub(super) fn delivery_warnings(
    stats: &SessionStats,
    show_status: bool,
    labels: &Labels,
    mut stderr: impl Write,
) {
    for (kind, drops) in [
        ("CW", &stats.cw_events_dropped),
        ("audio block", &stats.audio_blocks_dropped_by_slice),
        ("text", &stats.text_events_dropped),
        ("digital", &stats.digital_events_dropped),
    ] {
        for (slice, count) in drops {
            if *count > 0 {
                let name = slice_name(labels.name(slice), show_status);
                let _ = writeln!(
                    stderr,
                    "warning: dropped {count} overloaded live {kind} events on slice {name}"
                );
            }
        }
    }
}

pub(super) fn summary(
    stats: &SessionStats,
    show_status: bool,
    labels: &Labels,
    mut stderr: impl Write,
) {
    let _ = writeln!(
        stderr,
        "SWL: decoded {} slots, dropped {}, clipped {} samples",
        stats.slots_decoded, stats.slots_dropped, stats.clipped_samples
    );
    for (slice, dropped) in &stats.slots_dropped_by_slice {
        let failed = stats
            .slots_failed_by_slice
            .get(slice)
            .copied()
            .unwrap_or_default();
        if *dropped > 0 || failed > 0 {
            let name = slice_name(labels.name(slice), show_status);
            let _ = writeln!(
                stderr,
                "SWL: slice {name}: dropped {dropped} queued slots, {failed} decoder failures"
            );
        }
    }
    if show_status {
        let _ = writeln!(
            stderr,
            "capture: samples={} lost_samples={} overflows={} unknown_gaps={}",
            stats.captured_samples, stats.dropped_samples, stats.overflows, stats.unknown_gaps
        );
    }
}

// Both profile names and helper stderr are untrusted terminal input.
pub(super) fn field(value: &str) -> String {
    const LIMIT: usize = 160;
    let prefix = value[..value.floor_char_boundary(LIMIT)].to_ascii_lowercase();
    let credential = prefix.match_indices(['=', ':']).any(|(index, _)| {
        let key = prefix[..index]
            .trim_end_matches(|c: char| c.is_whitespace() || matches!(c, '"' | '\''));
        [
            "password",
            "passwd",
            "pwd",
            "token",
            "secret",
            "key",
            "authorization",
        ]
        .iter()
        .any(|suffix| key.ends_with(suffix))
    });
    if credential
        || prefix
            .match_indices("bearer")
            .any(|(index, word)| prefix[index + word.len()..].starts_with(char::is_whitespace))
        || value.contains("://")
        || (value.contains('@') && value.contains(':'))
    {
        return "[redacted]".into();
    }
    let mut text = String::new();
    for ch in value.chars() {
        let escaped = ch.escape_debug();
        if text.len() + ch.len_utf8().max(escaped.len()) > LIMIT {
            text.push('…');
            break;
        }
        text.extend(escaped);
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use tdigi_core::{decoder::Mode, session::SliceState};

    #[test]
    fn kiwi_warning_is_one_line_even_without_status() {
        let event = SessionEvent::Diagnostic(Diagnostic::ContinuousFailed {
            slice: "kiwi2-cw\nforged".into(),
            mode: Mode::Cw,
            error: "failed at ws://user:password@host/path".into(),
        });
        for enabled in [false, true] {
            let mut output = Vec::new();
            assert!(handle(&event, enabled, true, &Labels::default(), &mut output).is_none());
            assert_eq!(
                output,
                b"warning: slice kiwi2-cw\\nforged (CW): continuous receiver failed: [redacted]; resetting\n"
            );
        }
    }

    #[test]
    fn names_can_contain_equals_but_credentials_are_hidden() {
        assert_eq!(field("A=B 20 m"), "A=B 20 m");
        for text in [
            "password=private",
            "TOKEN=private",
            "Authorization: Bearer private",
            r#"decoder failed: {"token": "private"}"#,
            r#"{"client_secret" : "private"}"#,
            "'PASSWORD' = 'private'",
            "Bearer\tprivate",
        ] {
            assert_eq!(field(text), "[redacted]");
        }
    }

    #[test]
    fn summaries_escape_names_without_changing_counter_keys() {
        let a = "kiwi1-password=private";
        let b = "kiwi2-token=private";
        let mut stats = SessionStats::default();
        for (name, failed) in [(a, 1), (b, 3)] {
            stats.slots_dropped_by_slice.insert(name.into(), 0);
            stats.slots_failed_by_slice.insert(name.into(), failed);
        }
        stats.cw_events_dropped.insert("CW\nforged".into(), 7);
        let mut out = Vec::new();
        delivery_warnings(&stats, true, &Labels::default(), &mut out);
        summary(&stats, true, &Labels::default(), &mut out);
        let text = String::from_utf8(out).unwrap();
        assert_eq!(text.lines().count(), 5);
        assert!(text.contains(r"7 overloaded live CW events on slice CW\nforged"));
        assert!(!text.contains("private"));
        assert!(
            text.contains("slice kiwi1-[redacted]: dropped 0 queued slots, 1 decoder failures")
        );
        assert!(
            text.contains("slice kiwi2-[redacted]: dropped 0 queued slots, 3 decoder failures")
        );
    }

    #[test]
    fn paused_slice_uses_event_dial_and_epoch_without_receiver_details() {
        let event = SessionEvent::SliceState(SliceState {
            slice: "kiwi2-cw".into(),
            mode: Mode::Cw,
            phase: SlicePhase::CentreUnverified,
            receiver_id: "wss://private.example/".into(),
            session_id: 21,
            rf_epoch: 7,
            dial_hz: 7_025_000,
            offset_hz: None,
        });
        let mut output = Vec::new();
        assert!(handle(&event, false, true, &Labels::default(), &mut output).is_none());
        assert!(output.is_empty());
        assert!(handle(&event, true, true, &Labels::default(), &mut output).is_none());
        assert_eq!(
            output,
            b"slice status: \"kiwi2-cw\" CW dial=7025000 Hz epoch=7 (Centre unverified)\n"
        );
        assert!(handle(&event, true, true, &Labels::default(), &mut [][..]).is_none());
    }
}
