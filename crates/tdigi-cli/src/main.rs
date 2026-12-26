mod jsonl;

use clap::{Args, Parser, Subcommand, ValueEnum};
use std::{
    io::{self, Write},
    path::PathBuf,
    process::ExitCode,
};
use tdigi_core::{
    Cancel, Cancelled, Result, Session, SessionStats,
    config::{Config, Format, Profile, Slice, Source, load_config, open_source, validate},
    decoder::Mode,
    dx_info,
    dxcc::CountryFile,
    reporter::parse_message,
    session::{ReceiveRecord, SessionEvent},
    source::{Gain, ReceiverProfile, RtlConfig},
};

// A disconnected diagnostics reader must not interrupt the decode stream.
macro_rules! diagnostic {
    ($($args:tt)*) => {{
        let _ = writeln!(io::stderr().lock(), $($args)*);
    }};
}

#[derive(Parser)]
#[command(version, about = "TDIGI — receive-only FT8/FT4/CW monitoring")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    M1 {
        #[command(subcommand)]
        command: M1,
    },
}

#[derive(Subcommand)]
enum M1 {
    Replay(Replay),
    Live(Live),
}

#[derive(Args)]
struct Common {
    /// Write one JSON object per digital decode, CW character or text fragment to stdout
    #[arg(long)]
    jsonl: bool,
    #[arg(long = "disable-mode", value_enum)]
    disable_modes: Vec<ModeArg>,
    #[arg(long)]
    dx_info: bool,
    #[arg(long, default_value = "")]
    own_grid: String,
    #[arg(long)]
    config: Option<PathBuf>,
    #[arg(long)]
    jt9: Option<PathBuf>,
    #[arg(long)]
    rate: Option<u32>,
    #[arg(long)]
    center: Option<i64>,
    #[arg(long, allow_negative_numbers = true)]
    offset: Option<i64>,
}

#[derive(Args)]
struct Replay {
    #[command(flatten)]
    common: Common,
    #[arg(long)]
    iq: Option<PathBuf>,
    #[arg(long, value_enum)]
    format: Option<FormatArg>,
    #[arg(long)]
    start_utc: Option<String>,
}

#[derive(Args)]
struct Live {
    #[command(flatten)]
    common: Common,
    #[arg(long, value_enum)]
    source: Option<LiveSource>,
    #[arg(long)]
    endpoint: Option<String>,
    #[arg(long, value_enum)]
    profile: Option<ProfileArg>,
    #[arg(long, allow_negative_numbers = true)]
    converter_offset_hz: Option<i64>,
    #[arg(
        long,
        allow_negative_numbers = true,
        conflicts_with = "converter_offset_hz"
    )]
    converter_offset_mhz: Option<f64>,
    #[arg(long, num_args = 0..=1, default_missing_value = "true")]
    invert: Option<bool>,
    #[arg(long, num_args = 0..=1, default_missing_value = "true")]
    bias_tee: Option<bool>,
    #[arg(long, allow_negative_numbers = true)]
    ppm: Option<i32>,
    #[arg(
        long,
        allow_negative_numbers = true,
        help = "Auto or manual gain in tenths of a dB"
    )]
    gain: Option<String>,
}

#[derive(Clone, Copy, ValueEnum)]
enum FormatArg {
    Cf32le,
    S16le,
}

#[derive(Clone, Copy, ValueEnum)]
#[value(rename_all = "snake_case")]
enum ProfileArg {
    Tuner,
    DirectQ,
    Converter,
}

#[derive(Clone, Copy, ValueEnum)]
#[value(rename_all = "snake_case")]
enum LiveSource {
    RtlTcp,
}

#[derive(Clone, Copy, ValueEnum)]
enum ModeArg {
    Ft8,
    Ft4,
    Js8call,
    Olivia,
    Rtty,
    Cw,
    Psk31,
}

impl ModeArg {
    fn matches(self, mode: Mode) -> bool {
        match self {
            Self::Ft8 => mode == Mode::Ft8,
            Self::Ft4 => mode == Mode::Ft4,
            Self::Js8call => matches!(
                mode,
                Mode::Js8 | Mode::Js8Fast | Mode::Js8Turbo | Mode::Js8Slow
            ),
            Self::Olivia => matches!(mode, Mode::Olivia | Mode::Olivia16),
            Self::Rtty => mode == Mode::Rtty,
            Self::Cw => mode == Mode::Cw,
            Self::Psk31 => mode == Mode::Psk31,
        }
    }
}

fn lookup_dx(
    message: &str,
    sender: Option<&str>,
    own_grid: &str,
    countries: &CountryFile,
) -> Option<dx_info::DxInfo> {
    let parsed = parse_message(message);
    parsed
        .as_ref()
        .map(|m| m.sender.as_str())
        .or(sender)
        .and_then(|call| {
            dx_info::for_call(
                countries,
                call,
                parsed.as_ref().and_then(|m| m.grid.as_deref()),
                own_grid,
            )
        })
}

fn dx_suffix(info: Option<&dx_info::DxInfo>) -> String {
    match info {
        Some(info) => format!(
            " call={} dxcc={} prefix={} distance_km={} bearing_deg={} approx={}",
            info.call,
            info.entity.replace(' ', "_"),
            info.prefix,
            info.distance_km.map(|n| n.to_string()).unwrap_or_default(),
            info.bearing_deg.map(|n| n.to_string()).unwrap_or_default(),
            info.approximate
        ),
        None => " call= dxcc= prefix= distance_km= bearing_deg= approx=false".into(),
    }
}

enum OutputFormat {
    Plain,
    KiwiDebug,
    Jsonl,
}

struct DecodeOutput<'a, W> {
    writer: W,
    format: OutputFormat,
    dx: Option<(&'a CountryFile, &'a str)>,
    cancel: &'a Cancel,
    error: Option<io::Error>,
}

impl<'a, W: Write> DecodeOutput<'a, W> {
    fn new(
        writer: W,
        cancel: &'a Cancel,
        jsonl: bool,
        multi_kiwi: bool,
        dx: Option<(&'a CountryFile, &'a str)>,
    ) -> Self {
        Self {
            writer,
            format: if jsonl {
                OutputFormat::Jsonl
            } else if multi_kiwi {
                OutputFormat::KiwiDebug
            } else {
                OutputFormat::Plain
            },
            dx,
            cancel,
            error: None,
        }
    }

    fn kiwi_session(&mut self, event: SessionEvent) {
        match event {
            SessionEvent::DecodeInEpoch { record, context } => {
                self.receive(record, Some(context.rf_epoch))
            }
            SessionEvent::Decode(record) => self.receive(record, None),
            _ => {}
        }
    }

    fn receive(&mut self, record: ReceiveRecord, rf_epoch: Option<u64>) {
        // Cancellation can leave queued records behind a partially written line.
        if self.error.is_none()
            && let Err(error) = self.write_record(&record, rf_epoch)
        {
            self.error = Some(error);
            self.cancel.cancel();
        }
    }

    fn write_record(&mut self, record: &ReceiveRecord, rf_epoch: Option<u64>) -> io::Result<()> {
        let dx = match (self.dx, record) {
            (Some((countries, grid)), ReceiveRecord::Digital(decode)) => lookup_dx(
                &decode.message,
                decode.js8.as_ref().and_then(|m| m.sender.as_deref()),
                grid,
                countries,
            ),
            _ => None,
        };
        if matches!(self.format, OutputFormat::Jsonl) {
            return jsonl::write(&mut self.writer, record, dx.as_ref(), rf_epoch);
        }
        let suffix = if self.dx.is_some() && matches!(record, ReceiveRecord::Digital(_)) {
            dx_suffix(dx.as_ref())
        } else {
            String::new()
        };
        if matches!(self.format, OutputFormat::KiwiDebug) {
            return writeln!(self.writer, "{record:?}{suffix}");
        }
        match record {
            ReceiveRecord::Digital(decode) => writeln!(self.writer, "{decode}{suffix}"),
            ReceiveRecord::Text(record) => writeln!(
                self.writer,
                "{} {} {} {} {} Hz {}",
                record.event.utc,
                record.mode,
                record.slice,
                record.dial_hz,
                record.event.audio_hz,
                record.event.text
            ),
            ReceiveRecord::Cw(record) => writeln!(
                self.writer,
                "{} CW {} {} {:.0} Hz {:.1} WPM {:.2} {}",
                record.event.utc,
                record.slice,
                record.dial_hz,
                record.event.tone_hz,
                record.event.wpm,
                record.event.confidence,
                record.event.text
            ),
        }
    }

    fn finish(self, result: Result<SessionStats>) -> Result<SessionStats> {
        if let Some(error) = self.error
            && error.kind() != io::ErrorKind::BrokenPipe
        {
            return Err(format!("Could not write decoded output: {error}").into());
        }
        result
    }
}

impl From<FormatArg> for Format {
    fn from(value: FormatArg) -> Self {
        match value {
            FormatArg::Cf32le => Self::Cf32le,
            FormatArg::S16le => Self::S16le,
        }
    }
}

impl From<ProfileArg> for Profile {
    fn from(value: ProfileArg) -> Self {
        match value {
            ProfileArg::Tuner => Self::Tuner,
            ProfileArg::DirectQ => Self::DirectQ,
            ProfileArg::Converter => Self::Converter,
        }
    }
}

fn receiver_log(config: &RtlConfig, offset: i64) -> Result<String> {
    let gain = match config.gain {
        Gain::Auto => "auto".into(),
        Gain::Manual(tenths) => format!("{:.1} dB", f64::from(tenths) / 10.0),
    };
    let profile = match config.profile {
        ReceiverProfile::Tuner => "tuner",
        ReceiverProfile::DirectQ => "direct_q",
        ReceiverProfile::Converter => "converter",
    };
    Ok(format!(
        "rtl_tcp: gain={gain} receiver_profile={profile} rate={} Hz rf_center={} Hz tune={} Hz offset={offset:+} Hz ppm={} bias_tee={} converter_offset={} Hz invert={}",
        config.rate_hz,
        config.rf_center_hz,
        config.tuner_hz()?,
        config.ppm,
        config.bias_tee,
        config.converter_offset_hz,
        config.invert,
    ))
}

fn required<T>(value: Option<T>, flag: &str) -> Result<T> {
    value.ok_or_else(|| format!("missing --{flag}").into())
}

impl Common {
    fn flags_present(&self) -> bool {
        self.rate.is_some() || self.center.is_some() || self.offset.is_some()
    }
    fn config(self, source: Source) -> Result<Config> {
        Ok(Config::new(
            source,
            vec![Slice {
                name: "ft8".into(),
                mode: Mode::Ft8,
                decoder: "jt9".into(),
                offset_hz: required(self.offset, "offset")?,
            }],
        ))
    }
}

fn log_source(source: &Source, offset: i64) -> Result<()> {
    match source {
        Source::File { rate, freq_hz, .. } => {
            diagnostic!(
                "file: gain=n/a receiver_profile=file rate={rate} Hz rf_center={freq_hz} Hz tune=n/a offset={offset:+} Hz ppm=n/a bias_tee=n/a converter_offset=n/a invert=n/a"
            );
        }
        Source::RtlTcp { .. } => {
            diagnostic!("{}", receiver_log(&source.rtl_config()?, offset)?);
        }
        Source::Soapy {
            driver,
            serial,
            channel,
            rate,
            freq_hz,
            gain,
        } => {
            diagnostic!(
                "SoapySDR requested: {driver} serial={serial} RX channel={channel} gain={gain:?} rate={rate} Hz rf_center={freq_hz} Hz offset={offset:+} Hz"
            );
        }
        Source::WebSdr {
            url, rate, freq_hz, ..
        } => {
            diagnostic!(
                "web SDR requested: url={url} rate={rate} Hz rf_center={freq_hz} Hz offset={offset:+} Hz"
            );
        }
        Source::Driver {
            driver,
            rate,
            freq_hz,
            ..
        } => {
            diagnostic!("Receiver driver {driver} {rate} {freq_hz} {offset}");
        }
        Source::Ic7760 {
            port,
            receiver,
            rate,
            freq_hz,
            ..
        } => {
            diagnostic!("IC-7760 receiver {port} {receiver} {rate} {freq_hz}");
        }
    }
    if source.is_live() {
        diagnostic!(
            "warning: FT8/FT4 need the PC clock synchronized to UTC within ~1 s (enable NTP)"
        );
    }
    Ok(())
}

fn run(cli: Cli) -> Result<()> {
    let Command::M1 { command } = cli.command;
    let common = match &command {
        M1::Replay(args) => &args.common,
        M1::Live(args) => &args.common,
    };
    let disabled = common.disable_modes.clone();
    let dx_enabled = common.dx_info;
    let jsonl = common.jsonl;
    let own_grid = common.own_grid.clone();
    if !own_grid.is_empty() && dx_info::grid_position(&own_grid).is_none() {
        return Err("--own-grid must be a four or six character Maidenhead locator".into());
    }
    let (mut config, jt9, live) = match command {
        M1::Replay(args) => {
            let common = args.common;
            let jt9 = common.jt9.clone();
            let config = if let Some(path) = &common.config {
                if common.flags_present()
                    || args.iq.is_some()
                    || args.format.is_some()
                    || args.start_utc.is_some()
                {
                    return Err("--config cannot be combined with source or slice flags".into());
                }
                load_config(path)?
            } else {
                let source = Source::File {
                    path: required(args.iq, "iq")?,
                    format: required(args.format, "format")?.into(),
                    rate: required(common.rate, "rate")?,
                    freq_hz: required(common.center, "center")?,
                    start_utc: required(args.start_utc, "start-utc")?,
                };
                common.config(source)?
            };
            (config, jt9, false)
        }
        M1::Live(args) => {
            let common = args.common;
            let jt9 = common.jt9.clone();
            let config = if let Some(path) = &common.config {
                if common.flags_present()
                    || args.source.is_some()
                    || args.endpoint.is_some()
                    || args.profile.is_some()
                    || args.converter_offset_hz.is_some()
                    || args.converter_offset_mhz.is_some()
                    || args.invert.is_some()
                    || args.bias_tee.is_some()
                    || args.ppm.is_some()
                    || args.gain.is_some()
                {
                    return Err("--config cannot be combined with source or slice flags".into());
                }
                load_config(path)?
            } else {
                required(args.source, "source")?;
                let source = Source::RtlTcp {
                    endpoint: required(args.endpoint, "endpoint")?,
                    rate: required(common.rate, "rate")?,
                    freq_hz: required(common.center, "center")?,
                    receiver_profile: required(args.profile, "profile")?.into(),
                    converter_offset_hz: args.converter_offset_hz,
                    converter_offset_mhz: args.converter_offset_mhz,
                    invert: args.invert.unwrap_or(false),
                    bias_tee: args.bias_tee.unwrap_or(false),
                    ppm: args.ppm.unwrap_or(0),
                    gain: args.gain.unwrap_or_else(|| "auto".into()),
                };
                common.config(source)?
            };
            (config, jt9, true)
        }
    };
    config
        .slices
        .retain(|slice| !disabled.iter().any(|mode| mode.matches(slice.mode)));
    if let Source::WebSdr { extra_slices, .. } = &mut config.source {
        for extra in extra_slices.iter_mut() {
            extra
                .slices
                .retain(|slice| !disabled.iter().any(|mode| mode.matches(slice.mode)));
        }
        extra_slices.retain(|extra| !extra.slices.is_empty());
    }
    if config.slices.is_empty() {
        return Err("No enabled decoder slices remain".into());
    }
    validate(&config, live)?;
    let countries = dx_enabled.then(CountryFile::bundled);
    let cancel = Cancel::new();
    let interrupt = cancel.clone();
    ctrlc::set_handler(move || interrupt.cancel())?;
    let jt9 = jt9.unwrap_or_else(|| PathBuf::from("jt9"));
    log_source(&config.source, config.slices[0].offset_hz)?;
    if config.slices.len() > 1 {
        for slice in &config.slices {
            diagnostic!(
                "slice: {} {} offset={:+} Hz",
                slice.name,
                slice.mode,
                slice.offset_hz
            );
        }
    }
    let multi_kiwi =
        matches!(&config.source, Source::WebSdr { extra_slices, .. } if !extra_slices.is_empty());
    let mut output = DecodeOutput::new(
        io::stdout(),
        &cancel,
        jsonl,
        multi_kiwi,
        countries
            .as_ref()
            .map(|countries| (countries, own_grid.as_str())),
    );
    if multi_kiwi {
        use tdigi_core::source::multi_kiwi::{MultiKiwiEvent, MultiKiwiSource};
        let source = MultiKiwiSource::from_config(&config.source, &config.slices)?;
        let result = source.run(&cancel, 1, &jt9, config.depth, |event| match event {
            MultiKiwiEvent::Status(status) => diagnostic!(
                "{} {} Hz: {:?} {:?}",
                status.receiver,
                status.center_hz,
                status.phase,
                status.error
            ),
            MultiKiwiEvent::Session(event) => output.kiwi_session(*event),
            _ => {}
        });
        let stats = output.finish(result)?;
        diagnostic!("{stats:?}");
        return Ok(());
    }
    let stats = match open_source(config.source, &cancel) {
        Err(error) if error.is::<Cancelled>() => SessionStats::default(),
        Err(error) => return Err(error),
        Ok(source) => {
            let session =
                Session::new_multi_with_depth(source, &config.slices, &jt9, config.depth)?;
            let progress = session.progress();
            let result = session.run_received(
                &cancel,
                |record| output.receive(record, None),
                |diagnostic| diagnostic!("warning: {diagnostic}"),
                None,
            );
            let delivery_stats = progress.snapshot();
            for (kind, drops) in [
                ("CW", delivery_stats.cw_events_dropped),
                ("audio block", delivery_stats.audio_blocks_dropped_by_slice),
                ("text", delivery_stats.text_events_dropped),
                ("digital", delivery_stats.digital_events_dropped),
            ] {
                for (slice, count) in drops {
                    if count > 0 {
                        diagnostic!(
                            "warning: dropped {count} overloaded live {kind} events on slice {slice}"
                        );
                    }
                }
            }
            output.finish(result)?
        }
    };
    diagnostic!(
        "SWL: decoded {} slots, dropped {}, clipped {} samples",
        stats.slots_decoded,
        stats.slots_dropped,
        stats.clipped_samples
    );
    for (slice, dropped) in &stats.slots_dropped_by_slice {
        let failed = stats.slots_failed_by_slice[slice];
        if *dropped > 0 || failed > 0 {
            diagnostic!(
                "SWL: slice {slice}: dropped {dropped} queued slots, {failed} decoder failures"
            );
        }
    }
    Ok(())
}

fn main() -> ExitCode {
    match run(Cli::parse()) {
        Ok(()) => ExitCode::SUCCESS,
        // A source can observe cancellation while flushing a control message.
        Err(error) if error.is::<Cancelled>() => ExitCode::SUCCESS,
        Err(error) => {
            diagnostic!("tdigi: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};
    use tdigi_core::{
        config::parse_config,
        decoder::{Provenance, parse_jt9_mode},
        session::RfContext,
    };

    #[test]
    fn jsonl_is_opt_in_for_both_commands() {
        for command in ["live", "replay"] {
            for enabled in [false, true] {
                let mut args = vec!["tdigi", "m1", command, "--config", "test.yaml", "--dx-info"];
                if enabled {
                    args.push("--jsonl");
                }
                let Command::M1 { command } = Cli::try_parse_from(args).unwrap().command;
                let common = match command {
                    M1::Live(args) => args.common,
                    M1::Replay(args) => args.common,
                };
                assert_eq!(common.jsonl, enabled);
                assert!(common.dx_info);
            }
        }
    }

    fn kiwi_decode() -> ReceiveRecord {
        let mut decode = parse_jt9_mode(
            "120007 -12 -0.2 1500 +  CQ K2ABC FN31\n<DecodeFinished> 0 1 0",
            time::macros::datetime!(2026-12-04 12:00:07.5 UTC),
            "kiwi2-RX \"B\"",
            14_080_000,
            Mode::Ft4,
        )
        .unwrap()
        .remove(0);
        decode.provenance = Provenance::Live;
        decode.low_confidence = true;
        ReceiveRecord::Digital(decode)
    }

    #[test]
    fn jsonl_multi_kiwi_keeps_the_slice_and_epoch_without_receiver_details() {
        let render = |jsonl| {
            let cancel = Cancel::new();
            let mut bytes = Vec::new();
            let mut output = DecodeOutput::new(&mut bytes, &cancel, jsonl, true, None);
            output.kiwi_session(SessionEvent::BandRetuneRejected("unrelated status".into()));
            output.kiwi_session(SessionEvent::DecodeInEpoch {
                context: RfContext {
                    receiver_id: "https://receiver.invalid".into(),
                    session_id: 1,
                    rf_epoch: 2,
                    slice_id: "internal".into(),
                },
                record: kiwi_decode(),
            });
            output.finish(Ok(SessionStats::default())).unwrap();
            String::from_utf8(bytes).unwrap()
        };
        assert_eq!(render(false), format!("{:?}\n", kiwi_decode()));
        assert_eq!(
            serde_json::from_str::<Value>(&render(true)).unwrap(),
            json!({
                "kind": "digital", "utc": "2026-12-04T12:00:07.5Z", "mode": "FT4",
                "slice": "kiwi2-RX \"B\"", "rf_epoch": 2, "dial_hz": 14080000, "df_hz": 1500,
                "rf_hz": 14081500, "provenance": "live", "message": "CQ K2ABC FN31",
                "snr_db": -12, "dt_s": -0.2, "low_confidence": true
            })
        );
    }

    #[test]
    fn jsonl_handles_unrepresentable_frequency_and_time_without_wrapping() {
        let ReceiveRecord::Digital(mut decode) = kiwi_decode() else {
            unreachable!()
        };
        let mut bytes = Vec::new();
        decode.dial_hz = i64::MAX;
        jsonl::write(
            &mut bytes,
            &ReceiveRecord::Digital(decode.clone()),
            None,
            None,
        )
        .unwrap();
        let row: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(row.get("rf_hz"), Some(&Value::Null));

        decode.slot_utc = time::Date::MIN.midnight().assume_utc();
        let len = bytes.len();
        assert!(jsonl::write(&mut bytes, &ReceiveRecord::Digital(decode), None, None).is_err());
        assert_eq!(bytes.len(), len);
    }

    #[test]
    fn jsonl_stops_after_a_partial_write_even_with_queued_records() {
        struct ShortWrite(usize);
        impl Write for ShortWrite {
            fn write(&mut self, _: &[u8]) -> io::Result<usize> {
                self.0 += 1;
                if self.0 == 1 {
                    Ok(1)
                } else {
                    Err(io::Error::other("disk full"))
                }
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        let cancel = Cancel::new();
        let mut output = DecodeOutput::new(ShortWrite(0), &cancel, true, false, None);
        output.receive(kiwi_decode(), None);
        assert!(cancel.is_cancelled());
        output.receive(kiwi_decode(), None);
        assert_eq!(output.writer.0, 2);
        let error = output.finish(Ok(SessionStats::default())).unwrap_err();
        assert_eq!(
            error.to_string(),
            "Could not write decoded output: disk full"
        );
    }

    #[test]
    fn live_config_receiver_log() {
        let good = include_str!("../../../examples/m1-rtl-tcp.yaml");
        let converter = good
            .replace("receiver_profile: tuner", "receiver_profile: converter")
            .replace("converter_offset_hz: 0", "converter_offset_mhz: 125")
            .replace("gain: auto", "gain: '197'")
            .replace("invert: false", "invert: true")
            .replace("bias_tee: false", "bias_tee: true")
            .replace("ppm: 0", "ppm: 13");
        let config = parse_config(&converter)
            .unwrap()
            .source
            .rtl_config()
            .unwrap();
        assert_eq!(
            receiver_log(&config, 24_000).unwrap(),
            "rtl_tcp: gain=19.7 dB receiver_profile=converter rate=2048000 Hz rf_center=14050000 Hz tune=139050000 Hz offset=+24000 Hz ppm=13 bias_tee=true converter_offset=125000000 Hz invert=true"
        );
    }
    #[test]
    fn dx_flags_keep_default_output_opt_in_and_resolve_portable_call() {
        let parsed = Cli::try_parse_from([
            "tdigi",
            "m1",
            "replay",
            "--config",
            "test.yaml",
            "--disable-mode",
            "js8call",
            "--dx-info",
            "--own-grid",
            "OJ11",
        ])
        .unwrap();
        let Command::M1 {
            command: M1::Replay(replay),
        } = parsed.command
        else {
            panic!("expected replay")
        };
        assert!(replay.common.disable_modes[0].matches(Mode::Js8Fast));
        assert!(replay.common.dx_info);
        let countries = CountryFile::bundled();
        let info = lookup_dx("CQ 9V1/K0EDL OJ11", None, "OJ11", &countries);
        let suffix = dx_suffix(info.as_ref());
        assert!(suffix.contains("dxcc=Singapore"), "{suffix}");
        assert!(suffix.contains("approx=false"), "{suffix}");
        assert!(suffix.contains("distance_km=0"), "{suffix}");
    }
}
