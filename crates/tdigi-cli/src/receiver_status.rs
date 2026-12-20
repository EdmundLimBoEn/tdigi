use std::{
    fmt,
    io::{self, Write},
};
use tdigi_core::{
    config::Source,
    radio::CentreProvenance,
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
            Source::Driver { .. } => ("driver", "requested"),
            Source::Ic7760 { .. } => ("ic7760", "driver"),
        };
        Self { kind, readback }
    }

    pub(super) fn opened(&self, mut out: impl Write, source: &dyn IqSource) -> io::Result<()> {
        let info = source.info();
        let readback = match source.centre_provenance() {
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
        return writeln!(
            out,
            "{} {} Hz: {:?} {:?}",
            status.receiver, status.center_hz, status.phase, status.error
        );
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
    writeln!(out)
}

// A profile name or decoder error must not be able to inject a status line.
pub(super) struct Detail<T>(pub(super) T, pub(super) bool);

impl<T: fmt::Display> fmt::Display for Detail<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self(value, enabled) = self;
        if !enabled {
            return fmt::Display::fmt(value, f);
        }
        let mut bytes = [0; LIMIT];
        let text = bounded(value, &mut bytes).filter(|s| !sensitive(s));
        f.write_str(text.unwrap_or("[redacted]"))
    }
}

const LIMIT: usize = 2048;

fn bounded(value: impl fmt::Display, bytes: &mut [u8; LIMIT]) -> Option<&str> {
    let mut remaining = &mut bytes[..];
    write!(remaining, "{value}").ok()?;
    let len = LIMIT - remaining.len();
    std::str::from_utf8(&bytes[..len]).ok()
}

fn public_error(message: &str) -> &str {
    // These backend errors include receiver identifiers or an example URL.
    // Match only the fixed prefix and omit all dynamic text.
    if message.starts_with("Couldn't read that receiver address.") {
        "Couldn't read that receiver address. Try host:8073."
    } else if message.starts_with("could not connect to rtl_tcp ") {
        "Could not connect to rtl_tcp. Check the host and port."
    } else if message.starts_with("no Soapy RX device matches driver ") {
        "No matching SoapySDR receiver. Check the driver and serial number."
    } else if message.starts_with("ambiguous Soapy selector for driver ") {
        "More than one SoapySDR receiver matches. Select a unique device."
    } else if message.starts_with("Ambiguous RTL-SDR serial ") {
        "RTL-SDR receivers need distinct serial numbers."
    } else if sensitive(message) {
        "[redacted]"
    } else {
        message
    }
}

fn sensitive(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    text.chars().any(|c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
        || lower.contains("://")
        || (lower.contains('@') && lower.contains(':'))
        || lower.contains("could not connect to rtl_tcp ")
        || lower.contains("serial ")
        || lower.contains("bearer ")
        || lower.match_indices(['=', ':']).any(|(index, _)| {
            let key = lower[..index].trim_end_matches([' ', '"', '\'']);
            [
                "password",
                "passwd",
                "pwd",
                "token",
                "key",
                "secret",
                "authorization",
            ]
            .iter()
            .any(|&suffix| key.ends_with(suffix))
        })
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
        .map(public_error)
        .unwrap_or("[redacted]");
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
        crate::log_source(&mut out, &config, 0, true).unwrap();
        let text = String::from_utf8(out).unwrap();
        assert!(text.starts_with("SoapySDR requested: [redacted] serial=[redacted]"));
        assert!(!text.contains("private"));
    }

    #[test]
    fn kiwi_ids_survive_retries_and_only_connected_receivers_show_settings() {
        use ConnectionPhase::*;
        let mut status = KiwiSliceStatus {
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
    }

    #[test]
    fn web_sdr_hides_the_address_and_reports_the_negotiated_rate() {
        let config = tdigi_core::config::parse_config(
            r#"swl: true
source: {type: web_sdr, url: "private.example:8073/path?key=secret", rate: 12000, freq_hz: 7074000, opted_in: true}
slices: [{name: cw, mode: CW, decoder: cw, offset_hz: 0}]"#,
        ).unwrap();
        let mut out = Vec::new();
        crate::log_source(&mut out, &config.source, 0, false).unwrap();
        let text = String::from_utf8(out).unwrap();
        assert!(text.contains(" rate=12000 Hz rf_center=7074000 Hz offset=+0 Hz\n"));
        let mut out = Vec::new();
        crate::log_source(&mut out, &config.source, 0, true).unwrap();
        let text = String::from_utf8(out).unwrap();
        assert!(text.starts_with("web SDR requested: url=[redacted]"));
        assert!(!text.contains("private") && !text.contains("secret"));
        let mut out = Vec::new();
        let connected = Opened {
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
        };
        let mut out = Vec::new();
        crate::log_source(&mut out, &radio, 0, true).unwrap();
        let opened = Opened {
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
            assert_eq!(out, b"tdigi: [redacted]\n");
            out.clear();
            error(&mut out, &cause, false).unwrap();
            assert_eq!(String::from_utf8(out).unwrap(), format!("tdigi: {cause}\n"));
        }
    }
}
