use clap::{Args, Parser, Subcommand, ValueEnum};
use std::{collections::HashSet, path::PathBuf, process::ExitCode};
use tdigi_core::{
    Cancel, Cancelled, Decode, Result, Session, SessionStats,
    config::{Config, Format, Profile, Slice, Source, load_config, open_source, validate},
    decoder::Mode,
    dx_info,
    dxcc::CountryFile,
    reporter::{parse_message, valid_call},
    source::{Gain, ReceiverProfile, RtlConfig},
};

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
    #[arg(long = "disable-mode", value_enum)]
    disable_modes: Vec<ModeArg>,
    /// Show only digital decodes from a new grid or DXCC entity this session
    #[arg(long, value_enum)]
    first_heard: Option<FirstHeard>,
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

#[derive(Clone, Copy, ValueEnum)]
enum FirstHeard {
    Grid,
    Dxcc,
    Either,
}

struct DigitalOutput {
    first_heard: Option<FirstHeard>,
    countries: Option<CountryFile>,
    dx_info: bool,
    grids: HashSet<String>,
    entities: HashSet<String>,
}

impl DigitalOutput {
    fn new(first_heard: Option<FirstHeard>, dx_info: bool) -> Self {
        Self {
            first_heard,
            countries: (dx_info
                || matches!(first_heard, Some(FirstHeard::Dxcc | FirstHeard::Either)))
            .then(CountryFile::bundled),
            dx_info,
            grids: HashSet::new(),
            entities: HashSet::new(),
        }
    }

    // None suppresses the row. An empty suffix leaves its original format intact.
    fn suffix(&mut self, decode: &Decode, own_grid: &str) -> Option<String> {
        if self.first_heard.is_none() && !self.dx_info {
            return Some(String::new());
        }
        // With no filter, retain the existing DX columns. For first-heard, only
        // FT8/FT4 identify a station in the message text.
        let parsed = if self.first_heard.is_none() || decode.mode.is_jt9() {
            parse_message(&decode.message)
        } else {
            None
        };
        let grid = parsed.as_ref().and_then(|m| m.grid.as_deref());
        let sender = match (&parsed, self.first_heard) {
            (Some(message), _) => Some(message.sender.as_str()),
            (None, None) => decode.js8.as_ref().and_then(|m| m.sender.as_deref()),
            (None, Some(_)) if decode.mode.js8_speed().is_some() => {
                let meta = decode.js8.as_ref()?;
                let sender = meta.sender.as_deref()?;
                if !meta.complete || decode.low_confidence || !valid_call(sender) {
                    return None;
                }
                Some(sender.trim())
            }
            _ => return None,
        };
        let info = self
            .countries
            .as_ref()
            .and_then(|countries| dx_info::for_call(countries, sender?, grid, own_grid));
        if let Some(filter) = self.first_heard {
            // Record both locations before testing either, even when the first one is new.
            let new_grid = grid
                .and_then(|g| g.get(..4))
                .is_some_and(|square| self.grids.insert(square.to_owned()));
            let new_dxcc = info
                .as_ref()
                .is_some_and(|dx| self.entities.insert(dx.prefix.clone()));
            let show = match filter {
                FirstHeard::Grid => new_grid,
                FirstHeard::Dxcc => new_dxcc,
                FirstHeard::Either => new_grid || new_dxcc,
            };
            if !show {
                return None;
            }
        }
        Some(if self.dx_info {
            dx_suffix(info)
        } else {
            String::new()
        })
    }
}

fn dx_suffix(info: Option<dx_info::DxInfo>) -> String {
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
            eprintln!(
                "file: gain=n/a receiver_profile=file rate={rate} Hz rf_center={freq_hz} Hz tune=n/a offset={offset:+} Hz ppm=n/a bias_tee=n/a converter_offset=n/a invert=n/a"
            );
        }
        Source::RtlTcp { .. } => {
            eprintln!("{}", receiver_log(&source.rtl_config()?, offset)?);
        }
        Source::Soapy {
            driver,
            serial,
            channel,
            rate,
            freq_hz,
            gain,
        } => {
            eprintln!(
                "SoapySDR requested: {driver} serial={serial} RX channel={channel} gain={gain:?} rate={rate} Hz rf_center={freq_hz} Hz offset={offset:+} Hz"
            );
        }
        Source::WebSdr {
            url, rate, freq_hz, ..
        } => {
            eprintln!(
                "web SDR requested: url={url} rate={rate} Hz rf_center={freq_hz} Hz offset={offset:+} Hz"
            );
        }
        Source::Driver {
            driver,
            rate,
            freq_hz,
            ..
        } => {
            eprintln!("Receiver driver {driver} {rate} {freq_hz} {offset}");
        }
        Source::Ic7760 {
            port,
            receiver,
            rate,
            freq_hz,
            ..
        } => {
            eprintln!("IC-7760 receiver {port} {receiver} {rate} {freq_hz}");
        }
    }
    if source.is_live() {
        eprintln!(
            "warning: FT8/FT4 need the PC clock synchronized to UTC within ~1 s (enable NTP)"
        );
    }
    Ok(())
}

fn run(cli: Cli) -> Result<()> {
    let Command::M1 { command } = cli.command;
    let common = match &command {
        M1::Replay(replay) => &replay.common,
        M1::Live(live) => &live.common,
    };
    let disabled = common.disable_modes.clone();
    let own_grid = common.own_grid.clone();
    let first_heard = common.first_heard;
    let dx_enabled = common.dx_info;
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
    let mut digital = DigitalOutput::new(first_heard, dx_enabled);
    let cancel = Cancel::new();
    let interrupt = cancel.clone();
    ctrlc::set_handler(move || interrupt.cancel())?;
    let jt9 = jt9.unwrap_or_else(|| PathBuf::from("jt9"));
    log_source(&config.source, config.slices[0].offset_hz)?;
    if config.slices.len() > 1 {
        for slice in &config.slices {
            eprintln!(
                "slice: {} {} offset={:+} Hz",
                slice.name, slice.mode, slice.offset_hz
            );
        }
    }
    if matches!(&config.source, Source::WebSdr { extra_slices, .. } if !extra_slices.is_empty()) {
        use tdigi_core::source::multi_kiwi::{MultiKiwiEvent, MultiKiwiSource};
        let source = MultiKiwiSource::from_config(&config.source, &config.slices)?;
        let stats = source.run(&cancel, 1, &jt9, config.depth, |event| match event {
            MultiKiwiEvent::Status(status) => eprintln!(
                "{} {} Hz: {:?} {:?}",
                status.receiver, status.center_hz, status.phase, status.error
            ),
            MultiKiwiEvent::Session(event) => {
                if let tdigi_core::session::SessionEvent::DecodeInEpoch { record, .. } = *event {
                    if let tdigi_core::session::ReceiveRecord::Digital(decode) = &record {
                        if let Some(suffix) = digital.suffix(decode, &own_grid) {
                            println!("{record:?}{suffix}");
                        }
                    } else {
                        println!("{record:?}");
                    }
                }
            }
            _ => {}
        })?;
        eprintln!("{stats:?}");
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
                |record| match record {
                    tdigi_core::session::ReceiveRecord::Digital(decode) => {
                        if let Some(suffix) = digital.suffix(&decode, &own_grid) {
                            println!("{decode}{suffix}");
                        }
                    }
                    tdigi_core::session::ReceiveRecord::Text(record) => println!(
                        "{} {} {} {} {} Hz {}",
                        record.event.utc,
                        record.mode,
                        record.slice,
                        record.dial_hz,
                        record.event.audio_hz,
                        record.event.text
                    ),
                    tdigi_core::session::ReceiveRecord::Cw(record) => println!(
                        "{} CW {} {} {:.0} Hz {:.1} WPM {:.2} {}",
                        record.event.utc,
                        record.slice,
                        record.dial_hz,
                        record.event.tone_hz,
                        record.event.wpm,
                        record.event.confidence,
                        record.event.text
                    ),
                },
                |diagnostic| eprintln!("warning: {diagnostic}"),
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
                        eprintln!(
                            "warning: dropped {count} overloaded live {kind} events on slice {slice}"
                        );
                    }
                }
            }
            result?
        }
    };
    eprintln!(
        "SWL: decoded {} slots, dropped {}, clipped {} samples",
        stats.slots_decoded, stats.slots_dropped, stats.clipped_samples
    );
    for (slice, dropped) in &stats.slots_dropped_by_slice {
        let failed = stats.slots_failed_by_slice[slice];
        if *dropped > 0 || failed > 0 {
            eprintln!(
                "SWL: slice {slice}: dropped {dropped} queued slots, {failed} decoder failures"
            );
        }
    }
    Ok(())
}

fn main() -> ExitCode {
    match run(Cli::parse()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("tdigi: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tdigi_core::config::parse_config;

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

    fn sample(message: &str) -> Decode {
        tdigi_core::decoder::parse_jt9(
            &format!("120000  23  0.0 1200 ~  {message}\n<DecodeFinished> 0 1 0"),
            time::macros::datetime!(2026-12-04 12:00 UTC),
            "kiwi1-ft8",
            14_074_000,
        )
        .unwrap()
        .pop()
        .unwrap()
    }

    #[test]
    fn first_heard_either_updates_both_keys_across_slices_and_resets() {
        let cli = Cli::try_parse_from(["tdigi", "m1", "live", "--first-heard", "either"]).unwrap();
        let Command::M1 {
            command: M1::Live(live),
        } = cli.command
        else {
            panic!("expected live")
        };
        let session = || DigitalOutput::new(live.common.first_heard, live.common.dx_info);
        let mut output = session();
        let mut first = sample("CQ W1AW fn31ab");
        first.low_confidence = true;
        let mut other = sample("G2XYZ K2ABC FN31");
        other.mode = Mode::Ft4;
        other.slice = "kiwi2-ft4".into();
        assert_eq!(output.suffix(&first, "").as_deref(), Some(""));
        assert_eq!(output.suffix(&other, ""), None);
        assert!(output.suffix(&sample("K2ABC G2XYZ FN31"), "").is_some());
        assert!(output.suffix(&sample("CQ G2XYZ IO91"), "").is_some());
        assert_eq!(output.suffix(&sample("CQ G2XYZ IO91xx"), ""), None);
        assert!(session().suffix(&other, "").is_some());
    }

    #[test]
    fn first_heard_dxcc_resolves_portable_and_exact_calls_without_dx_info() {
        let mut output = DigitalOutput::new(Some(FirstHeard::Dxcc), false);
        for (message, show) in [
            ("CQ <...> FN42", false),
            ("CQ W1AW FN42zy", false),
            ("CQ K0EDL/MM FN42", false),
            ("CQ IT9ABC JM68", false),
            ("W1AW OR4TN/P -12", true),
            ("CQ OR4TN", false),
            ("CQ ON1ABC", true),
            ("CQ W1AW", true),
            ("CQ KG4ABC", false),
            ("CQ KG4ZZ", true),
            ("CQ EA8/W1AW/P", true),
            ("CQ EA8ABC", false),
        ] {
            assert_eq!(
                output.suffix(&sample(message), "").as_deref(),
                show.then_some(""),
                "{message}"
            );
        }
    }

    #[test]
    fn first_heard_grid_requires_a_valid_locator_and_parsed_sender() {
        let mut output = DigitalOutput::new(Some(FirstHeard::Grid), false);
        for message in [
            "CQ <...> FN42",
            "CQ K1ABC FN42zy",
            "K1ABC W1AW RR73",
            "CQ K1ABC",
        ] {
            assert_eq!(output.suffix(&sample(message), ""), None, "{message}");
        }
        assert!(output.suffix(&sample("CQ K0EDL/MM FN42"), "").is_some());
        assert_eq!(output.suffix(&sample("CQ G2XYZ FN42ab"), ""), None);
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
        assert!(replay.common.first_heard.is_none());
        let mut output = DigitalOutput::new(replay.common.first_heard, replay.common.dx_info);
        let suffix = output
            .suffix(&sample("CQ 9V1/K0EDL OJ11"), &replay.common.own_grid)
            .unwrap();
        assert!(suffix.contains("dxcc=Singapore"), "{suffix}");
        assert!(suffix.contains("approx=false"), "{suffix}");
        assert!(suffix.contains("distance_km=0"), "{suffix}");
    }
}
