mod receiver_status;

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
    #[arg(long)]
    dx_info: bool,
    /// Show receiver settings and KiwiSDR connection changes on stderr
    #[arg(long)]
    receiver_status: bool,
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

fn dx_suffix(
    message: &str,
    sender: Option<&str>,
    own_grid: &str,
    countries: &CountryFile,
) -> String {
    let parsed = parse_message(message);
    let info = parsed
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
        });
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

fn log_source(mut out: impl Write, source: &Source, offset: i64, hide_details: bool) -> Result<()> {
    let hidden = hide_details.then_some("[redacted]");
    match source {
        Source::File { rate, freq_hz, .. } => {
            let _ = writeln!(
                out,
                "file: gain=n/a receiver_profile=file rate={rate} Hz rf_center={freq_hz} Hz tune=n/a offset={offset:+} Hz ppm=n/a bias_tee=n/a converter_offset=n/a invert=n/a"
            );
        }
        Source::RtlTcp { .. } => {
            let _ = writeln!(out, "{}", receiver_log(&source.rtl_config()?, offset)?);
        }
        Source::Soapy {
            driver,
            serial,
            channel,
            rate,
            freq_hz,
            gain,
        } => {
            let driver = hidden.unwrap_or(driver);
            let serial = hidden.unwrap_or(serial);
            let _ = writeln!(
                out,
                "SoapySDR requested: {driver} serial={serial} RX channel={channel} gain={gain:?} rate={rate} Hz rf_center={freq_hz} Hz offset={offset:+} Hz"
            );
        }
        Source::WebSdr {
            url, rate, freq_hz, ..
        } => {
            let url = hidden.unwrap_or(url);
            let _ = writeln!(
                out,
                "web SDR requested: url={url} rate={rate} Hz rf_center={freq_hz} Hz offset={offset:+} Hz"
            );
        }
        Source::Driver {
            driver,
            rate,
            freq_hz,
            ..
        } => {
            let driver = hidden.unwrap_or(driver);
            let _ = writeln!(out, "Receiver driver {driver} {rate} {freq_hz} {offset}");
        }
        Source::Ic7760 {
            port,
            receiver,
            rate,
            freq_hz,
            ..
        } => {
            let port = hidden.unwrap_or(port);
            let _ = writeln!(out, "IC-7760 receiver {port} {receiver} {rate} {freq_hz}");
        }
    }
    if source.is_live() {
        let _ = writeln!(
            out,
            "warning: FT8/FT4 need the PC clock synchronized to UTC within ~1 s (enable NTP)"
        );
    }
    Ok(())
}

impl M1 {
    fn common(&self) -> &Common {
        match self {
            Self::Replay(args) => &args.common,
            Self::Live(args) => &args.common,
        }
    }
}

fn run(command: M1) -> Result<()> {
    let common = command.common();
    let disabled = common.disable_modes.clone();
    let dx_enabled = common.dx_info;
    let own_grid = common.own_grid.clone();
    let show_receiver = common.receiver_status;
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
    let mut stderr = io::stderr();
    log_source(
        stderr.lock(),
        &config.source,
        config.slices[0].offset_hz,
        show_receiver,
    )?;
    let labels = receiver_status::Labels::new(&config.slices, show_receiver);
    if config.slices.len() > 1 {
        for slice in &config.slices {
            let _ = writeln!(
                stderr,
                "slice: {} {} offset={:+} Hz",
                labels.name(&slice.name),
                slice.mode,
                slice.offset_hz
            );
        }
    }
    if matches!(&config.source, Source::WebSdr { extra_slices, .. } if !extra_slices.is_empty()) {
        use tdigi_core::source::multi_kiwi::{MultiKiwiEvent, MultiKiwiSource};
        let source = MultiKiwiSource::from_config(&config.source, &config.slices)?;
        let stats = source.run(&cancel, 1, &jt9, config.depth, |event| match event {
            MultiKiwiEvent::Status(status) => {
                let _ = receiver_status::kiwi(stderr.lock(), &status, show_receiver);
            }
            MultiKiwiEvent::Session(event) => {
                if let tdigi_core::session::SessionEvent::DecodeInEpoch { record, .. } = *event {
                    if let (Some(countries), tdigi_core::session::ReceiveRecord::Digital(decode)) =
                        (&countries, &record)
                    {
                        println!(
                            "{record:?}{}",
                            dx_suffix(
                                &decode.message,
                                decode.js8.as_ref().and_then(|m| m.sender.as_deref()),
                                &own_grid,
                                countries
                            )
                        );
                    } else {
                        println!("{record:?}");
                    }
                }
            }
            _ => {}
        })?;
        let _ = receiver_status::multi_summary(stderr.lock(), &stats, show_receiver);
        return Ok(());
    }
    let receiver = show_receiver.then(|| receiver_status::Receiver::new(&config.source));
    let stats = match open_source(config.source, &cancel) {
        Err(error) if error.is::<Cancelled>() => SessionStats::default(),
        Err(error) => return Err(error),
        Ok(source) => {
            if let Some(receiver) = receiver {
                let _ = receiver.opened(stderr.lock(), &*source);
            }
            let session =
                Session::new_multi_with_depth(source, &config.slices, &jt9, config.depth)?;
            let progress = session.progress();
            let result = session.run_received(
                &cancel,
                |record| match record {
                    tdigi_core::session::ReceiveRecord::Digital(decode) => {
                        if let Some(countries) = &countries {
                            println!(
                                "{decode}{}",
                                dx_suffix(
                                    &decode.message,
                                    decode.js8.as_ref().and_then(|m| m.sender.as_deref()),
                                    &own_grid,
                                    countries
                                )
                            );
                        } else {
                            println!("{decode}");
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
                |diagnostic| {
                    let _ = writeln!(stderr, "warning: {}", labels.diagnostic(diagnostic));
                },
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
                        let slice = labels.name(&slice);
                        let _ = writeln!(
                            stderr,
                            "warning: dropped {count} overloaded live {kind} events on slice {slice}"
                        );
                    }
                }
            }
            result?
        }
    };
    let _ = writeln!(
        stderr,
        "SWL: decoded {} slots, dropped {}, clipped {} samples",
        stats.slots_decoded, stats.slots_dropped, stats.clipped_samples
    );
    for (slice, dropped) in &stats.slots_dropped_by_slice {
        let failed = stats.slots_failed_by_slice[slice];
        if *dropped > 0 || failed > 0 {
            let slice = labels.name(slice);
            let _ = writeln!(
                stderr,
                "SWL: slice {slice}: dropped {dropped} queued slots, {failed} decoder failures"
            );
        }
    }
    Ok(())
}

fn main() -> ExitCode {
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        // Clap can echo the offending value, even if it appeared before the flag.
        Err(error)
            if error.use_stderr()
                && std::env::args_os().skip(1).any(|arg| {
                    arg == "--receiver-status"
                        || arg.as_encoded_bytes().starts_with(b"--receiver-status=")
                }) =>
        {
            let _ = writeln!(
                io::stderr().lock(),
                "tdigi: Invalid arguments. Use --help to check the options."
            );
            return ExitCode::from(2);
        }
        Err(error) => error.exit(),
    };
    let Command::M1 { command } = cli.command;
    let show_receiver = command.common().receiver_status;
    match run(command) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            let _ = receiver_status::error(io::stderr().lock(), &error, show_receiver);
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
        let suffix = dx_suffix("CQ 9V1/K0EDL OJ11", None, "OJ11", &countries);
        assert!(suffix.contains("dxcc=Singapore"), "{suffix}");
        assert!(suffix.contains("approx=false"), "{suffix}");
        assert!(suffix.contains("distance_km=0"), "{suffix}");
    }
}
