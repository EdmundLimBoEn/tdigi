use clap::{Args, Parser, Subcommand, ValueEnum};
use std::{path::PathBuf, process::ExitCode};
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
    /// Skip a mode for this session. Repeat as needed. Use js8call for all speeds or olivia for both profiles
    #[arg(long = "disable-mode", value_enum, value_name = "MODE")]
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
#[value(rename_all = "lower")]
enum ModeArg {
    Ft8,
    Ft4,
    Js8Call,
    Js8Fast,
    Js8Turbo,
    Js8Slow,
    Olivia,
    Olivia16,
    Rtty,
    Cw,
    Psk31,
}

fn filter_modes(config: &mut Config, disabled: &[ModeArg]) -> Result<()> {
    let filter = tdigi_core::settings::DecodeSettings {
        hidden_modes: disabled.iter().copied().map(Mode::from).collect(),
        ..Default::default()
    };
    let visible = |slice: &Slice| filter.visible(slice.mode);
    config.slices.retain(visible);
    if config.slices.is_empty() {
        return Err("No enabled decoder slices remain".into());
    }
    if let Source::WebSdr { extra_slices, .. } = &mut config.source {
        extra_slices.retain_mut(|extra| {
            extra.slices.retain(visible);
            !extra.slices.is_empty()
        });
    }
    Ok(())
}

impl From<ModeArg> for Mode {
    fn from(value: ModeArg) -> Self {
        match value {
            ModeArg::Ft8 => Self::Ft8,
            ModeArg::Ft4 => Self::Ft4,
            ModeArg::Js8Call => Self::Js8,
            ModeArg::Js8Fast => Self::Js8Fast,
            ModeArg::Js8Turbo => Self::Js8Turbo,
            ModeArg::Js8Slow => Self::Js8Slow,
            ModeArg::Olivia => Self::Olivia,
            ModeArg::Olivia16 => Self::Olivia16,
            ModeArg::Rtty => Self::Rtty,
            ModeArg::Cw => Self::Cw,
            ModeArg::Psk31 => Self::Psk31,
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
    let (disabled, dx_enabled, own_grid) = match &command {
        M1::Replay(args) => (
            &args.common.disable_modes,
            args.common.dx_info,
            args.common.own_grid.clone(),
        ),
        M1::Live(args) => (
            &args.common.disable_modes,
            args.common.dx_info,
            args.common.own_grid.clone(),
        ),
    };
    let disabled = disabled.clone();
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
    filter_modes(&mut config, &disabled)?;
    validate(&config, live)?;
    let countries = dx_enabled.then(CountryFile::bundled);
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
mod disable_mode_tests {
    use super::*;
    use tdigi_core::config::parse_config;

    #[test]
    fn disable_mode_filters_explicit_slices_on_every_kiwi() {
        use Mode::{Cw, Js8, Js8Fast, Js8Slow, Js8Turbo, Olivia, Olivia16, Rtty};

        let config = parse_config(
            r#"version: 1
swl: true
source:
  type: web_sdr
  url: "ws://first.example:8073"
  rate: 12000
  freq_hz: 14078000
  opted_in: true
  extra_slices:
    - url: "ws://second.example:8073"
      center_hz: 7078000
      slices:
        - {name: fast, mode: JS8Fast, decoder: js8call, offset_hz: 0}
        - {name: slow, mode: JS8Slow, decoder: js8call, offset_hz: 0}
        - {name: eight, mode: OLIVIA, decoder: olivia, offset_hz: 500}
        - {name: sixteen, mode: OLIVIA16, decoder: olivia, offset_hz: 500}
        - {name: rtty, mode: RTTY, decoder: rtty, offset_hz: 1000}
    - url: "ws://third.example:8073"
      center_hz: 10130000
      slices: [{name: fast, mode: JS8Fast, decoder: js8call, offset_hz: 0}]
receive_plan:
  kind: explicit
  slices:
    - {name: normal, mode: JS8Call, decoder: js8call, offset_hz: 0}
    - {name: fast, mode: JS8Fast, decoder: js8call, offset_hz: 0}
    - {name: turbo, mode: JS8Turbo, decoder: js8call, offset_hz: 0}
    - {name: slow, mode: JS8Slow, decoder: js8call, offset_hz: 0}
    - {name: eight, mode: OLIVIA, decoder: olivia, offset_hz: 500}
    - {name: sixteen, mode: OLIVIA16, decoder: olivia, offset_hz: 500}
    - {name: cw, mode: CW, decoder: cw, offset_hz: 1000}
"#,
        )
        .unwrap();
        let filtered = |names: &[&str]| -> Result<Config> {
            let flags = names.iter().flat_map(|&name| ["--disable-mode", name]);
            let cli =
                Cli::try_parse_from(["tdigi", "m1", "live"].into_iter().chain(flags)).unwrap();
            let Command::M1 {
                command: M1::Live(live),
            } = cli.command
            else {
                panic!("expected live")
            };
            let mut plan = config.clone();
            filter_modes(&mut plan, &live.common.disable_modes)?;
            validate(&plan, true)?;
            Ok(plan)
        };
        let modes = |slices: &[Slice]| slices.iter().map(|s| s.mode).collect::<Vec<_>>();
        let check = |names: &[&str], primary: &[Mode], extras: &[&[Mode]]| {
            let plan = filtered(names).unwrap();
            assert_eq!(modes(&plan.slices), primary, "{names:?}");
            let Source::WebSdr { extra_slices, .. } = plan.source else {
                panic!("expected KiwiSDR")
            };
            assert_eq!(extra_slices.len(), extras.len(), "{names:?}");
            assert_eq!(extra_slices[0].center_hz, 7_078_000);
            for (extra, &expected) in extra_slices.iter().zip(extras) {
                assert_eq!(modes(&extra.slices), expected, "{names:?}");
            }
        };
        check(
            &["js8fast", "olivia16"],
            &[Js8, Js8Turbo, Js8Slow, Olivia, Cw],
            &[&[Js8Slow, Olivia, Rtty]],
        );
        check(
            &["js8turbo"],
            &[Js8, Js8Fast, Js8Slow, Olivia, Olivia16, Cw],
            &[&[Js8Fast, Js8Slow, Olivia, Olivia16, Rtty], &[Js8Fast]],
        );
        check(
            &["js8slow", "olivia"],
            &[Js8, Js8Fast, Js8Turbo, Cw],
            &[&[Js8Fast, Rtty], &[Js8Fast]],
        );
        check(
            &["js8call"],
            &[Olivia, Olivia16, Cw],
            &[&[Olivia, Olivia16, Rtty]],
        );
        assert_eq!(
            filtered(&["js8call", "olivia", "cw"])
                .unwrap_err()
                .to_string(),
            "No enabled decoder slices remain"
        );
    }

    #[test]
    fn disable_mode_rejects_empty_replay_before_opening_iq() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.yaml");
        let yaml = r#"version: 1
swl: true
source:
  type: file
  path: missing.cf32
  format: cf32le
  rate: 12000
  freq_hz: 14078000
  start_utc: "2026-12-04T12:00:00Z"
decode: {hidden_modes: [CW]}
receive_plan:
  kind: explicit
  slices:
    - {name: turbo, mode: JS8Turbo, decoder: js8call, offset_hz: 0}
    - {name: sixteen, mode: OLIVIA16, decoder: olivia, offset_hz: 0}
    - {name: cw, mode: CW, decoder: cw, offset_hz: 0}
"#;
        std::fs::write(&path, yaml).unwrap();
        let cli = Cli::try_parse_from([
            "tdigi",
            "m1",
            "replay",
            "--config",
            path.to_str().unwrap(),
            "--disable-mode=js8turbo",
            "--disable-mode=olivia16",
        ])
        .unwrap();
        assert_eq!(
            run(cli).unwrap_err().to_string(),
            "No enabled decoder slices remain"
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), yaml);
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
        assert_eq!(Mode::from(replay.common.disable_modes[0]), Mode::Js8);
        assert!(replay.common.dx_info);
        let countries = CountryFile::bundled();
        let suffix = dx_suffix("CQ 9V1/K0EDL OJ11", None, "OJ11", &countries);
        assert!(suffix.contains("dxcc=Singapore"), "{suffix}");
        assert!(suffix.contains("approx=false"), "{suffix}");
        assert!(suffix.contains("distance_km=0"), "{suffix}");
    }
}
