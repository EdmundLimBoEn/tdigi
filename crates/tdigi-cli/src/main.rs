use clap::{Args, Parser, Subcommand, ValueEnum};
use serde::Deserialize;
use std::{
    path::{Path, PathBuf},
    process::ExitCode,
};
use tdigi_core::{
    Cancel, Cancelled, Result, Session, SessionStats,
    slice::validate_channel,
    source::{
        FileFormat, FileSource, Gain, IqSource, ReceiverProfile, RtlConfig, RtlSource, SourceInfo,
    },
};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

#[derive(Parser)]
#[command(version, about = "TDIGI — receive-only FT8 monitoring")]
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
    format: Option<Format>,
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
    profile: Option<Profile>,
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

#[derive(Clone, Copy, Deserialize, ValueEnum)]
#[serde(rename_all = "snake_case")]
enum Format {
    Cf32le,
    S16le,
}

#[derive(Clone, Copy, Deserialize, ValueEnum)]
#[serde(rename_all = "snake_case")]
#[value(rename_all = "snake_case")]
enum Profile {
    Tuner,
    DirectQ,
    Converter,
}

#[derive(Clone, Copy, ValueEnum)]
#[value(rename_all = "snake_case")]
enum LiveSource {
    RtlTcp,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Config {
    #[serde(rename = "station")]
    _station: Option<Station>,
    #[serde(deserialize_with = "deserialize_swl")]
    swl: bool,
    source: Source,
    slices: Vec<Slice>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Station {
    #[serde(rename = "call")]
    _call: String,
    #[serde(rename = "tz")]
    _tz: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Slice {
    name: String,
    mode: String,
    offset_hz: i64,
    decoder: String,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
enum Source {
    File {
        path: PathBuf,
        format: Format,
        rate: u32,
        freq_hz: i64,
        start_utc: String,
    },
    RtlTcp {
        endpoint: String,
        rate: u32,
        freq_hz: i64,
        receiver_profile: Profile,
        #[serde(default)]
        converter_offset_hz: Option<i64>,
        converter_offset_mhz: Option<f64>,
        #[serde(default)]
        invert: bool,
        #[serde(default)]
        bias_tee: bool,
        #[serde(default)]
        ppm: i32,
        #[serde(default = "auto_gain")]
        gain: String,
    },
}

impl Source {
    fn rtl_config(&self) -> Result<RtlConfig> {
        let Self::RtlTcp {
            endpoint,
            rate,
            freq_hz,
            receiver_profile,
            converter_offset_hz,
            converter_offset_mhz,
            gain,
            invert,
            bias_tee,
            ppm,
        } = self
        else {
            return Err("expected rtl_tcp source".into());
        };
        let converter_offset_hz = match (converter_offset_hz, converter_offset_mhz) {
            (Some(_), Some(_)) => return Err("specify only one converter offset unit".into()),
            (Some(hz), None) => *hz,
            (None, Some(mhz)) => {
                let hz = mhz * 1_000_000.0;
                if !(0.0..=f64::from(u32::MAX)).contains(&hz) || (hz - hz.round()).abs() > 1e-6 {
                    return Err("converter offset MHz must represent a whole Hz in range".into());
                }
                hz.round() as i64
            }
            (None, None) => 0,
        };
        let config = RtlConfig {
            endpoint: endpoint.clone(),
            rate_hz: *rate,
            rf_center_hz: *freq_hz,
            profile: match receiver_profile {
                Profile::Tuner => ReceiverProfile::Tuner,
                Profile::DirectQ => ReceiverProfile::DirectQ,
                Profile::Converter => ReceiverProfile::Converter,
            },
            converter_offset_hz,
            gain: if gain == "auto" {
                Gain::Auto
            } else {
                Gain::Manual(gain.parse()?)
            },
            invert: *invert,
            bias_tee: *bias_tee,
            ppm: *ppm,
            origin_override: None,
        };
        config.validate()?;
        Ok(config)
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

fn auto_gain() -> String {
    "auto".into()
}

fn required<T>(value: Option<T>, flag: &str) -> Result<T> {
    value.ok_or_else(|| format!("missing --{flag}").into())
}

fn deserialize_swl<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<bool, D::Error> {
    struct SwlVisitor;
    impl serde::de::Visitor<'_> for SwlVisitor {
        type Value = bool;
        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("the YAML boolean true")
        }
        fn visit_bool<E: serde::de::Error>(self, value: bool) -> std::result::Result<bool, E> {
            if value {
                Ok(true)
            } else {
                Err(E::custom("SWL must be true"))
            }
        }
    }
    deserializer.deserialize_any(SwlVisitor)
}

fn parse_config(input: &str) -> Result<Config> {
    let mut options = serde_saphyr::Options::default();
    options.strict_booleans = true;
    let config: Config = serde_saphyr::from_str_with_options(input, options)?;
    if matches!(config.source, Source::RtlTcp { .. }) {
        config.source.rtl_config()?;
    }
    Ok(config)
}

fn load_config(path: &Path) -> Result<Config> {
    let mut config = parse_config(&std::fs::read_to_string(path)?)?;
    if let Source::File { path: iq, .. } = &mut config.source {
        *iq = path.parent().unwrap_or(Path::new(".")).join(&*iq);
    }
    Ok(config)
}

impl Common {
    fn flags_present(&self) -> bool {
        self.rate.is_some() || self.center.is_some() || self.offset.is_some()
    }
    fn config(self, source: Source) -> Result<Config> {
        Ok(Config {
            _station: None,
            swl: true,
            source,
            slices: vec![Slice {
                name: "ft8".into(),
                mode: "FT8".into(),
                decoder: "jt9".into(),
                offset_hz: required(self.offset, "offset")?,
            }],
        })
    }
}

fn validate(config: &Config, live: bool) -> Result<()> {
    if !config.swl {
        return Err("SWL must be true".into());
    }
    let [slice] = config.slices.as_slice() else {
        return Err("M1 requires exactly one slice".into());
    };
    if slice.mode != "FT8" || slice.decoder != "jt9" || slice.name.trim().is_empty() {
        return Err("M1 requires a named FT8 USB slice using jt9".into());
    }
    let (rate, center) = match &config.source {
        Source::File { rate, freq_hz, .. } if !live => (*rate, *freq_hz),
        Source::RtlTcp { rate, freq_hz, .. } if live => (*rate, *freq_hz),
        _ => return Err("source type does not match replay/live command".into()),
    };
    validate_channel(rate, slice.offset_hz)?;
    if center <= 0
        || center
            .checked_add(slice.offset_hz)
            .is_none_or(|dial| dial <= 0)
    {
        return Err("invalid RF center or dial frequency".into());
    }
    Ok(())
}

fn open_source(source: Source, offset: i64, cancel: &Cancel) -> Result<Box<dyn IqSource>> {
    Ok(match source {
        Source::File {
            path,
            format,
            rate,
            freq_hz,
            start_utc,
        } => {
            eprintln!(
                "file: gain=n/a receiver_profile=file rate={rate} Hz rf_center={freq_hz} Hz tune=n/a offset={offset:+} Hz ppm=n/a bias_tee=n/a converter_offset=n/a invert=n/a"
            );
            Box::new(FileSource::open(
                &path,
                match format {
                    Format::Cf32le => FileFormat::Cf32le,
                    Format::S16le => FileFormat::S16le,
                },
                SourceInfo {
                    rate_hz: rate,
                    rf_center_hz: freq_hz,
                    start_utc: OffsetDateTime::parse(&start_utc, &Rfc3339)?,
                },
            )?)
        }
        Source::RtlTcp { .. } => {
            let config = source.rtl_config()?;
            eprintln!("{}", receiver_log(&config, offset)?);
            eprintln!(
                "warning: FT8 needs the PC clock synchronized to UTC within ~1 s (enable NTP)"
            );
            Box::new(RtlSource::connect(config, cancel)?)
        }
    })
}

fn run(cli: Cli) -> Result<()> {
    let Command::M1 { command } = cli.command;
    let (config, jt9, live) = match command {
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
                    format: required(args.format, "format")?,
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
                    receiver_profile: required(args.profile, "profile")?,
                    converter_offset_hz: args.converter_offset_hz,
                    converter_offset_mhz: args.converter_offset_mhz,
                    invert: args.invert.unwrap_or(false),
                    bias_tee: args.bias_tee.unwrap_or(false),
                    ppm: args.ppm.unwrap_or(0),
                    gain: args.gain.unwrap_or_else(auto_gain),
                };
                common.config(source)?
            };
            (config, jt9, true)
        }
    };
    validate(&config, live)?;
    let cancel = Cancel::new();
    let interrupt = cancel.clone();
    ctrlc::set_handler(move || interrupt.cancel())?;
    let slice = config.slices.into_iter().next().unwrap();
    let jt9 = jt9.unwrap_or_else(|| PathBuf::from("jt9"));
    let stats = match open_source(config.source, slice.offset_hz, &cancel) {
        Err(error) if error.is::<Cancelled>() => SessionStats::default(),
        Err(error) => return Err(error),
        Ok(source) => Session::new(source, slice.name, slice.offset_hz, &jt9)?
            .run_with_diagnostics(
                &cancel,
                |decode| println!("{decode}"),
                |diagnostic| match diagnostic {
                    tdigi_core::session::Diagnostic::DroppedSlot(utc) => {
                        eprintln!("warning: dropped overloaded live slot {utc}")
                    }
                },
            )?,
    };
    eprintln!(
        "SWL: decoded {} slots, dropped {}, clipped {} samples",
        stats.slots_decoded, stats.slots_dropped, stats.clipped_samples
    );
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
    #[test]
    fn locked_receive_config() {
        let good = include_str!("../../../examples/m1-file.yaml");
        let config = parse_config(good).unwrap();
        validate(&config, false).unwrap();
        assert!(validate(&config, true).is_err());
        for bad in [
            good.replace("swl: true", "swl: false"),
            good.replace("swl: true", r#"swl: "true""#),
            good.replace("swl: true", "swl: yes"),
            good.replace("swl: true", "swl: on"),
            good.replace("swl: true", ""),
            good.replace("swl: true", "swl: true\nptt: true"),
            good.replace("mode: FT8", "mode: FT4"),
        ] {
            assert!(parse_config(&bad).map_or(true, |c| validate(&c, false).is_err()));
        }
    }
    #[test]
    fn live_config_radio_options() {
        let good = include_str!("../../../examples/m1-rtl-tcp.yaml");
        let config = parse_config(good).unwrap().source.rtl_config().unwrap();
        assert_eq!(config.gain, Gain::Auto);
        assert_eq!(config.ppm, 0);
        assert!(!config.bias_tee);
        assert!(!config.invert);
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
        assert_eq!(config.converter_offset_hz, 125_000_000);
        assert_eq!(config.tuner_hz().unwrap(), 139_050_000);
        assert_eq!(config.ppm, 13);
        assert!(config.invert && config.bias_tee);
        assert_eq!(
            receiver_log(&config, 24_000).unwrap(),
            "rtl_tcp: gain=19.7 dB receiver_profile=converter rate=2048000 Hz rf_center=14050000 Hz tune=139050000 Hz offset=+24000 Hz ppm=13 bias_tee=true converter_offset=125000000 Hz invert=true"
        );
        let legacy = converter.replace(
            "converter_offset_mhz: 125",
            "converter_offset_hz: 125000000",
        );
        assert_eq!(
            parse_config(&legacy)
                .unwrap()
                .source
                .rtl_config()
                .unwrap()
                .converter_offset_hz,
            125_000_000
        );
        let decimal =
            converter.replace("converter_offset_mhz: 125", "converter_offset_mhz: 125.25");
        assert_eq!(
            parse_config(&decimal)
                .unwrap()
                .source
                .rtl_config()
                .unwrap()
                .converter_offset_hz,
            125_250_000
        );
        for bad in [
            good.replace("invert: false", "invert: true"),
            good.replace("gain: auto", "gain: auto\n  unknown: 1"),
            converter.replace(
                "converter_offset_mhz: 125",
                "converter_offset_mhz: 125\n  converter_offset_hz: 125000000",
            ),
            converter.replace(
                "converter_offset_mhz: 125",
                "converter_offset_mhz: 125.0000001",
            ),
        ] {
            assert!(parse_config(&bad).is_err(), "{bad}");
        }
        let omitted = good
            .replace("  ppm: 0\n", "")
            .replace("  invert: false\n", "")
            .replace("  bias_tee: false\n", "")
            .replace("  gain: auto\n", "");
        let config = parse_config(&omitted).unwrap().source.rtl_config().unwrap();
        assert_eq!(config.gain, Gain::Auto);
        assert_eq!(config.ppm, 0);
        assert!(!config.bias_tee && !config.invert);
    }
}
