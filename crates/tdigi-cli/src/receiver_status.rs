use std::{
    collections::HashMap,
    fmt,
    io::{self, Write},
};
use tdigi_core::{
    config::{Slice, Source},
    radio::CentreProvenance,
    session::Diagnostic,
    source::{
        IqSource,
        kiwi::KiwiKick,
        multi_kiwi::{ConnectionPhase, KiwiSliceStatus},
    },
};

pub(super) struct Receiver {
    kind: &'static str,
    readback: &'static str,
}

impl Receiver {
    // Keep only the readback classification and a public source type
    // when open_source takes ownership of the private connection settings.
    pub(super) fn new(source: &Source) -> Self {
        let (kind, readback) = match source {
            Source::File { .. } => ("file", "fileMetadata"),
            Source::Soapy { .. } => ("soapy", "driver"),
            Source::RtlTcp { .. } => ("rtl_tcp", "requested"),
            Source::WebSdr { .. } => ("web_sdr", "requested"),
            Source::Driver { driver, .. } if driver == "ic7760-iq" => ("ic7760-iq", "driver"),
            Source::Driver { .. } => ("driver", "requested"),
            Source::Ic7760 { .. } => ("ic7760", "driver"),
        };
        Self { kind, readback }
    }

    pub(super) fn recording() -> Self {
        Self {
            kind: "file",
            readback: "fileMetadata",
        }
    }

    pub(super) fn opened(&self, mut out: impl Write, source: &dyn IqSource) -> io::Result<()> {
        let info = source.info();
        let readback = match source.centre_provenance() {
            CentreProvenance::Verified if source.tracks_dial() => "driver",
            CentreProvenance::Verified => self.readback,
            CentreProvenance::Requested => "requested",
        };
        write!(
            out,
            "receiver status: receiver=1 source={} state=opened",
            self.kind
        )?;
        settings(
            out,
            readback,
            info.rf_center_hz,
            info.rate_hz,
            source.is_live(),
            source.gain_db(),
        )
    }
}

fn settings(
    mut out: impl Write,
    readback: &str,
    center: i64,
    rate: u32,
    live: bool,
    gain_db: Option<f64>,
) -> io::Result<()> {
    let timing = if live { "hostArrivalUtc" } else { "fileUtc" };
    write!(
        out,
        " readback={readback} rf_center_hz={center} rate_hz={rate} timing={timing} gain_db="
    )?;
    match gain_db.filter(|db| db.is_finite()) {
        Some(db) => writeln!(out, "{db:?}"),
        None => writeln!(out, "n/a"),
    }
}

pub(super) fn kiwi(mut out: impl Write, status: &KiwiSliceStatus, enabled: bool) -> io::Result<()> {
    if !enabled {
        return writeln!(out, "{}", super::kiwi_status_log(status));
    }
    let state = match status.phase {
        ConnectionPhase::Connecting => "connecting",
        ConnectionPhase::Connected => "connected",
        ConnectionPhase::TooBusy => "too_busy",
        ConnectionPhase::Dropped => "dropped",
        ConnectionPhase::Reconnecting => "reconnecting",
        ConnectionPhase::Stopped => "stopped",
    };
    write!(
        out,
        "receiver status: receiver={} source=web_sdr attempt={} state={state}",
        status.id + 1,
        status.attempt,
    )?;
    // The worker retains the previous handshake's center and rate during retries.
    if status.phase == ConnectionPhase::Connected {
        return settings(
            out,
            "requested",
            status.center_hz,
            status.rate_hz,
            true,
            None,
        );
    }
    if let Some(delay) = status.retry_in_ms {
        write!(out, " retry_in_ms={delay}")?;
    }
    writeln!(out)?;
    // Stopped retains a previous error on cancellation. Only these two
    // notices end a connection without a separate failed attempt.
    if status.phase == ConnectionPhase::Stopped
        && let Some(message) = status.error.as_deref()
        && (message == KiwiKick::IpLimit.to_string()
            || message == KiwiKick::OperatorKick.to_string())
    {
        writeln!(out, "receiver {}: {message}", status.id + 1)?;
    }
    if matches!(
        status.phase,
        ConnectionPhase::Dropped | ConnectionPhase::TooBusy
    ) && let Some(message) = status.error.as_deref()
        && let Some(reason) = public_error(message)
    {
        writeln!(out, "receiver {}: {reason}", status.id + 1)?;
    }
    Ok(())
}

// Keep labels aligned with the filtered receive plan. A slice name is
// arbitrary profile text, including when the decoder quotes it in a warning.
#[derive(Default)]
pub(super) struct Labels(Option<HashMap<String, String>>);

impl Labels {
    pub(super) fn new(slices: &[Slice], enabled: bool) -> Self {
        Self(enabled.then(|| {
            slices
                .iter()
                .enumerate()
                .map(|(i, slice)| (slice.name.clone(), (i + 1).to_string()))
                .collect()
        }))
    }

    pub(super) fn set_receiver(&mut self, id: usize, slices: &[Slice]) {
        if let Some(labels) = &mut self.0 {
            let prefix = format!("kiwi{}-", id + 1);
            labels.retain(|name, _| !name.starts_with(&prefix));
            for (index, slice) in slices.iter().enumerate() {
                labels.insert(slice.name.clone(), format!("{prefix}{}", index + 1));
            }
        }
    }

    pub(super) fn name<'b>(&'b self, name: &'b str) -> &'b str {
        match &self.0 {
            Some(labels) => labels.get(name).map_or("[redacted]", String::as_str),
            None => name,
        }
    }

    pub(super) fn diagnostic(&self, mut diagnostic: Diagnostic) -> Diagnostic {
        if self.0.is_some() {
            let slice = match &mut diagnostic {
                Diagnostic::DroppedSlot { slice, .. }
                | Diagnostic::ChecksumRejected { slice, .. } => slice,
                Diagnostic::ContinuousFailed { slice, error, .. }
                | Diagnostic::DecoderFailed { slice, error, .. } => {
                    *error = public_error(error).unwrap_or("[redacted]").into();
                    slice
                }
            };
            *slice = self.name(slice).to_owned();
        }
        diagnostic
    }
}

const LIMIT: usize = 2048;

fn bounded(value: impl fmt::Display, bytes: &mut [u8; LIMIT]) -> Option<&str> {
    let mut remaining = &mut bytes[..];
    write!(remaining, "{value}").ok()?;
    let len = LIMIT - remaining.len();
    std::str::from_utf8(&bytes[..len]).ok()
}

fn public_error(message: &str) -> Option<&str> {
    // Do not try to recognize every way a path, remote notice or third-party
    // driver might embed private data. Prefix matches return fixed text only.
    if message.len() > LIMIT {
        return None;
    }
    let reason = match message {
        "live IQ source disconnected"
        | "Soapy returned nonfinite manual gain"
        | "Radio frequency changed. Select the receiver again."
        | "--own-grid must be a four or six character Maidenhead locator"
        | "--config cannot be combined with source or slice flags"
        | "source type does not match replay/live command"
        | "Audio input requires zero offset. Tune on the radio."
        | "SoapySDR is unavailable in this build. Select an IQ file or rtl_tcp."
        | "invalid RF center or dial frequency"
        | "receive slices require unique nonempty names and a matching decoder"
        | "No enabled decoder slices remain" => message,
        _ if message.starts_with("Couldn't read that receiver address.") => {
            "Couldn't read that receiver address. Try host:8073."
        }
        _ if message.starts_with("could not connect to rtl_tcp ") => {
            "Could not connect to rtl_tcp. Check the host and port."
        }
        _ if message.starts_with("no Soapy RX device matches driver ") => {
            "No matching SoapySDR receiver. Check the driver and serial number."
        }
        _ if message.starts_with("ambiguous Soapy selector for driver ") => {
            "More than one SoapySDR receiver matches. Select a unique device."
        }
        _ if message.starts_with("Ambiguous RTL-SDR serial ") => {
            "RTL-SDR receivers need distinct serial numbers."
        }
        _ if message.starts_with("not a regular IQ file:") => "Choose a regular IQ file.",
        _ if message.starts_with("not a regular config file:") => "Choose a regular config file.",
        // The same lookup failure can refer to jt9 or either JS8 helper.
        _ if (message.contains(" executable '") && message.ends_with("' was not found"))
            || (message.contains(" at '") && message.contains("' is not executable: ")) =>
        {
            "Check the decoder path for the selected mode."
        }
        _ => return None,
    };
    Some(reason)
}

pub(super) fn multi_summary(
    mut out: impl Write,
    stats: &tdigi_core::session::SessionStats,
    enabled: bool,
) -> io::Result<()> {
    if !enabled {
        return writeln!(out, "{stats:?}");
    }
    // Debug escapes the quotes in private slice names and repeats the names
    // in every counter map. Report only numeric totals on this path.
    let total = |counts: &std::collections::BTreeMap<String, u64>| {
        counts.values().map(|&n| u128::from(n)).sum::<u128>()
    };
    writeln!(
        out,
        "receiver totals: captured_samples={} dropped_samples={} overflows={} unknown_gaps={} \
         slots_decoded={} slots_dropped={} decoder_failures={} clipped_samples={} \
         cw_events_dropped={} audio_blocks_dropped={} text_events_dropped={} digital_events_dropped={}",
        stats.captured_samples,
        stats.dropped_samples,
        stats.overflows,
        stats.unknown_gaps,
        stats.slots_decoded,
        stats.slots_dropped,
        total(&stats.slots_failed_by_slice),
        stats.clipped_samples,
        total(&stats.cw_events_dropped),
        total(&stats.audio_blocks_dropped_by_slice),
        total(&stats.text_events_dropped),
        total(&stats.digital_events_dropped)
    )
}

pub(super) fn error(
    mut out: impl Write,
    error: &tdigi_core::Error,
    enabled: bool,
) -> io::Result<()> {
    // Redirects and other server notices can include arbitrary receiver text.
    if enabled && let Some(kick) = error.downcast_ref::<KiwiKick>() {
        let reason = match kick {
            KiwiKick::IpLimit | KiwiKick::OperatorKick => return writeln!(out, "tdigi: {kick}"),
            KiwiKick::TooBusy(_) => "Receiver full. Try later or choose another receiver.",
            KiwiKick::Down(_) => "Receiver offline. Try another receiver.",
            KiwiKick::Redirect(_) => "Receiver redirected the connection. Check the address.",
            KiwiKick::Badp(_) => "Access denied. Check your password and receiver permissions.",
            KiwiKick::Backoff(_) => "Receiver requested a pause. Try later.",
            KiwiKick::Inactivity(_) => "Receiver disconnected after inactivity. Reconnect.",
        };
        return writeln!(out, "tdigi: {reason}");
    }
    if !enabled {
        return writeln!(out, "tdigi: {error}");
    }
    let mut bytes = [0; LIMIT];
    let reason = bounded(error, &mut bytes)
        .and_then(public_error)
        .unwrap_or("Session failed. Run locally without --receiver-status for details.");
    writeln!(out, "tdigi: {reason}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use tdigi_core::{
        Cancel, Result,
        config::SoapyGain,
        source::{IqBlock, SourceInfo},
    };

    struct Opened {
        tracked: bool,
        provenance: CentreProvenance,
        gain: Option<f64>,
    }

    impl IqSource for Opened {
        fn info(&self) -> SourceInfo {
            SourceInfo {
                rf_center_hz: 7_074_000,
                rate_hz: 24_000,
                start_utc: time::OffsetDateTime::UNIX_EPOCH,
            }
        }

        fn is_live(&self) -> bool {
            true
        }

        fn tracks_dial(&self) -> bool {
            self.tracked
        }

        fn centre_provenance(&self) -> CentreProvenance {
            self.provenance
        }

        fn gain_db(&self) -> Option<f64> {
            self.gain
        }

        fn read_block(&mut self, _: &Cancel) -> Result<Option<IqBlock>> {
            panic!("reporting receiver settings must not consume IQ")
        }
    }

    #[test]
    fn opened_source_supplies_the_values_and_unverified_rf_stays_requested() {
        let config = Source::Soapy {
            driver: "private driver".into(),
            serial: "private serial".into(),
            channel: 0,
            rate: 12_000,
            freq_hz: 14_074_000,
            gain: SoapyGain::ManualDb(20.0),
        };
        let receiver = Receiver::new(&config);
        let mut opened = Opened {
            tracked: false,
            provenance: CentreProvenance::Verified,
            gain: Some(19.7),
        };
        let mut out = Vec::new();
        receiver.opened(&mut out, &opened).unwrap();
        assert_eq!(out, b"receiver status: receiver=1 source=soapy state=opened readback=driver rf_center_hz=7074000 rate_hz=24000 timing=hostArrivalUtc gain_db=19.7\n");
        out.clear();
        opened.provenance = CentreProvenance::Requested;
        opened.gain = Some(f64::NAN);
        receiver.opened(&mut out, &opened).unwrap();
        assert_eq!(out, b"receiver status: receiver=1 source=soapy state=opened readback=requested rf_center_hz=7074000 rate_hz=24000 timing=hostArrivalUtc gain_db=n/a\n");
        out.clear();
        crate::log_source(&mut out, &config, 0, true, false).unwrap();
        let text = String::from_utf8(out).unwrap();
        assert!(text.starts_with("SoapySDR requested: [redacted] serial=[redacted]"));
        assert!(!text.contains("private"));
    }

    #[test]
    fn driver_readback_requires_a_verified_radio_dial() {
        let receiver = Receiver {
            kind: "driver",
            readback: "requested",
        };
        for (tracked, provenance, expected) in [
            (false, CentreProvenance::Verified, "requested"),
            (true, CentreProvenance::Verified, "driver"),
            (true, CentreProvenance::Requested, "requested"),
        ] {
            let opened = Opened {
                tracked,
                provenance,
                gain: None,
            };
            let mut out = Vec::new();
            receiver.opened(&mut out, &opened).unwrap();
            let line = String::from_utf8(out).unwrap();
            assert!(line.contains(&format!("readback={expected} ")), "{line}");
        }
    }

    #[test]
    fn kiwi_ids_survive_retries_and_only_connected_receivers_show_settings() {
        use ConnectionPhase::*;
        let mut status = KiwiSliceStatus {
            negotiated_slices: vec![],
            id: 1,
            receiver: "wss://private.example/receiver".into(),
            center_hz: 7_074_000,
            rate_hz: 24_000,
            phase: Connecting,
            attempt: 1,
            retry_in_ms: None,
            error: None,
        };
        let mut out = Vec::new();
        kiwi(&mut out, &status, false).unwrap();
        assert!(out.ends_with(b" 7074000 Hz: Connecting None\n"));
        out.clear();
        kiwi(&mut out, &status, true).unwrap();
        status.phase = Connected;
        kiwi(&mut out, &status, true).unwrap();
        status.phase = Dropped;
        status.retry_in_ms = Some(2000);
        status.error = Some(format!("key=private\n{}", "x".repeat(4096)));
        kiwi(&mut out, &status, true).unwrap();
        let mut primary = status.clone();
        primary.id = 0;
        primary.attempt = 2;
        primary.phase = TooBusy;
        primary.retry_in_ms = Some(4000);
        kiwi(&mut out, &primary, true).unwrap();
        status.attempt = 2;
        status.phase = Reconnecting;
        status.retry_in_ms = None;
        kiwi(&mut out, &status, true).unwrap();
        status.phase = Connected;
        status.rate_hz = 12_000;
        status.center_hz = 14_074_000;
        kiwi(&mut out, &status, true).unwrap();
        status.phase = Stopped;
        kiwi(&mut out, &status, true).unwrap();
        assert_eq!(
            String::from_utf8(out).unwrap(),
            "receiver status: receiver=2 source=web_sdr attempt=1 state=connecting\n\
             receiver status: receiver=2 source=web_sdr attempt=1 state=connected readback=requested rf_center_hz=7074000 rate_hz=24000 timing=hostArrivalUtc gain_db=n/a\n\
             receiver status: receiver=2 source=web_sdr attempt=1 state=dropped retry_in_ms=2000\n\
             receiver status: receiver=1 source=web_sdr attempt=2 state=too_busy retry_in_ms=4000\n\
             receiver status: receiver=2 source=web_sdr attempt=2 state=reconnecting\n\
             receiver status: receiver=2 source=web_sdr attempt=2 state=connected readback=requested rf_center_hz=14074000 rate_hz=12000 timing=hostArrivalUtc gain_db=n/a\n\
             receiver status: receiver=2 source=web_sdr attempt=2 state=stopped\n"
        );
        assert!(kiwi(&mut [][..], &status, true).is_err());
        for kick in [KiwiKick::IpLimit, KiwiKick::OperatorKick] {
            status.error = Some(kick.to_string());
            let mut stopped = Vec::new();
            kiwi(&mut stopped, &status, true).unwrap();
            let line = String::from_utf8(stopped).unwrap();
            assert!(line.ends_with(&format!("receiver 2: {kick}\n")));
            assert!(!line.contains("retry_in_ms"));
        }
    }

    #[test]
    fn decoder_advice_belongs_only_to_the_failed_receiver_attempt() {
        use ConnectionPhase::*;
        let mut status = KiwiSliceStatus {
            negotiated_slices: vec![],
            id: 1,
            receiver: "private-slice".into(),
            center_hz: 7_074_000,
            rate_hz: 12_000,
            phase: Dropped,
            attempt: 1,
            retry_in_ms: Some(2000),
            error: Some("jt9 executable '/private/path' was not found".into()),
        };
        let mut out = Vec::new();
        kiwi(&mut out, &status, true).unwrap();
        let message = std::str::from_utf8(&out).unwrap();
        assert!(message.contains("state=dropped retry_in_ms=2000"));
        assert!(
            message.contains("receiver 2: Check the decoder"),
            "{message}"
        );
        assert!(!message.contains("private"));
        status.attempt += 1;
        status.retry_in_ms = None;
        for phase in [Reconnecting, Connected, Stopped] {
            status.phase = phase;
            out.clear();
            kiwi(&mut out, &status, true).unwrap();
            let message = std::str::from_utf8(&out).unwrap();
            assert!(!message.contains("decoder") && !message.contains("private"));
        }
        status.phase = Dropped;
        status.error = Some(format!("jt9 executable {}", "x".repeat(LIMIT)));
        out.clear();
        kiwi(&mut out, &status, true).unwrap();
        assert_eq!(
            out,
            b"receiver status: receiver=2 source=web_sdr attempt=2 state=dropped\n"
        );
    }

    #[test]
    fn web_sdr_hides_the_address_and_reports_the_negotiated_rate() {
        let config = tdigi_core::config::parse_config(
            r#"swl: true
source: {type: web_sdr, url: "private.example:8073/path?key=secret", rate: 12000, freq_hz: 7074000, opted_in: true}
slices: [{name: cw, mode: CW, decoder: cw, offset_hz: 0}]"#,
        ).unwrap();
        let mut out = Vec::new();
        crate::log_source(&mut out, &config.source, 0, false, false).unwrap();
        let text = String::from_utf8(out).unwrap();
        assert!(text.contains(" rate=12000 Hz rf_center=7074000 Hz offset=+0 Hz\n"));
        let mut out = Vec::new();
        crate::log_source(&mut out, &config.source, 0, true, false).unwrap();
        let text = String::from_utf8(out).unwrap();
        assert!(text.starts_with("web SDR requested: receiver=kiwi1"));
        assert!(!text.contains("private") && !text.contains("secret"));
        let mut out = Vec::new();
        let connected = Opened {
            tracked: false,
            provenance: CentreProvenance::Verified,
            gain: None,
        };
        Receiver::new(&config.source)
            .opened(&mut out, &connected)
            .unwrap();
        assert_eq!(out, b"receiver status: receiver=1 source=web_sdr state=opened readback=requested rf_center_hz=7074000 rate_hz=24000 timing=hostArrivalUtc gain_db=n/a\n");
    }

    #[test]
    fn audio_radio_reports_verified_dial_without_device_names() {
        let radio = Source::Ic7760 {
            port: "private-port".into(),
            virtual_port: "a".into(),
            baud: 19_200,
            address: 178,
            ptt_method: "cat".into(),
            audio_device: "private-input".into(),
            audio_channel: 0,
            receiver: "main".into(),
            rate: 24_000,
            freq_hz: 7_074_000,
            secondary: None,
            radio_scope: false,
        };
        let mut out = Vec::new();
        crate::log_source(&mut out, &radio, 0, true, false).unwrap();
        let opened = Opened {
            tracked: false,
            provenance: CentreProvenance::Verified,
            gain: None,
        };
        Receiver::new(&radio).opened(&mut out, &opened).unwrap();
        let text = String::from_utf8(out).unwrap();
        assert!(!text.contains("private"), "{text}");
        assert!(text.contains("source=ic7760 state=opened readback=driver rf_center_hz=7074000 rate_hz=24000 timing=hostArrivalUtc gain_db=n/a"), "{text}");
    }

    #[test]
    fn private_kicks_still_explain_the_failure() {
        let hidden = "untrusted\nreceiver status: forged";
        for (kick, expected) in [
            (KiwiKick::IpLimit, "listening limit"),
            (KiwiKick::OperatorKick, "receiver operator"),
            (KiwiKick::TooBusy(hidden.into()), "Receiver full"),
            (KiwiKick::Down(hidden.into()), "Receiver offline"),
            (KiwiKick::Redirect(hidden.into()), "redirected"),
            (KiwiKick::Badp(hidden.into()), "Access denied"),
            (KiwiKick::Backoff(hidden.into()), "requested a pause"),
            (KiwiKick::Inactivity(hidden.into()), "inactivity"),
        ] {
            let mut out = Vec::new();
            error(&mut out, &kick.into(), true).unwrap();
            let text = String::from_utf8(out).unwrap();
            assert!(text.contains(expected), "{text}");
            assert_eq!(text.lines().count(), 1);
            assert!(!text.contains("untrusted") && !text.contains("forged"));
        }
    }

    #[test]
    fn receiver_summary_keeps_counts_without_exposing_private_slice_names() {
        use tdigi_core::session::SessionStats;
        for slice in [
            r#"kiwi2-{"api_key":"private"}"#.to_owned(),
            "x".repeat(3000),
            "kiwi1-bad\nreceiver status: forged".to_owned(),
        ] {
            let stats = SessionStats {
                captured_samples: 2400,
                dropped_samples: 17,
                slots_decoded: 3,
                slots_failed_by_slice: [(slice.clone(), 2)].into(),
                digital_events_dropped: [(slice, 5), ("kiwi1-ft8".into(), 7)].into(),
                ..Default::default()
            };
            let mut out = Vec::new();
            multi_summary(&mut out, &stats, true).unwrap();
            let show = String::from_utf8(out).unwrap();
            assert!(
                !show.contains("private") && !show.contains("forged"),
                "{show}"
            );
            assert!(
                show.contains("captured_samples=2400 dropped_samples=17"),
                "{show}"
            );
            assert!(show.contains("slots_decoded=3"), "{show}");
            assert!(show.contains("decoder_failures=2"), "{show}");
            assert!(show.contains("digital_events_dropped=12"), "{show}");
        }
    }

    #[test]
    fn receiver_failures_keep_actionable_advice_without_the_selector() {
        for (err, hint) in [
            (
                "could not connect to rtl_tcp private:1234: Connection refused",
                "rtl_tcp",
            ),
            (
                "no Soapy RX device matches driver \"private\", serial \"private\"",
                "No matching SoapySDR",
            ),
            (
                "ambiguous Soapy selector for driver \"x\", serial \"private\"",
                "More than one",
            ),
            (
                "Ambiguous RTL-SDR serial \"private\". Dongles need distinct serials",
                "distinct serial",
            ),
        ] {
            let mut out = Vec::new();
            error(&mut out, &err.into(), true).unwrap();
            let show = String::from_utf8(out).unwrap();
            assert!(show.contains(hint) && !show.contains("private"), "{show}");
        }
    }

    #[test]
    fn status_numbers_live_warnings_without_printing_driver_text() {
        let plan = tdigi_core::config::parse_config(
            r#"swl: true
source: {type: web_sdr, url: "example.invalid:8073", rate: 12000, freq_hz: 7074000, opted_in: true}
slices:
  - {name: first, mode: CW, decoder: cw, offset_hz: 0}
  - {name: "serial=private", mode: CW, decoder: cw, offset_hz: 500}"#,
        )
        .unwrap();
        let warning = || Diagnostic::ContinuousFailed {
            slice: "serial=private".into(),
            mode: tdigi_core::decoder::Mode::Cw,
            error: "private.invalid:8073\nreceiver status: forged".into(),
        };
        assert_eq!(
            Labels::new(&plan.slices, false)
                .diagnostic(warning())
                .to_string(),
            warning().to_string()
        );
        let labels = Labels::new(&plan.slices, true);
        let line = labels.diagnostic(warning()).to_string();
        assert!(
            line.starts_with("slice 2 (CW): continuous receiver failed"),
            "{line}"
        );
        assert!(line.contains("resetting") && line.contains("[redacted]"));
        assert!(!line.contains("private") && !line.contains("forged"));
        assert_eq!(labels.name("first"), "1");
        assert_eq!(labels.name("outside plan"), "[redacted]");
    }

    #[test]
    fn receiver_errors_are_bounded_and_redacted_only_when_enabled() {
        for cause in [
            "receiver\u{2028}receiver status: forged".into(),
            "record\u{2029}spoofed".into(),
            "error\u{202e}reversed".into(),
            "wss://private.example/".into(),
            "guest:private@receiver.example/kiwi".into(),
            "guest@private.example:8073".into(),
            r#"{"api_key": "private"}"#.into(),
            "receiver\nreceiver status: forged".into(),
            "x".repeat(4096).into(),
        ] {
            let mut out = Vec::new();
            error(&mut out, &cause, true).unwrap();
            assert_eq!(
                out,
                b"tdigi: Session failed. Run locally without --receiver-status for details.\n"
            );
            out.clear();
            error(&mut out, &cause, false).unwrap();
            assert_eq!(String::from_utf8(out).unwrap(), format!("tdigi: {cause}\n"));
        }
    }
}
