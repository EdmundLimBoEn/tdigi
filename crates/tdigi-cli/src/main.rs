#![deny(clippy::print_stdout, clippy::print_stderr)]

mod output;
mod qrz;

mod tci;
mod wsjtx;
use clap::{Args, Parser, Subcommand, ValueEnum};
use output::{Console, DecodeOutput, diagnostic};
use std::{
    collections::HashSet,
    io::Write,
    path::{Path, PathBuf},
    process::ExitCode,
};
use tdigi_core::{
    Cancel, Cancelled, Decode, Result, Session, SessionStats,
    config::{
        Config, Format, Profile, Slice, Source, load_config_for_session,
        load_config_with_mode_overrides_cancellable, open_source, validate,
    },
    decoder::{Mode, Provenance},
    dx_info,
    dxcc::CountryFile,
    reporter::ParsedMessage,
    session::ReceiveRecord,
    settings::Settings,
    source::{Gain, IqSource, ReceiverProfile, RtlConfig},
};

mod awards;
mod band;
mod jsonl;
mod listen_wav;
mod lookup_awards;
mod plan;
mod receiver_status;
mod replay_wav;
mod scope;
mod slice_status;
mod spectrum;
mod spectrum_summary;
mod spots;
use spectrum_summary::SpectrumSummary;
mod text_lines;
mod waterfall;

#[derive(Parser)]
#[command(
    version,
    about = "TDIGI — FT8/FT4/CW monitoring and manual TCI and OpenHPSDR transmission"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

mod psk_reporter;
mod radio;

#[derive(Subcommand)]
enum Probe {
    /// Receive Main I/Q from the RF deck for five seconds
    #[command(name = "ic7760-iq")]
    Ic7760Iq,
}

#[derive(Subcommand)]
enum Command {
    /// Stream IC-7760 display rows over controller USB CI-V until Ctrl-C.
    Scope(scope::Args),
    /// Inspect receiver hardware without transmitting
    #[command(subcommand)]
    Probe(Probe),
    /// Manage QRZ Logbook uploads.
    Qrz {
        #[command(subcommand)]
        command: qrz::Command,
    },
    /// Append a completed LoggedQso JSON contact to a local ADIF log.
    LogQso {
        #[arg(long)]
        settings: PathBuf,
        contact: PathBuf,
        logbook: PathBuf,
    },
    /// Stream read-only DX cluster spots using the desktop station profile
    Spots(spots::Spots),
    /// Report the native SoapySDR runtime, plugins and receivers.
    #[cfg(feature = "soapy")]
    #[command(long_flag = "soapy-diagnostics")]
    SoapyDiagnostics,
    /// List CPAL capture device IDs and names.
    AudioInputs {
        /// List audio input IDs and names as JSON, then exit
        #[arg(long, conflicts_with = "info")]
        json: bool,
        /// Show the default sample rate and channel count for one input as JSON, then exit
        #[arg(long, value_name = "ID")]
        info: Option<String>,
    },
    /// Send one scheduled FT8 or FT4 message using a trusted OpenHPSDR station profile
    OpenhpsdrTx {
        #[arg(long)]
        settings: PathBuf,
        #[arg(long)]
        message: String,
        #[arg(long)]
        jt9: PathBuf,
        #[arg(long)]
        ft4: bool,
        /// Confirm operating privileges and arm this transmission once
        #[arg(long)]
        arm: bool,
    },
    /// Read TCI state or change VFO A and modulation.
    TciCat(tci::Cat),
    /// Send one scheduled FT8 or FT4 message with an enabled TCI profile.
    TciSend(tci::Send),
    /// Listen for SmartSDR LAN broadcasts for five seconds
    SmartsdrDiscover,
    M1 {
        #[command(subcommand)]
        command: M1,
    },
    /// List receive drivers and inspect local SoapySDR receivers
    #[command(subcommand)]
    Radio(radio::Command),
}

#[derive(Subcommand)]
enum M1 {
    /// Check DXCC worked and confirmed status in a saved award store
    LookupAwards(lookup_awards::LookupAwards),
    #[command(
        after_help = "For IQ file replay with --config, --offset sets the first enabled slice's dial offset in Hz for this run only."
    )]
    Replay(Box<Replay>),
    /// Decode a recorded mono WAV (FT8, FT4 or SSTV)
    ReplayWav(Box<replay_wav::ReplayWav>),
    Live(Box<Live>),
    /// List working frequencies for the saved IARU region without starting a receiver
    WorkingFrequencies {
        #[arg(long, value_name = "PROFILE")]
        config: PathBuf,
    },
    /// Run jt9 --help without opening a receiver or reading IQ
    CheckJt9 {
        #[arg(long, value_name = "PATH", default_value = "jt9")]
        jt9: PathBuf,
    },
    /// Check the JS8 WAV decoder and text helper without reading IQ or opening a receiver
    CheckJs8,
    /// Save a full-band IQ waterfall as a grayscale PGM, oldest row first
    Waterfall(waterfall::Waterfall),
    /// Export peak levels for each spectrum bin in an IQ recording as CSV
    Spectrum(spectrum::Options),
    /// Demodulate an IQ file to a 48 kHz mono float WAV
    ListenWav(Box<listen_wav::Options>),
}

#[derive(Args)]
struct DecoderOptions {
    /// Save received SSTV PNGs here (default: recording folder or TDIGI Sessions/SSTV)
    #[arg(long, value_name = "DIR")]
    sstv_dir: Option<PathBuf>,
    /// Override SSTV VIS detection, including for headerless audio
    #[arg(long, value_parser=["robot36","scotties1","martinm1","pd120"],ignore_case=true)]
    sstv_mode: Option<String>,
    /// Save decodes and receive audio under DIR (default: Downloads/TDIGI Sessions)
    #[arg(long, value_name = "DIR", num_args = 0..=1)]
    record: Option<Option<PathBuf>>,
    /// Include raw IQ (allow about 16 MB/s at 2.048 Msps)
    #[arg(long, requires = "record")]
    record_iq: bool,
    /// Seed the FT8/FT4 hash table with a known station. Repeat for more calls.
    #[arg(long, value_name = "CALL")]
    dx_call: Vec<String>,
    #[command(flatten)]
    wsjtx: wsjtx::Options,
    /// Append the slice name, dial frequency and signal frequency to digital decodes
    #[arg(long)]
    slice_info: bool,
    /// Write one JSON object per digital decode, CW character or text fragment to stdout
    #[arg(long)]
    jsonl: bool,
    /// Show only digital decodes from a new grid or DXCC entity this session
    #[arg(long, value_enum)]
    first_heard: Option<FirstHeard>,
    /// Show only CQ calls for FT8, FT4 and JS8Call
    #[arg(long)]
    cq_only: bool,
    /// Append confidence, provenance and JS8 frame details to digital records
    #[arg(long)]
    decode_info: bool,
    /// Show receiver settings and KiwiSDR connection changes on stderr
    #[arg(long)]
    receiver_status: bool,
    /// Report each receiver's strongest IQ bin on stderr at exit. Audio-only inputs have no IQ spectrum.
    #[arg(long)]
    spectrum_summary: bool,
    /// Show slice state changes on stderr
    #[arg(long)]
    slice_status: bool,
    /// Skip a mode for this session. Repeat as needed. Use js8call for all speeds or olivia for both profiles
    #[arg(long = "disable-mode", value_enum, value_name = "MODE")]
    disable_modes: Vec<ModeArg>,
    #[arg(
        long,
        help = "Append DX fields to digital decodes using bundled or local Big CTY data"
    )]
    dx_info: bool,
    #[arg(
        long,
        value_name = "FILE",
        requires_all = ["cty_csv", "dx_info"],
        help = "Use a local Big CTY DAT file with --cty-csv and --dx-info"
    )]
    cty_dat: Option<PathBuf>,
    #[arg(
        long,
        value_name = "FILE",
        requires_all = ["cty_dat", "dx_info"],
        help = "Use the matching Big CTY CSV file with --cty-dat and --dx-info"
    )]
    cty_csv: Option<PathBuf>,
    /// Maidenhead locator for distance and bearing with --dx-info
    #[arg(long, default_value = "")]
    own_grid: String,
    /// Append DXCC and 6 m/2 m VUCC status from a local ADIF log to digital decodes
    #[arg(long, value_name = "FILE")]
    awards_adif: Option<PathBuf>,
    /// Path to the jt9 decoder (defaults to jt9 on PATH)
    #[arg(long)]
    jt9: Option<PathBuf>,
    /// Set FT8/FT4 decode depth for this run only (fast, normal, or deep).
    #[arg(long, value_parser = parse_depth)]
    depth: Option<tdigi_core::decoder::Depth>,
}

impl DecoderOptions {
    fn jt9(&self) -> &Path {
        self.jt9.as_deref().unwrap_or_else(|| Path::new("jt9"))
    }
}

#[derive(Args)]
struct Common {
    #[command(flatten)]
    decoder: DecoderOptions,
    /// Include a hidden decoder family from the profile for this session. Repeat as needed
    #[arg(
        long = "enable-mode",
        value_enum,
        value_name = "MODE",
        requires = "config"
    )]
    enable_modes: Vec<ModeArg>,
    #[arg(long)]
    config: Option<PathBuf>,
    /// Print the validated receive plan and exit without opening the source
    #[arg(long)]
    show_plan: bool,
    #[arg(long)]
    rate: Option<u32>,
    #[arg(long)]
    center: Option<i64>,
    #[arg(long, allow_negative_numbers = true)]
    offset: Option<i64>,
    /// Decode one mode at --offset (default ft8). Use js8 or js8call for normal speed
    #[arg(
        long,
        value_enum,
        ignore_case = true,
        requires = "offset",
        conflicts_with = "config"
    )]
    mode: Option<DirectMode>,
}

#[derive(Args)]
struct Replay {
    /// Group CW, RTTY, PSK31 and Olivia text into lines per slice
    #[arg(long)]
    text_lines: bool,
    #[command(flatten)]
    common: Common,
    #[arg(long)]
    iq: Option<PathBuf>,
    #[arg(long, value_enum)]
    format: Option<FormatArg>,
    #[arg(long)]
    start_utc: Option<String>,
}

fn parse_civ(text: &str) -> std::result::Result<u8, String> {
    if text.len() != 2 || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("Use two hexadecimal digits.".into());
    }
    u8::from_str_radix(text, 16).map_err(|e| e.to_string())
}

#[derive(Args)]
struct Live {
    #[command(flatten)]
    common: Common,
    /// List playback device IDs and names as JSON
    #[arg(long, exclusive = true)]
    list_audio_outputs: bool,
    /// Show the preferred format as JSON for a playback device ID or default
    #[arg(long, exclusive = true, value_name = "ID")]
    audio_output_info: Option<String>,
    #[arg(
        long,
        requires = "config",
        num_args = 2,
        value_names = ["CALL", "GRID"],
        action = clap::ArgAction::Set,
        help = "PSK Reporter will publicly share the receiving site's call, locator and received stations for this run. Match the saved CALL and GRID. For KiwiSDR use the receiver's locator."
    )]
    psk_reporter: Option<Vec<String>>,
    #[arg(long, value_enum)]
    source: Option<LiveSource>,
    /// Zero-based TCI receiver (default 0).
    #[arg(long)]
    tci_receiver: Option<u32>,
    #[arg(long,value_parser=["iq","audio"])]
    tci_stream: Option<String>,
    #[arg(
        long,
        help = "CPAL input ID from tdigi audio-inputs (default: system input)"
    )]
    device: Option<String>,
    #[arg(long,value_parser=["mono","left","right","mix","iq"])]
    channel: Option<String>,
    #[arg(long)]
    iq_swap: bool,
    #[arg(
        long,
        value_name = "IP:PORT",
        help = "Follow the rigctld dial and sideband"
    )]
    rigctld: Option<std::net::SocketAddr>,
    /// Native CAT preset: xiegu-g90 (untested on hardware, DE-19 auto-detect), ic705, ic7300, ic7610, ic9700, ic905, ftdx10, ftdx101, ft710, ts890s, ts990s, k4, kx3
    #[arg(long, conflicts_with_all = ["rigctld", "flrig"])]
    radio: Option<tdigi_core::radio::native::Model>,
    /// Serial port for native CAT. Disable RTS/DTR keying before connecting
    #[arg(long, requires = "radio")]
    cat_port: Option<String>,
    #[arg(long, requires = "radio")]
    baud: Option<u32>,
    /// Two hexadecimal digits overriding the CI-V preset address
    #[arg(long,requires="radio",value_parser=parse_civ)]
    civ_address: Option<u8>,
    #[arg(
        long,
        value_name = "IP:PORT",
        num_args = 0..=1,
        default_missing_value = tdigi_core::radio::flrig::DEFAULT_ADDRESS,
        conflicts_with = "rigctld",
        help = "Follow the flrig dial and sideband (default 127.0.0.1:12345)"
    )]
    flrig: Option<std::net::SocketAddr>,
    #[arg(long)]
    endpoint: Option<String>,
    /// OpenHPSDR protocol (1 for Hermes-Lite 2, 2 for ANAN-G2)
    #[arg(long,value_parser=clap::value_parser!(u8).range(1..=2))]
    protocol: Option<u8>,
    /// OpenHPSDR input attenuation in dB (0 to 31)
    #[arg(long,value_parser=clap::value_parser!(u8).range(0..=31))]
    attenuation_db: Option<u8>,
    /// SmartSDR slice index (default 0)
    #[arg(long)]
    flex_slice: Option<u8>,
    /// SmartSDR DAX channel (default 1)
    #[arg(long)]
    dax_channel: Option<u8>,
    /// Receive DAX audio instead of panadapter IQ
    #[arg(long)]
    dax_audio: bool,
    /// Set the SmartSDR slice mode when opening DAX audio
    #[arg(long, value_parser=["DIGU","USB"], requires="dax_audio")]
    flex_mode: Option<String>,
    /// Bind to a SmartSDR GUI client ID
    #[arg(long)]
    flex_client_id: Option<String>,
    /// List local serial port names without opening them, then exit
    #[arg(long, exclusive = true)]
    list_serial_ports: bool,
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
    /// List the default receive bands and dial frequencies without opening a receiver.
    #[arg(long, exclusive = true)]
    list_bands: bool,
    /// Tune this session to a band in meters. For direct rtl_tcp, --band sets the center and dials and defaults --rate to 2,048,000 samples/s.
    #[arg(long, value_name = "METERS", value_parser = band::preset, conflicts_with_all = ["center", "offset", "mode"])]
    band: Option<tdigi_core::bands::BandPreset>,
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
    /// IC-7760 RF deck USB 3 Main I/Q, following the dial (receive only)
    #[value(name = "ic7760-iq")]
    Ic7760Iq,
    RtlTcp,
    UsbAudio,
    Openhpsdr,
    Tci,
    Smartsdr,
}

#[derive(Clone, Copy, ValueEnum)]
#[value(rename_all = "lower")]
enum DirectMode {
    Ft8,
    Ft4,
    Cw,
    Rtty,
    Sstv,
    Psk31,
    Olivia,
    Olivia16,
    #[value(alias = "js8")]
    Js8Call,
    Js8Fast,
    Js8Turbo,
    Js8Slow,
}

impl DirectMode {
    fn slice(self, offset_hz: i64) -> Slice {
        let (name, mode) = match self {
            Self::Ft8 => ("ft8", Mode::Ft8),
            Self::Ft4 => ("ft4", Mode::Ft4),
            Self::Cw => ("cw", Mode::Cw),
            Self::Rtty => ("rtty", Mode::Rtty),
            Self::Sstv => ("sstv", Mode::Sstv),
            Self::Psk31 => ("psk31", Mode::Psk31),
            Self::Olivia => ("olivia", Mode::Olivia),
            Self::Olivia16 => ("olivia16", Mode::Olivia16),
            Self::Js8Call => ("js8call", Mode::Js8),
            Self::Js8Fast => ("js8fast", Mode::Js8Fast),
            Self::Js8Turbo => ("js8turbo", Mode::Js8Turbo),
            Self::Js8Slow => ("js8slow", Mode::Js8Slow),
        };
        Slice {
            name: name.into(),
            mode,
            decoder: mode.decoder_name().into(),
            offset_hz,
        }
    }
}

#[derive(Clone, Copy, ValueEnum)]
#[value(rename_all = "lower")]
enum ModeArg {
    Ft8,
    Ft4,
    Js8call,
    Js8Fast,
    Js8Turbo,
    Js8Slow,
    Olivia,
    Olivia16,
    Rtty,
    Sstv,
    Cw,
    Psk31,
}

impl ModeArg {
    fn matches(self, mode: Mode) -> bool {
        tdigi_core::settings::DecodeSettings::hides(self.into(), mode)
    }
}

impl From<ModeArg> for Mode {
    fn from(value: ModeArg) -> Self {
        match value {
            ModeArg::Ft8 => Self::Ft8,
            ModeArg::Ft4 => Self::Ft4,
            ModeArg::Js8call => Self::Js8,
            ModeArg::Js8Fast => Self::Js8Fast,
            ModeArg::Js8Turbo => Self::Js8Turbo,
            ModeArg::Js8Slow => Self::Js8Slow,
            ModeArg::Olivia => Self::Olivia,
            ModeArg::Olivia16 => Self::Olivia16,
            ModeArg::Rtty => Self::Rtty,
            ModeArg::Sstv => Self::Sstv,
            ModeArg::Cw => Self::Cw,
            ModeArg::Psk31 => Self::Psk31,
        }
    }
}

fn dx_field(value: &str) -> String {
    value.replace(
        |c: char| {
            // Bidirectional formatting controls can reorder the following fields.
            c.is_whitespace()
                || c.is_control()
                || matches!(
                    c,
                    '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'
                )
        },
        "_",
    )
}

#[derive(Clone, Copy, ValueEnum)]
enum FirstHeard {
    Grid,
    Dxcc,
    Either,
}

#[derive(Default)]
struct DigitalFilter {
    cq_only: bool,
    first_heard: Option<FirstHeard>,
    grids: HashSet<String>,
    entities: HashSet<String>,
}

impl DigitalFilter {
    fn needs_countries(&self) -> bool {
        matches!(
            self.first_heard,
            Some(FirstHeard::Dxcc | FirstHeard::Either)
        )
    }

    fn accepts(&mut self, decode: &Decode, countries: Option<&CountryFile>) -> bool {
        if self.cq_only && !is_cq(&decode.message, decode.js8.as_ref().map(|meta| meta.cq)) {
            return false;
        }
        let Some(filter) = self.first_heard else {
            return true;
        };
        let Some(parsed) = ParsedMessage::from_decode(decode) else {
            return false;
        };
        // Either must remember both locations, even when the first one is new.
        let new_grid = !matches!(filter, FirstHeard::Dxcc)
            && parsed
                .grid
                .as_ref()
                .and_then(|grid| grid.get(..4))
                .is_some_and(|square| self.grids.insert(square.to_owned()));
        let new_entity = self.needs_countries()
            && countries
                .and_then(|table| table.lookup(&parsed.sender))
                .is_some_and(|entity| self.entities.insert(entity.prefix));
        new_grid || new_entity
    }
}

fn is_cq(message: &str, js8_cq: Option<bool>) -> bool {
    if let Some(cq) = js8_cq {
        return cq;
    }
    message.strip_prefix("CQ").is_some_and(|rest| {
        // JavaScript's \s in feed.js includes BOM and excludes NEXT LINE.
        match rest.chars().next() {
            None | Some('\u{feff}') => true,
            Some('\u{85}') => false,
            Some(c) => c.is_whitespace(),
        }
    })
}

fn append_slice_info(fields: &mut String, decode: &Decode) {
    use std::fmt::Write;

    fields.push_str(" slice=");
    for byte in decode.slice.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            fields.push(char::from(byte));
        } else {
            write!(fields, "%{byte:02X}").unwrap();
        }
    }
    write!(fields, " dial_hz={} rf_hz=", decode.dial_hz).unwrap();
    if let Some(rf_hz) = decode.dial_hz.checked_add(decode.rf_offset_hz()) {
        write!(fields, "{rf_hz}").unwrap();
    }
}

fn decode_suffix(decode: &Decode) -> String {
    let provenance = match decode.provenance {
        Provenance::Live => "live",
        Provenance::Replay => "replay",
    };
    let info = format!(
        " low_confidence={} provenance={provenance}",
        decode.low_confidence
    );
    let Some((speed, _)) = decode.mode.js8_speed() else {
        return info;
    };
    let profile = decode.mode.profile().unwrap_or("unknown");
    let (status, frames) = match &decode.js8 {
        Some(meta) => (
            if meta.complete { "complete" } else { "partial" },
            meta.frames.len().to_string(),
        ),
        None => ("unknown", "unknown".into()),
    };
    format!(
        "{info} js8_speed={speed} js8_profile={profile} js8_status={status} js8_frames={frames}"
    )
}

fn lookup_dx(
    decode: &Decode,
    own_grid: &str,
    countries: &CountryFile,
) -> (Option<ParsedMessage>, Option<dx_info::DxInfo>) {
    let parsed = ParsedMessage::from_decode(decode);
    let info = parsed
        .as_ref()
        .and_then(|p| dx_info::for_call(countries, &p.sender, p.grid.as_deref(), own_grid));
    (parsed, info)
}

fn dx_suffix(decode: &Decode, own_grid: &str, countries: &CountryFile) -> String {
    let (parsed, info) = lookup_dx(decode, own_grid, countries);
    match info {
        Some(info) => format!(
            " call={} dxcc={} prefix={} distance_km={} bearing_deg={} approx={}",
            info.call,
            dx_field(&info.entity),
            dx_field(&info.prefix),
            info.distance_km.map(|n| n.to_string()).unwrap_or_default(),
            info.bearing_deg.map(|n| n.to_string()).unwrap_or_default(),
            info.approximate
        ),
        None => format!(
            " call={} dxcc= prefix= distance_km= bearing_deg= approx=false",
            parsed.map(|p| p.sender).unwrap_or_default()
        ),
    }
}

#[derive(Default)]
struct RecordFormat {
    jsonl: bool,
    decode_info: bool,
    slice_info: bool,
    dx_enabled: bool,
    own_grid: String,
    countries: Option<CountryFile>,
    awards: Option<awards::Awards>,
}

impl RecordFormat {
    fn render(
        &self,
        record: &ReceiveRecord,
        rf_epoch: Option<u64>,
        multi_kiwi: bool,
    ) -> std::io::Result<String> {
        let digital = match record {
            ReceiveRecord::Digital(decode) => Some(decode),
            _ => None,
        };
        let station = digital.zip(self.countries.as_ref());
        let awards = station
            .zip(self.awards.as_ref())
            .map(|((decode, countries), index)| index.status(countries, decode));
        let dx = station.filter(|_| self.dx_enabled);
        if self.jsonl {
            let info =
                dx.and_then(|(decode, countries)| lookup_dx(decode, &self.own_grid, countries).1);
            return jsonl::encode(record, rf_epoch, info.as_ref(), awards, self.decode_info);
        }
        let mut text = if multi_kiwi {
            format!("{record:?}")
        } else {
            text_lines::Line(record).to_string()
        };
        if let Some(decode) = digital {
            if self.decode_info {
                text.push_str(&decode_suffix(decode));
            }
            if let Some((_, countries)) = dx {
                text.push_str(&dx_suffix(decode, &self.own_grid, countries));
            }
            if let Some(status) = awards {
                text.push_str(&status.to_string());
            }
            if self.slice_info {
                append_slice_info(&mut text, decode);
            }
        }
        Ok(text)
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

fn parse_depth(value: &str) -> Result<tdigi_core::decoder::Depth> {
    use tdigi_core::decoder::Depth;
    match value {
        "fast" => Ok(Depth::Fast),
        "normal" => Ok(Depth::Normal),
        "deep" => Ok(Depth::Deep),
        _ => Err("expected fast, normal, or deep".into()),
    }
}

fn kiwi_status_log(status: &tdigi_core::source::multi_kiwi::KiwiSliceStatus) -> String {
    format!(
        "kiwi{} {} Hz: {:?} {:?}",
        status.id + 1,
        status.center_hz,
        status.phase,
        status.error
    )
}

fn required<T>(value: Option<T>, flag: &str) -> Result<T> {
    value.ok_or_else(|| format!("missing --{flag}").into())
}

impl M1 {
    fn decoder_options(&self) -> Option<&DecoderOptions> {
        match self {
            Self::Replay(args) => Some(&args.common.decoder),
            Self::Live(args) => Some(&args.common.decoder),
            Self::ReplayWav(args) => Some(&args.decoder),
            _ => None,
        }
    }
}

impl Common {
    fn load_profile(
        &self,
        path: &Path,
        band: Option<tdigi_core::bands::BandPreset>,
        cancel: &Cancel,
        spotting: Option<&[String]>,
    ) -> Result<(Config, Option<tdigi_core::reporter::Receiver>)> {
        if self.enable_modes.iter().any(|include| {
            self.decoder.disable_modes.iter().any(|exclude| {
                include.matches((*exclude).into()) || exclude.matches((*include).into())
            })
        }) {
            return Err("--enable-mode and --disable-mode cannot name the same family".into());
        }
        let visibility = |mode| {
            if self.enable_modes.iter().any(|family| family.matches(mode)) {
                Some(true)
            } else if self
                .decoder
                .disable_modes
                .iter()
                .any(|family| family.matches(mode))
            {
                Some(false)
            } else {
                None
            }
        };
        if let Some(values) = spotting {
            let [call, grid] = values else {
                return Err("--psk-reporter requires CALL and GRID".into());
            };
            return Settings::load_for_spotting(path, call, grid, band, cancel, visibility)
                .map(|(config, receiver)| (config, Some(receiver)));
        }
        match band {
            Some(preset) => Settings::load_band_session(path, preset, cancel, visibility),
            None if self.enable_modes.is_empty() => {
                load_config_for_session(path, cancel, |mode| self.enabled(mode))
            }
            None => load_config_with_mode_overrides_cancellable(path, cancel, visibility),
        }
        .map(|config| (config, None))
        .map_err(|error| {
            // YAML and filesystem errors can quote private fields or paths.
            if self.show_plan
                && !error.is::<tdigi_core::config::NoEnabledSlices>()
                && !error.is::<Cancelled>()
            {
                "Could not read or validate the receive profile. Check --config.".into()
            } else {
                error
            }
        })
    }

    fn source_flags_present(&self) -> bool {
        self.rate.is_some() || self.center.is_some()
    }
    fn enabled(&self, mode: Mode) -> bool {
        !self
            .decoder
            .disable_modes
            .iter()
            .any(|flag| flag.matches(mode))
    }

    fn config(&self, source: Source) -> Result<Config> {
        let mut config = Config::new(
            source,
            vec![
                self.mode
                    .unwrap_or(DirectMode::Ft8)
                    .slice(required(self.offset, "offset")?),
            ],
        );
        config.retain_modes(|mode| self.enabled(mode))?;
        Ok(config)
    }

    fn with_depth(&self, mut config: Config) -> Config {
        if let Some(depth) = self.decoder.depth {
            config.depth = depth;
        }
        config
    }
}

#[cfg(feature = "audio-output")]
fn describe_audio_outputs(device: Option<&str>) -> Result<()> {
    use serde_json::json;
    use tdigi_core::listen::output;

    let result = match device {
        Some(id) => {
            let config = output::resolve(id)
                .map_err(|error| format!("Could not inspect audio output: {error}"))?
                .preferred;
            json!({
                "audio_device": id,
                "rate": config.sample_rate(),
                "channels": config.channels(),
                "format": config.sample_format().to_string(),
            })
        }
        None => output::devices()
            .map_err(|error| format!("Could not list audio outputs: {error}"))?
            .into_iter()
            .map(|(id, name)| json!({"audio_device": id, "name": name}))
            .collect(),
    };
    let mut out = std::io::stdout().lock();
    serde_json::to_writer(&mut out, &result)?;
    writeln!(out)?;
    Ok(())
}

#[cfg(not(feature = "audio-output"))]
fn describe_audio_outputs(_: Option<&str>) -> Result<()> {
    Err("Build tdigi-cli with --features audio-output to inspect audio outputs.".into())
}

fn log_source(
    mut out: impl Write,
    source: &Source,
    offset: i64,
    hide_details: bool,
    show_status: bool,
) -> Result<()> {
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
            let driver = slice_status::label(hidden.unwrap_or(driver), show_status);
            let serial = slice_status::label(hidden.unwrap_or(serial), show_status);
            let _ = writeln!(
                out,
                "SoapySDR requested: {driver} serial={serial} RX channel={channel} gain={gain:?} rate={rate} Hz rf_center={freq_hz} Hz offset={offset:+} Hz"
            );
        }
        Source::WebSdr { rate, freq_hz, .. } => {
            let _ = writeln!(
                out,
                "web SDR requested: receiver=kiwi1 rate={rate} Hz rf_center={freq_hz} Hz offset={offset:+} Hz"
            );
        }
        Source::Driver {
            driver,
            rate,
            freq_hz,
            settings,
        } => {
            if driver == "ic7760-iq" {
                let _ = writeln!(
                    out,
                    "IC-7760 Main I/Q {rate} Hz, following VFO, offset={offset:+} Hz"
                );
            } else if driver == "usbAudio" && !settings.0["native"].is_null() {
                if settings.0["native"]["model"] == "xiegu-g90" {
                    let _ = writeln!(
                        out,
                        "Xiegu G90 is untested on hardware. Following the dial in USB-D."
                    );
                }
                let _ = writeln!(out, "USB audio {rate} Hz, native CAT, offset={offset:+} Hz");
            } else if let Some(cat) = tdigi_core::radio::registry::usb_audio::cat_name(source) {
                let _ = writeln!(out, "USB audio {rate} Hz, {cat}, offset={offset:+} Hz");
            } else {
                let driver = slice_status::label(hidden.unwrap_or(driver), show_status);
                let _ = writeln!(out, "Receiver driver {driver} {rate} {freq_hz} {offset}");
            }
        }
        Source::Ic7760 {
            port,
            receiver,
            rate,
            freq_hz,
            ..
        } => {
            let port = slice_status::label(hidden.unwrap_or(port), show_status);
            let receiver = slice_status::label(receiver, show_status);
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

fn openhpsdr_tx(
    path: &std::path::Path,
    message: &str,
    jt9: &std::path::Path,
    mode: Mode,
) -> Result<()> {
    use std::time::{Duration, Instant};
    use tdigi_core::{
        radio::registry::openhpsdr::Waveform,
        settings::{TransmitParity, TransmitPtt, transmit_band_allowed},
        transmit::{
            Parity, StandardMessage, WaveEncoder, controller::Controller, schedule_slot, text,
        },
    };
    let settings = Settings::load(path, true)?;
    let config = settings.runtime()?;
    if !config
        .slices
        .iter()
        .any(|slice| slice.mode == mode && slice.offset_hz == 0)
    {
        return Err(text::BAND_UNAVAILABLE.into());
    }
    let tx = &settings.transmit;
    let source @ Source::Driver {
        driver, freq_hz, ..
    } = &config.source
    else {
        return Err(text::PTT_UNAVAILABLE.into());
    };
    if driver != "openhpsdr"
        || !tx.enabled
        || !matches!(tx.ptt, Some(TransmitPtt::Openhpsdr))
        || settings.station.call.is_empty()
    {
        return Err(text::PTT_UNAVAILABLE.into());
    }
    if !transmit_band_allowed(settings.station.iaru_region, *freq_hz, tx.offset_hz) {
        return Err(text::BAND_UNAVAILABLE.into());
    }
    let cancel = Cancel::new();
    let interrupt = cancel.clone();
    ctrlc::set_handler(move || interrupt.cancel())?;
    let message = StandardMessage::parse(message)?;
    tdigi_core::callsigns::Callsigns::open().remember_message(message.as_str());
    let samples =
        WaveEncoder::new(jt9)?.encode(mode, &message, tx.offset_hz.into(), tx.level, &cancel)?;
    let mut rx = open_source(source.clone(), &cancel)?;
    let (ptt, iq) = rx
        .ptt_provider()
        .ok_or(text::PTT_UNAVAILABLE)?
        .acquire_iq(*freq_hz as u64)?;
    let controller = Controller::new(ptt, Duration::from_secs(tx.watchdog_seconds.into()))?;
    controller.enable(&settings)?;
    std::thread::scope(|scope| {
        let worker = scope.spawn(|| {
            while !cancel.is_cancelled() {
                if rx.read_next(&cancel).is_err() {
                    break;
                }
            }
            controller.stop()
        });
        let result = (|| {
            let mut sink = Waveform::prepare(iq, &samples)?;
            let parity = match tx.parity {
                TransmitParity::Even => Parity::Even,
                TransmitParity::Odd => Parity::Odd,
            };
            let schedule = schedule_slot(
                mode,
                parity,
                time::OffsetDateTime::now_utc(),
                Instant::now(),
            )?;
            if cancel.is_cancelled() {
                return Err(Cancelled.into());
            }
            controller.transmit(&mut sink, &samples, schedule.audio_start)
        })();
        cancel.cancel();
        worker.join().map_err(|_| text::FAILED)??;
        result
    })
}

fn check_js8() -> Result<()> {
    let (decoder, text) = run_interruptible(tdigi_core::js8::check_helpers)?;
    let mut stdout = std::io::stdout().lock();
    writeln!(stdout, "js8 (Normal reference frame): {decoder:?}")?;
    writeln!(
        stdout,
        "tdigi-js8-text (version and reference frame): {text:?}"
    )?;
    Ok(())
}

fn run_interruptible<T>(operation: impl FnOnce(&Cancel) -> Result<T>) -> Result<T> {
    use std::sync::{Arc, Mutex};

    // Let the operation reap helpers or discard temporary output before exiting.
    // Ctrl-C must also work if subsequent writes to a pipe are blocked.
    let cancel = Cancel::new();
    let active = Arc::new(Mutex::new(Some(cancel.clone())));
    let interrupt = active.clone();
    ctrlc::set_handler(move || match &*interrupt.lock().unwrap() {
        Some(token) => token.cancel(),
        None => std::process::exit(130),
    })?;
    let result = operation(&cancel);
    *active.lock().unwrap() = None;
    if cancel.is_cancelled() {
        std::process::exit(130);
    }
    result.map_err(|error| error.to_string().escape_debug().to_string().into())
}

fn working_frequencies(path: &Path) -> Result<()> {
    let mut rows = Settings::load_working_frequencies(path)
        .map_err(|_| "Could not read or validate the desktop profile. Check --config.")?;
    rows.sort_by_cached_key(|entry| {
        let row = &entry.row;
        (row.dial_hz, row.mode.to_string(), row.mode.profile())
    });
    let mut out = std::io::stdout().lock();
    writeln!(
        out,
        "region\tmeters\tmode\tprofile\tdial_hz\tenabled\tvisible\torigin"
    )?;
    for entry in rows {
        let row = entry.row;
        let origin = if entry.overridden {
            "override"
        } else {
            "default"
        };
        writeln!(
            out,
            "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{origin}",
            row.region,
            row.meters,
            row.mode,
            row.mode.profile().unwrap_or("-"),
            row.dial_hz,
            row.enabled,
            entry.visible,
        )?;
    }
    out.flush()?;
    Ok(())
}

fn describe_audio_inputs(json: bool, info: Option<&str>) -> Result<()> {
    use serde_json::json;
    use std::io::Write;
    use tdigi_core::radio::audio_input;

    let mut out = std::io::stdout().lock();
    let result = if let Some(id) = info {
        let (rate, channels) = audio_input::input_info(id)
            .map_err(|error| format!("Could not inspect audio input: {error}"))?;
        json!({"audio_device": id, "rate": rate, "channels": channels})
    } else {
        // Probing every device's configuration can open unrelated ALSA inputs.
        let inputs = audio_input::try_devices()
            .map_err(|error| format!("Could not list audio inputs: {error}"))?;
        if !json {
            for (id, name) in inputs {
                writeln!(out, "{id}\t{name}")?;
            }
            return Ok(());
        }
        inputs
            .into_iter()
            .map(|(id, name)| json!({"audio_device": id, "name": name}))
            .collect()
    };
    serde_json::to_writer(&mut out, &result)?;
    writeln!(out)?;
    Ok(())
}

fn log_slices(console: &Console, slices: &[Slice], show_status: bool, show_receiver: bool) {
    let labels = receiver_status::Labels::new(slices, show_receiver);
    for slice in slices {
        diagnostic!(
            console,
            "slice: {} {} offset={:+} Hz",
            slice_status::label(labels.name(&slice.name), show_status),
            slice.mode,
            slice.offset_hz
        );
    }
}

fn open_receiver(
    console: &Console,
    config: &mut Config,
    jt9: &Path,
    cancel: &Cancel,
    show_status: bool,
    show_receiver: bool,
) -> Result<Box<dyn IqSource>> {
    let mut source = open_source(config.source.clone(), cancel)?;
    if config.apply_kiwi_rate(&mut *source, jt9, cancel)? {
        let (rate, center) = config.source.rate_and_center();
        diagnostic!(
            console,
            "KiwiSDR negotiated {rate} Hz. Using RF center {center} Hz."
        );
        log_slices(console, &config.slices, show_status, show_receiver);
    }
    Ok(source)
}

fn run(cli: Cli, console: &Console) -> Result<()> {
    let command = match cli.command {
        Command::Scope(args) => return args.run(),
        Command::Probe(Probe::Ic7760Iq) => {
            console.install_interrupt_handler()?;
            let cancel = console.session_cancel();
            return tdigi_ic7760_iq::probe(&mut std::io::stdout().lock(), || cancel.is_cancelled());
        }
        Command::Qrz { command } => return qrz::run(command),
        Command::LogQso {
            settings,
            contact,
            logbook,
        } => return qrz::log(settings, contact, logbook),
        Command::OpenhpsdrTx {
            settings,
            message,
            jt9,
            ft4,
            arm,
        } => {
            if !arm {
                return Err("Confirm operating privileges with --arm.".into());
            }
            return openhpsdr_tx(
                &settings,
                &message,
                &jt9,
                if ft4 { Mode::Ft4 } else { Mode::Ft8 },
            );
        }
        Command::SmartsdrDiscover => {
            for (model, address) in
                tdigi_core::radio::smartsdr::discover(std::time::Duration::from_secs(5))?
            {
                writeln!(std::io::stdout().lock(), "{model}\t{address}")?;
            }
            return Ok(());
        }
        #[cfg(feature = "soapy")]
        Command::SoapyDiagnostics => {
            let report = tdigi_core::source::soapy::diagnostics();
            write!(std::io::stdout().lock(), "{}", report.render())?;
            return if report.healthy() {
                Ok(())
            } else {
                Err("SoapySDR diagnostics failed".into())
            };
        }
        Command::Spots(args) => return args.run(console),
        Command::Radio(command) => return radio::run(command),
        Command::TciCat(args) => return args.run(),
        Command::TciSend(args) => return args.run(),
        Command::AudioInputs { json, info } => return describe_audio_inputs(json, info.as_deref()),
        Command::M1 {
            command: M1::Live(args),
        } if args.list_audio_outputs || args.audio_output_info.is_some() => {
            return describe_audio_outputs(args.audio_output_info.as_deref());
        }
        Command::M1 { command } => command,
    };
    // A saved KiwiSDR preset can qualify the JS8 helpers during loading.
    if matches!(&command, M1::Replay(_) | M1::ReplayWav(_))
        || matches!(&command, M1::Live(args) if !args.list_serial_ports && !args.list_bands)
    {
        console.install_interrupt_handler()?;
    }
    receive(command, console)
}

fn receive_callsigns(
    station: Option<&str>,
    dx_calls: &[String],
) -> Result<tdigi_core::callsigns::Callsigns> {
    let calls = tdigi_core::callsigns::Callsigns::open();
    calls.set_station(station.unwrap_or_default());
    for call in dx_calls {
        if !calls.remember(call) {
            return Err("--dx-call requires a callsign of up to 11 characters".into());
        }
    }
    Ok(calls)
}

fn receive(command: M1, console: &Console) -> Result<()> {
    let mut recording = None;
    let result = receive_inner(command, console, &mut recording);
    if let Some(mut session) = recording {
        session.stop()?;
        if session.dropped() > 0 {
            console.final_message(format_args!(
                "Recording dropped {} writes",
                session.dropped()
            ));
        }
    }
    result
}

fn receive_inner(
    command: M1,
    console: &Console,
    recording: &mut Option<tdigi_core::recording::Recording>,
) -> Result<()> {
    use tdigi_core::recording::{Recording, default_root};
    let cancel = console.session_cancel();
    let decoder = match &command {
        M1::CheckJt9 { jt9 } => {
            let path = run_interruptible(|cancel| {
                tdigi_core::decoder::Jt9Backend::check_launch(jt9, cancel)
            })?;
            writeln!(
                std::io::stdout().lock(),
                "jt9 --help succeeded for {path:?}"
            )?;
            return Ok(());
        }
        M1::CheckJs8 => return check_js8(),
        M1::Waterfall(args) => return run_interruptible(|cancel| args.export(cancel)),
        M1::Spectrum(args) => return args.run(),
        M1::ListenWav(args) => return args.run(),
        M1::WorkingFrequencies { config } => return working_frequencies(config),
        M1::LookupAwards(args) => return args.run(),
        M1::Replay(args) => &args.common.decoder,
        M1::Live(args) => &args.common.decoder,
        M1::ReplayWav(args) => &args.decoder,
    };
    let root = decoder
        .record
        .clone()
        .map(|path| path.map_or_else(default_root, Ok))
        .transpose()?;
    let sstv_mode = decoder.sstv_mode.clone();
    let sstv_dir = decoder.sstv_dir.clone();
    let raw = decoder.record_iq;
    let own_grid = decoder.own_grid.clone();
    let udp = decoder.wsjtx.config()?;
    if !own_grid.is_empty() && dx_info::grid_position(&own_grid).is_none() {
        return Err("--own-grid must be a four or six character Maidenhead locator".into());
    }
    let show_receiver = decoder.receiver_status;
    let show_spectrum = decoder.spectrum_summary;
    let show_status = decoder.slice_status;
    let slice_info = decoder.slice_info;
    let mut filter = DigitalFilter {
        cq_only: decoder.cq_only,
        first_heard: decoder.first_heard,
        ..Default::default()
    };
    let decode_info = decoder.decode_info;
    let dx_enabled = decoder.dx_info;
    let countries = match (&decoder.cty_dat, &decoder.cty_csv) {
        (Some(dat), Some(csv)) => Some(CountryFile::load_big_cty(dat, csv)?),
        _ => (dx_enabled || decoder.awards_adif.is_some() || filter.needs_countries())
            .then(CountryFile::bundled),
    };
    let awards = decoder
        .awards_adif
        .as_deref()
        .zip(countries.as_ref())
        .map(|(path, countries)| awards::load(path, countries))
        .transpose()
        .map_err(|error| format!("--awards-adif: {error}"))?;
    let format = RecordFormat {
        jsonl: decoder.jsonl,
        decode_info,
        slice_info,
        dx_enabled,
        own_grid,
        countries,
        awards,
    };
    let mut receiver = None;
    let group_text = matches!(&command, M1::Replay(args) if args.text_lines);
    let mut replay_offset = None;
    let jt9 = decoder.jt9().to_owned();
    let dx_calls = decoder.dx_call.clone();
    let (mut config, live, show_plan) = match command {
        M1::ReplayWav(args) => {
            let mut slice = args.slice();
            configure_sstv(std::slice::from_mut(&mut slice), sstv_mode.as_deref())?;
            let labels = receiver_status::Labels::new(std::slice::from_ref(&slice), show_receiver);
            let session = args.session(console, &cancel, slice.clone())?;
            if let Some(root) = root {
                if raw {
                    return Err("Raw IQ is unavailable for WAV input".into());
                }
                *recording = Some(Recording::open(
                    &root,
                    args.dial_hz,
                    serde_json::json!({
                        "type":"wav", "path":args.wav, "start_utc":args.start_utc,
                        "dial_hz":args.dial_hz,"depth":args.decoder.depth.unwrap_or_default()
                    }),
                    &[slice],
                    format.own_grid.clone(),
                    false,
                )?);
            }
            return run_session(
                Ok(session.with_callsigns(receive_callsigns(None, &dx_calls)?)),
                &cancel,
                "CAT",
                SessionOutput {
                    sstv_dir: sstv_dir.or_else(|| recording.as_ref().map(|r| r.directory.clone())),
                    console,
                    udp,
                    group_text,
                    filter,
                    format,
                    live: false,
                    show_spectrum,
                    show_status,
                    labels,
                    reporting: None,
                },
            );
        }
        M1::Replay(args) => {
            let common = args.common;
            let config = if let Some(path) = &common.config {
                if common.source_flags_present()
                    || args.iq.is_some()
                    || args.format.is_some()
                    || args.start_utc.is_some()
                {
                    return Err("--config cannot be combined with --iq, --format, --rate, --center or --start-utc".into());
                }
                replay_offset = common.offset;
                common.load_profile(path, None, &cancel, None)?.0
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
            (common.with_depth(config), false, common.show_plan)
        }
        M1::Live(args) if args.list_bands => return band::list(),
        M1::Live(args) if args.list_serial_ports => {
            use std::io::Write;

            let mut out = std::io::stdout().lock();
            for port in tdigi_core::radio::serial::ports()? {
                writeln!(out, "{port}")?;
            }
            return Ok(());
        }
        M1::Live(args) => {
            let mut args = *args;
            let g90 = args.radio == Some(tdigi_core::radio::native::Model::XieguG90);
            if g90 {
                args.source.get_or_insert(LiveSource::UsbAudio);
            } else if args.radio.is_some() && args.cat_port.is_none() {
                return Err("Native CAT requires --cat-port.".into());
            }
            use tdigi_core::radio::registry::usb_audio::{Channel, Settings as UsbSettings};
            let mut common = args.common;
            let usb_flags = args.device.is_some()
                || args.channel.is_some()
                || args.iq_swap
                || args.rigctld.is_some()
                || args.flrig.is_some()
                || args.radio.is_some();
            let hpsdr = matches!(args.source, Some(LiveSource::Openhpsdr));
            if !hpsdr && (args.protocol.is_some() || args.attenuation_db.is_some()) {
                return Err("Radio protocol and attenuation require --source openhpsdr.".into());
            }
            let tci_flags = args.tci_receiver.is_some() || args.tci_stream.is_some();
            if tci_flags && !matches!(args.source, Some(LiveSource::Tci)) {
                return Err("TCI options require --source tci".into());
            }
            let flex_flags = args.flex_slice.is_some()
                || args.dax_channel.is_some()
                || args.dax_audio
                || args.flex_mode.is_some()
                || args.flex_client_id.is_some();
            if flex_flags && !matches!(args.source, Some(LiveSource::Smartsdr)) {
                return Err("FlexRadio options require --source smartsdr".into());
            }
            let endpoint_source =
                hpsdr || matches!(args.source, Some(LiveSource::Tci | LiveSource::Smartsdr));
            let rtl_flags = (!endpoint_source && args.endpoint.is_some())
                || args.profile.is_some()
                || args.converter_offset_hz.is_some()
                || args.converter_offset_mhz.is_some()
                || args.invert.is_some()
                || args.bias_tee.is_some()
                || args.ppm.is_some()
                || args.gain.is_some();
            let config = if let Some(path) = &common.config {
                if common.source_flags_present()
                    || common.offset.is_some()
                    || usb_flags
                    || rtl_flags
                    || args.endpoint.is_some()
                    || args.source.is_some()
                {
                    return Err("--config cannot be combined with source or slice flags".into());
                }
                let (config, confirmed) =
                    common.load_profile(path, args.band, &cancel, args.psk_reporter.as_deref())?;
                receiver = confirmed;
                config
            } else if args.band.is_some()
                && matches!(
                    args.source,
                    Some(LiveSource::Openhpsdr | LiveSource::Tci | LiveSource::Smartsdr)
                )
            {
                return Err("Use --band with a saved receiver or --source rtl_tcp.".into());
            } else if matches!(args.source, Some(LiveSource::Ic7760Iq)) {
                use tdigi_core::radio::registry::ic7760_iq;
                if usb_flags
                    || rtl_flags
                    || args.band.is_some()
                    || common.center.is_some()
                    || common.rate.is_some_and(|r| r != ic7760_iq::RATE)
                {
                    return Err("IC-7760 I/Q follows Main at 1920000 samples/s. Tune on the radio and use --offset for a slice.".into());
                }
                common.offset.get_or_insert(0);
                common.config(ic7760_iq::source())?
            } else if hpsdr {
                if rtl_flags || usb_flags {
                    return Err("Select only OpenHPSDR options.".into());
                }
                let settings = tdigi_core::radio::registry::openhpsdr::Settings {
                    endpoint: required(args.endpoint, "endpoint")?.parse()?,
                    protocol: required(args.protocol, "protocol")?,
                    attenuation_db: args.attenuation_db.unwrap_or(0),
                    drive: 0,
                };
                let source = settings.source(
                    common.rate.unwrap_or(48000),
                    required(common.center, "center")?,
                );
                common.offset.get_or_insert(0);
                common.config(source)?
            } else if matches!(args.source, Some(LiveSource::Tci)) {
                if usb_flags || rtl_flags {
                    return Err("TCI cannot use USB or rtl_tcp options".into());
                }
                use tdigi_core::radio::tci::{Settings, Stream};
                let settings = Settings {
                    endpoint: required(args.endpoint, "endpoint")?.parse()?,
                    receiver: args.tci_receiver.unwrap_or(0),
                    stream: if args.tci_stream.as_deref() == Some("audio") {
                        Stream::Audio
                    } else {
                        Stream::Iq
                    },
                };
                let source = settings.source(
                    common.rate.unwrap_or(48000),
                    common.center.unwrap_or(14074000),
                );
                common.offset.get_or_insert(0);
                common.config(source)?
            } else if matches!(required(args.source, "source")?, LiveSource::Smartsdr) {
                if usb_flags || rtl_flags {
                    return Err("Choose only SmartSDR options for this source.".into());
                }
                let settings = tdigi_core::radio::smartsdr::Settings {
                    address: required(args.endpoint, "endpoint")?.parse()?,
                    slice: args.flex_slice.unwrap_or(0),
                    channel: args.dax_channel.unwrap_or(1),
                    audio: args.dax_audio,
                    mode: args.flex_mode,
                    client_id: args.flex_client_id,
                };
                common.offset.get_or_insert(0);
                let source = settings.source(
                    common.rate.unwrap_or(48000),
                    required(common.center, "center")?,
                );
                common.config(source)?
            } else if matches!(args.source, Some(LiveSource::UsbAudio)) {
                if args.band.is_some() {
                    return Err(band::AUDIO_INPUT.into());
                }
                if rtl_flags || args.endpoint.is_some() {
                    return Err("rtl_tcp options cannot be combined with USB audio".into());
                }
                let channel = match args.channel.as_deref().unwrap_or("mono") {
                    "left" => Channel::Left,
                    "right" => Channel::Right,
                    "mix" => Channel::Mix,
                    "iq" => Channel::Iq,
                    _ => Channel::Mono,
                };
                if g90 {
                    if channel != Channel::Mono || args.iq_swap {
                        return Err("Choose mono audio for the Xiegu G90.".into());
                    }
                    match (&args.cat_port, &args.device) {
                        (None, None) if common.show_plan => args.cat_port = Some("auto".into()),
                        (None, None) => {
                            use tdigi_core::radio::{audio_input, g90::de19};
                            let pair = de19::detect(&audio_input::try_devices()?, &[])
                                .ok_or("No unique DE-19 pair. Specify --cat-port and --device.")?;
                            args.cat_port = Some(pair.port);
                            args.device = Some(pair.input);
                        }
                        (Some(_), Some(_)) => (),
                        _ => {
                            return Err(
                                "Specify both --cat-port and --device to override DE-19 detection."
                                    .into(),
                            );
                        }
                    }
                }
                let settings = UsbSettings {
                    device: args.device.unwrap_or_else(|| "default".into()),
                    channel,
                    swap: args.iq_swap,
                    rigctld: args.rigctld,
                    native: args.radio.map(|model| tdigi_core::radio::native::Settings {
                        model,
                        port: args.cat_port.unwrap_or_default(),
                        baud: args.baud,
                        address: args.civ_address,
                    }),
                    flrig: args.flrig,
                };
                let center =
                    if args.rigctld.is_some() || args.flrig.is_some() || args.radio.is_some() {
                        common.center.unwrap_or(14_074_000)
                    } else {
                        required(common.center, "center")?
                    };
                let source = settings.source(common.rate.unwrap_or(48_000), center);
                common.offset.get_or_insert(0);
                common.config(source)?
            } else {
                if usb_flags {
                    return Err("Audio input options require --source usb_audio".into());
                }
                let (rate, freq_hz) = match args.band {
                    Some(preset) => (
                        common.rate.unwrap_or(tdigi_core::bands::PRESET_RATE),
                        preset.center_hz,
                    ),
                    None => (
                        required(common.rate, "rate")?,
                        required(common.center, "center")?,
                    ),
                };
                let source = Source::RtlTcp {
                    endpoint: required(args.endpoint, "endpoint")?,
                    rate,
                    freq_hz,
                    receiver_profile: required(args.profile, "profile")?.into(),
                    converter_offset_hz: args.converter_offset_hz,
                    converter_offset_mhz: args.converter_offset_mhz,
                    invert: args.invert.unwrap_or(false),
                    bias_tee: args.bias_tee.unwrap_or(false),
                    ppm: args.ppm.unwrap_or(0),
                    gain: args.gain.unwrap_or_else(|| "auto".into()),
                };
                if let Some(preset) = args.band {
                    Settings {
                        source: Some(source),
                        ..Settings::default()
                    }
                    .runtime_on_band(preset, &cancel, |mode| {
                        (!common.enabled(mode)).then_some(false)
                    })?
                } else {
                    common.config(source)?
                }
            };
            (common.with_depth(config), true, common.show_plan)
        }
        M1::CheckJt9 { .. }
        | M1::CheckJs8
        | M1::Waterfall(_)
        | M1::Spectrum(_)
        | M1::ListenWav(_)
        | M1::LookupAwards(_)
        | M1::WorkingFrequencies { .. } => {
            unreachable!("offline commands return before receiver setup")
        }
    };

    configure_sstv(&mut config.slices, sstv_mode.as_deref())?;
    validate(&config, live)?;
    if let Some(offset) = replay_offset {
        let Source::File { rate, freq_hz, .. } = config.source else {
            return Err("--offset with --config requires an IQ file source".into());
        };
        config.apply_receiver(rate, freq_hz, offset, None)?;
    }
    let reporting = receiver
        .map(|identity| {
            psk_reporter::Reporting::new(console.reporter.clone(), identity, &config.slices)
        })
        .transpose()?;
    if show_plan {
        return plan::print(&config);
    }
    let callsigns = receive_callsigns(config.station_call(), &dx_calls)?;
    if let Some(reporting) = &reporting {
        console.defer_summary(reporting.summary());
    }
    console.diagnostics(|out| {
        log_source(
            out,
            &config.source,
            config.slices[0].offset_hz,
            show_receiver,
            show_status,
        )
    })?;
    if config.slices.len() > 1 {
        log_slices(console, &config.slices, show_status, show_receiver);
    }
    if cancel.is_cancelled() {
        return Err(Cancelled.into());
    }
    if matches!(&config.source, Source::WebSdr { extra_slices, .. } if !extra_slices.is_empty()) {
        use tdigi_core::source::multi_kiwi::{MultiKiwiEvent, MultiKiwiSource};
        let source = MultiKiwiSource::from_runtime(&config)?.with_callsigns(callsigns);
        if let Some(root) = root {
            *recording = Some(Recording::start(
                &root,
                &config,
                None,
                format.own_grid.clone(),
                raw,
            )?);
        }
        let mut labels = receiver_status::Labels::new(&[], show_receiver);
        for (id, plan) in source.plans().iter().enumerate() {
            labels.set_receiver(id, &plan.slices);
        }
        let output = wsjtx::start(udp, live);
        let mut decoded = DecodeOutput::new(console);
        let mut spectrum = SpectrumSummary::new(show_spectrum, source.plans().len());
        let mut images = Ok(());
        let sstv_dir = sstv_dir.or_else(|| recording.as_ref().map(|r| r.directory.clone()));
        let result = source.run(&cancel, 1, &jt9, config.depth, |event| match event {
            MultiKiwiEvent::Status(mut status) => {
                if show_status {
                    status.error = status.error.as_deref().map(slice_status::field);
                }
                if !status.negotiated_slices.is_empty() {
                    labels.set_receiver(status.id, &status.negotiated_slices);
                }
                let _ =
                    console.diagnostics(|out| receiver_status::kiwi(out, &status, show_receiver));
            }
            MultiKiwiEvent::ReceiverEnded { id } => output.end_receiver(id),
            MultiKiwiEvent::Session(event) => {
                if images.is_ok() {
                    images = save_sstv(&event, sstv_dir.as_deref(), console);
                    if images.is_err() {
                        cancel.cancel();
                    }
                }
                output.on_event(&event);
                if let Some((record, epoch)) = console.diagnostics(|out| {
                    slice_status::handle(&event, show_status, true, &labels, out)
                }) {
                    if let ReceiveRecord::Digital(decode) = record
                        && !filter.accepts(decode, format.countries.as_ref())
                    {
                        return;
                    }
                    decoded.line(format.render(record, epoch, true));
                }
            }
            MultiKiwiEvent::Spectrum { id, info, bins } => spectrum.observe(id, info, Some(&bins)),
        });
        spectrum.report(console);
        let stats = decoded.finish(wsjtx::finish(output, result));
        images?;
        let stats = stats?;
        if show_status {
            console.final_lines(|out| {
                slice_status::delivery_warnings(&stats, true, &labels, &mut *out);
                slice_status::summary(&stats, true, &labels, out);
            });
        }
        if show_receiver || !show_status {
            let _ = console
                .diagnostics(|out| receiver_status::multi_summary(out, &stats, show_receiver));
        }
        return Ok(());
    }
    let cat = if matches!(&config.source, Source::Driver{driver,..} if driver=="tci") {
        "TCI"
    } else {
        tdigi_core::radio::registry::usb_audio::cat_name(&config.source).unwrap_or("CAT")
    };
    let requested_center = config.source.rate_and_center().1;
    let session = open_receiver(
        console,
        &mut config,
        &jt9,
        &cancel,
        show_status,
        show_receiver,
    )
    .and_then(|source| {
        if show_receiver {
            let receiver = receiver_status::Receiver::new(&config.source);
            let _ = console.diagnostics(|out| receiver.opened(out, &*source));
        }
        if source.tracks_dial() {
            diagnostic!(
                console,
                "{cat}: {} Hz {}",
                source.info().rf_center_hz,
                if source.lower_sideband() {
                    "LSB"
                } else {
                    "USB"
                }
            );
        }
        if cancel.is_cancelled() {
            return Err(Cancelled.into());
        }
        if let Some(reporting) = &reporting {
            reporting.start(source.as_ref(), requested_center, &cancel)?;
        }
        if raw && source.is_audio() {
            return Err("Raw IQ is unavailable for audio input".into());
        }
        let radio = root.as_ref().map(|_| tdigi_core::recording::Radio {
            center_hz: source.info().rf_center_hz,
            rate_hz: source.info().rate_hz,
            gain_db: source.gain_db(),
        });
        let session =
            Session::new_multi_cancellable(source, &config.slices, &jt9, config.depth, &cancel)?;
        if let Some(root) = root {
            *recording = Some(Recording::start(
                &root,
                &config,
                radio,
                format.own_grid.clone(),
                raw,
            )?);
        }
        Ok(session.with_callsigns(callsigns))
    });
    run_session(
        session,
        &cancel,
        cat,
        SessionOutput {
            sstv_dir: sstv_dir.or_else(|| recording.as_ref().map(|r| r.directory.clone())),
            console,
            udp,
            live,
            group_text,
            filter,
            format,
            labels: receiver_status::Labels::new(&config.slices, show_receiver),
            show_spectrum,
            show_status,
            reporting,
        },
    )
}

fn configure_sstv(slices: &mut [Slice], manual: Option<&str>) -> Result<()> {
    if let Some(name) = manual {
        if !slices.iter().any(|s| s.mode == Mode::Sstv) {
            return Err("--sstv-mode requires an SSTV slice".into());
        }
        for slice in slices.iter_mut().filter(|s| s.mode == Mode::Sstv) {
            slice.decoder = format!("sstv:{name}");
        }
    }
    Ok(())
}

fn save_sstv(
    event: &tdigi_core::session::SessionEvent,
    dir: Option<&Path>,
    console: &Console,
) -> Result<()> {
    if let tdigi_core::session::SessionEvent::Sstv(scan) = event
        && scan.complete.is_some()
    {
        let directory = dir
            .map(Path::to_owned)
            .map_or_else(tdigi_core::sstv::directory, Ok)?;
        let path = tdigi_core::sstv::save(scan, &directory)?;
        diagnostic!(
            console,
            "SSTV {} {} Hz {} dB · {}",
            scan.format.label(),
            scan.dial_hz,
            scan.snr_db,
            path.display()
        );
    }
    Ok(())
}

struct SessionOutput<'a> {
    sstv_dir: Option<PathBuf>,
    console: &'a Console,
    udp: Option<tdigi_core::wsjt_udp::broadcast::Config>,
    live: bool,
    show_spectrum: bool,
    show_status: bool,
    group_text: bool,
    filter: DigitalFilter,
    format: RecordFormat,
    labels: receiver_status::Labels,
    reporting: Option<psk_reporter::Reporting>,
}

fn run_session(
    session: Result<Session>,
    cancel: &Cancel,
    cat: &str,
    output: SessionOutput<'_>,
) -> Result<()> {
    let SessionOutput {
        sstv_dir,
        console,
        udp,
        live,
        show_spectrum,
        show_status,
        group_text,
        mut filter,
        format,
        labels,
        reporting,
    } = output;
    let stats = match session {
        Err(error) if error.is::<Cancelled>() => SessionStats::default(),
        Err(error) => return Err(error),
        Ok(session) => {
            let mut decoded = DecodeOutput::new(console);
            let progress = session.progress();
            use tdigi_core::session::SessionEvent;
            let output = wsjtx::start(udp, live);
            let mut lines = text_lines::Output::new(group_text, |record, epoch| {
                decoded.line(format.render(record, epoch, false));
            });
            let mut spectrum = SpectrumSummary::new(show_spectrum, 1);
            let mut observe = |info, bins: Option<_>| spectrum.observe(0, info, bins.as_ref());
            let result = psk_reporter::run(
                session,
                reporting,
                cancel,
                if show_spectrum {
                    Some(&mut observe)
                } else {
                    None
                },
                |event| {
                    save_sstv(event, sstv_dir.as_deref(), console)
                        .map_err(std::io::Error::other)?;
                    output.on_event(event);
                    if let SessionEvent::BandRetuned(outcome) = event {
                        diagnostic!(console, "{cat}: {} Hz", outcome.info.rf_center_hz);
                    }
                    if let Some((record, epoch)) = console.diagnostics(|out| {
                        slice_status::handle(event, show_status, false, &labels, out)
                    }) {
                        if let ReceiveRecord::Digital(decode) = record {
                            if decode.js8.as_ref().is_some_and(|message| !message.complete) {
                                diagnostic!(
                                    console,
                                    "Incomplete JS8 message on {} at {} ({} Hz).",
                                    if show_status {
                                        slice_status::field(labels.name(&decode.slice))
                                    } else {
                                        labels.name(&decode.slice).escape_debug().to_string()
                                    },
                                    decode.slot_utc,
                                    decode.df_hz
                                );
                            }
                            if !filter.accepts(decode, format.countries.as_ref()) {
                                return Ok(psk_reporter::Delivery::Skipped);
                            }
                            lines.receive(record, epoch);
                            return Ok(psk_reporter::Delivery::Written);
                        }
                        lines.receive(record, epoch);
                    }
                    Ok(psk_reporter::Delivery::Skipped)
                },
            );
            lines.finish();
            spectrum.report(console);
            let observed = progress.snapshot();
            let result = decoded.finish(wsjtx::finish(output, result));
            console.final_lines(|out| {
                slice_status::delivery_warnings(&observed, show_status, &labels, &mut *out);
                if show_status && result.is_err() {
                    slice_status::summary(&observed, true, &labels, out);
                }
            });
            result?
        }
    };
    console.final_lines(|out| slice_status::summary(&stats, show_status, &labels, out));
    Ok(())
}

fn main() -> std::io::Result<ExitCode> {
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
                std::io::stderr().lock(),
                "tdigi: Invalid arguments. Use --help to check the options."
            );
            return Ok(ExitCode::from(2));
        }
        Err(error) => error.exit(),
    };
    let options = match &cli.command {
        Command::M1 { command } => command.decoder_options(),
        _ => None,
    };
    let show_status = options.is_some_and(|options| options.slice_status);
    let show_receiver = options.is_some_and(|options| options.receiver_status);
    let receiving = matches!(
        cli.command,
        Command::M1 {
            command: M1::Live(_) | M1::Replay(_) | M1::ReplayWav(_)
        }
    );
    if receiving && let Ok(root) = tdigi_core::recording::default_root() {
        let _ = tdigi_core::recording::recover(&root);
    }
    let console = Console::new()?;
    let code = match run(cli, &console) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) if receiving && error.is::<Cancelled>() => ExitCode::SUCCESS,
        Err(error) => {
            if show_receiver {
                console.final_lines(|out| {
                    let _ = receiver_status::error(out, &error, true);
                });
            } else {
                console.final_message(format_args!(
                    "tdigi: {}",
                    slice_status::label(&error.to_string(), show_status)
                ));
            }
            ExitCode::FAILURE
        }
    };
    console.finish();
    Ok(code)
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
            plan.retain_modes(|mode| live.common.enabled(mode))?;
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
}

#[cfg(test)]
mod tests {
    use super::*;
    use tdigi_core::config::parse_config;

    use serde_json::{Value, json};
    use tdigi_core::decoder::parse_jt9_mode;

    #[test]
    fn jsonl_is_opt_in_for_both_commands() {
        for command in ["live", "replay"] {
            for enabled in [false, true] {
                let mut args = vec!["tdigi", "m1", command, "--config", "test.yaml", "--dx-info"];
                if enabled {
                    args.push("--jsonl");
                }
                let Command::M1 { command } = Cli::try_parse_from(args).unwrap().command else {
                    panic!("expected m1")
                };
                let common = match command {
                    M1::Live(args) => args.common,
                    M1::Replay(args) => args.common,
                    _ => panic!("expected live or replay"),
                };
                assert_eq!(common.decoder.jsonl, enabled);
                assert!(common.decoder.dx_info);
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
        use tdigi_core::session::{RfContext, SessionEvent};
        let render = |jsonl| {
            let format = RecordFormat {
                jsonl,
                ..Default::default()
            };
            let labels = receiver_status::Labels::default();
            assert!(
                slice_status::handle(
                    &SessionEvent::BandRetuneRejected("unrelated status".into()),
                    false,
                    true,
                    &labels,
                    std::io::sink()
                )
                .is_none()
            );
            let event = SessionEvent::DecodeInEpoch {
                context: RfContext {
                    receiver_id: "https://receiver.invalid".into(),
                    session_id: 1,
                    rf_epoch: 2,
                    slice_id: "internal".into(),
                },
                record: kiwi_decode(),
            };
            let (record, epoch) =
                slice_status::handle(&event, false, true, &labels, std::io::sink()).unwrap();
            format.render(record, epoch, true).unwrap()
        };
        assert_eq!(render(false), format!("{:?}", kiwi_decode()));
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
    fn jsonl_subtracts_the_audio_offset_on_lower_sideband() {
        let ReceiveRecord::Digital(mut decode) = kiwi_decode() else {
            unreachable!()
        };
        decode.lower_sideband = true;
        let line = jsonl::encode(&ReceiveRecord::Digital(decode), None, None, None, false).unwrap();
        let row: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(row["df_hz"], -1500);
        assert_eq!(row["rf_hz"], 14_078_500);
    }

    #[test]
    fn jsonl_handles_unrepresentable_frequency_and_time_without_wrapping() {
        let ReceiveRecord::Digital(mut decode) = kiwi_decode() else {
            unreachable!()
        };
        decode.dial_hz = i64::MAX;
        let line = jsonl::encode(
            &ReceiveRecord::Digital(decode.clone()),
            None,
            None,
            None,
            false,
        )
        .unwrap();
        let row: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(row.get("rf_hz"), Some(&Value::Null));
        decode.slot_utc = time::Date::MIN.midnight().assume_utc();
        assert!(jsonl::encode(&ReceiveRecord::Digital(decode), None, None, None, false).is_err());
    }

    #[test]
    fn flrig_defaults_to_loopback_and_conflicts_with_rigctld() {
        let parse = |extra: &[&str]| {
            Cli::try_parse_from(
                ["tdigi", "m1", "live", "--source", "usb_audio", "--flrig"]
                    .into_iter()
                    .chain(extra.iter().copied()),
            )
        };
        for (args, expected) in [
            (&[][..], "127.0.0.1:12345"),
            (&["[::1]:4567"][..], "[::1]:4567"),
        ] {
            let Command::M1 {
                command: M1::Live(live),
            } = parse(args).unwrap().command
            else {
                panic!()
            };
            assert_eq!(live.flrig.unwrap().to_string(), expected);
        }
        assert!(parse(&["--rigctld", "127.0.0.1:4532"]).is_err());
    }

    #[test]
    fn usb_audio_cli_rejects_mixed_sources_and_invalid_mapping() {
        let parse = |options: &[&str]| {
            Cli::try_parse_from(
                [
                    "tdigi",
                    "m1",
                    "live",
                    "--source",
                    "usb_audio",
                    "--device",
                    "test",
                    "--rate",
                    "48000",
                    "--center",
                    "7074000",
                ]
                .into_iter()
                .chain(options.iter().copied()),
            )
            .unwrap()
        };
        let Command::M1 {
            command: M1::Live(live),
        } = parse(&[
            "--channel",
            "iq",
            "--iq-swap",
            "--rigctld",
            "127.0.0.1:4532",
        ])
        .command
        else {
            panic!()
        };
        assert_eq!(live.rigctld.unwrap().port(), 4532);
        assert!(live.iq_swap);
        for (flags, message) in [
            (&["--channel", "mix", "--iq-swap"][..], "Swap requires"),
            (&["--channel", "left", "--offset", "1500"], "zero offset"),
            (&["--endpoint", "example:1234"], "rtl_tcp options"),
            (
                &["--config", "test.yaml", "--psk-reporter", "N1DQ", "FN42"],
                "cannot be combined",
            ),
            (&["--config", "test.yaml"], "cannot be combined"),
        ] {
            let Command::M1 { command } = parse(flags).command else {
                unreachable!()
            };
            let error = receive(command, &Console::new().unwrap())
                .unwrap_err()
                .to_string();
            assert!(error.contains(message), "{error}");
        }
    }

    #[test]
    fn native_cat_requires_one_controller_and_a_valid_model() {
        let parse = |args: &[&str]| {
            Cli::try_parse_from(
                ["tdigi", "m1", "live", "--source", "usb_audio"]
                    .into_iter()
                    .chain(args.iter().copied()),
            )
        };
        for flags in [
            &["--cat-port", "COM3"][..],
            &["--radio", "bad", "--cat-port", "COM3"],
            &[
                "--radio",
                "kx3",
                "--cat-port",
                "COM3",
                "--rigctld",
                "127.0.0.1:4532",
            ],
            &[
                "--radio",
                "ic705",
                "--cat-port",
                "COM3",
                "--civ-address",
                "ZZ",
            ],
        ] {
            assert!(parse(flags).is_err());
        }
        let Command::M1 { command } = parse(&["--radio", "ic705"]).unwrap().command else {
            unreachable!()
        };
        assert!(
            receive(command, &Console::new().unwrap())
                .unwrap_err()
                .to_string()
                .contains("--cat-port")
        );
        let Command::M1 {
            command: M1::Live(live),
        } = parse(&[
            "--radio",
            "ic705",
            "--cat-port",
            "COM3",
            "--civ-address",
            "A6",
            "--baud",
            "19200",
        ])
        .unwrap()
        .command
        else {
            panic!()
        };
        assert_eq!(live.civ_address, Some(166));
        assert_eq!(live.baud, Some(19200));
        assert!(live.common.center.is_none());
        assert_eq!(live.radio, Some(tdigi_core::radio::native::Model::Ic705));
        let Command::M1 { command } =
            parse(&["--radio", "ic705", "--cat-port", "COM3", "--channel", "iq"])
                .unwrap()
                .command
        else {
            unreachable!()
        };
        let err = receive(command, &Console::new().unwrap()).unwrap_err();
        assert!(err.to_string().contains("KX3"), "{err}");
    }

    #[test]
    fn kiwi_diagnostics_use_stable_numbers_across_reconnects() {
        use tdigi_core::source::multi_kiwi::{ConnectionPhase, KiwiSliceStatus};

        let mut status = KiwiSliceStatus {
            id: 1,
            receiver: "wss://private.example/path".into(),
            negotiated_slices: vec![],
            center_hz: 14_030_000,
            rate_hz: 12_000,
            phase: ConnectionPhase::Connecting,
            attempt: 1,
            retry_in_ms: None,
            error: None,
        };
        assert_eq!(
            kiwi_status_log(&status),
            "kiwi2 14030000 Hz: Connecting None"
        );
        status.phase = ConnectionPhase::Reconnecting;
        status.attempt = 3;
        assert_eq!(
            kiwi_status_log(&status),
            "kiwi2 14030000 Hz: Reconnecting None"
        );
    }

    #[test]
    fn text_lines_is_opt_in_and_replay_only() {
        for enabled in [false, true] {
            let mut args = vec!["tdigi", "m1", "replay", "--config", "test.yaml"];
            if enabled {
                args.push("--text-lines");
            }
            let Command::M1 {
                command: M1::Replay(replay),
            } = Cli::try_parse_from(args).unwrap().command
            else {
                panic!("expected replay")
            };
            assert_eq!(replay.text_lines, enabled);
        }
        assert!(Cli::try_parse_from(["tdigi", "m1", "live", "--text-lines"]).is_err());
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

    fn ft8(message: &str) -> tdigi_core::Decode {
        tdigi_core::decoder::parse_jt9(
            &format!("000000 -12 -0.2 1200 ~  {message}\n<DecodeFinished> 0 1 0"),
            time::OffsetDateTime::UNIX_EPOCH,
            "test",
            14_074_000,
        )
        .unwrap()
        .remove(0)
    }

    #[test]
    fn dx_columns_keep_the_sender_when_no_country_applies() {
        let countries = CountryFile::bundled();
        for (message, call) in [
            ("CQ K0EDL/MM FN42", "K0EDL/MM"),
            ("W1AW NQ4I/AM -12", "NQ4I/AM"),
            ("RR73", ""),
        ] {
            assert_eq!(
                dx_suffix(&ft8(message), "OJ11", &countries),
                format!(" call={call} dxcc= prefix= distance_km= bearing_deg= approx=false"),
                "{message}"
            );
        }
    }

    #[test]
    fn dx_columns_ignore_js8_free_text_without_metadata() {
        let mut decode = ft8("CQ K1ABC FN42");
        decode.mode = Mode::Js8;
        assert_eq!(
            dx_suffix(&decode, "OJ11", &CountryFile::bundled()),
            " call= dxcc= prefix= distance_km= bearing_deg= approx=false"
        );
    }

    #[test]
    fn cty_fields_cannot_split_or_control_a_decode_line() {
        let countries = CountryFile::parse_with_csv(
            "New\rReef\u{2028}DX\u{1b}[31m\u{202e}É: 14: 27: EU: 0: 0: 0: Z\tZ\u{85}X\u{7f}Q:\n K;\n",
            "Z\tZ\u{85}X\u{7f}Q,Test,123\n",
        )
        .unwrap();
        assert_eq!(
            dx_suffix(&ft8("CQ K1ABC FN42"), "", &countries),
            " call=K1ABC dxcc=New_Reef_DX_[31m_É prefix=Z_Z_X_Q distance_km= bearing_deg= approx=false"
        );
    }

    #[test]
    fn decode_info_keeps_live_speed_when_js8_assembly_is_unknown() {
        let decode = Decode {
            lower_sideband: false,
            slot_utc: time::OffsetDateTime::UNIX_EPOCH,
            snr_db: -5,
            dt_s: 0.0,
            df_hz: 1500,
            mode: Mode::Js8Turbo,
            message: "HELLO".into(),
            slice: "normal".into(),
            dial_hz: 14_078_000,
            low_confidence: false,
            off_air: None,
            provenance: Provenance::Live,
            js8: None,
        };
        assert_eq!(
            decode_suffix(&decode),
            " low_confidence=false provenance=live js8_speed=C js8_profile=Turbo js8_status=unknown js8_frames=unknown"
        );
    }

    #[test]
    fn slice_info_preserves_distinct_labels_and_checks_signal_frequency() {
        let fields = |name, dial, lower_sideband| {
            let mut decode = tdigi_core::decoder::parse_jt9(
                "000000 -12 -0.2 1200 ~  CQ K1ABC FN42\n<DecodeFinished> 0 1 0",
                time::OffsetDateTime::UNIX_EPOCH,
                name,
                dial,
            )
            .unwrap()
            .remove(0);
            decode.lower_sideband = lower_sideband;
            let mut fields = String::new();
            append_slice_info(&mut fields, &decode);
            fields
        };
        assert_eq!(
            fields("kiwi2-RX A%20\t\r\n\x1b[0m=é", 7_074_000, false),
            " slice=kiwi2-RX%20A%2520%09%0D%0A%1B%5B0m%3D%C3%A9 dial_hz=7074000 rf_hz=7075200"
        );
        assert_eq!(
            fields("LSB", 7_074_000, true),
            " slice=LSB dial_hz=7074000 rf_hz=7072800"
        );
        assert_eq!(
            fields("LSB", i64::MIN, true),
            " slice=LSB dial_hz=-9223372036854775808 rf_hz="
        );
        assert_eq!(
            fields("RX_A", i64::MAX - 1200, false),
            " slice=RX_A dial_hz=9223372036854774607 rf_hz=9223372036854775807"
        );
        assert_eq!(
            fields("RX%20A", i64::MAX, false),
            " slice=RX%2520A dial_hz=9223372036854775807 rf_hz="
        );
    }

    #[test]
    fn cq_matches_a_leading_token_unless_js8_classifies_the_message() {
        for message in [
            "CQ",
            "CQ DX K1ABC",
            "CQ\tTEST",
            "CQ\u{a0}DX",
            "CQ\u{feff}DX",
        ] {
            assert!(is_cq(message, None), "{message:?}");
        }
        for message in ["", " CQ", "cq", "CQDX", "CQ?", "K1ABC CQ", "CQ\u{85}DX"] {
            assert!(!is_cq(message, None), "{message:?}");
        }
        assert!(is_cq("K1ABC: @ALLCALL CQ DX FN42", Some(true)));
        assert!(!is_cq("CQ K1ABC FN42", Some(false)));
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
        let countries = CountryFile::bundled();
        let table = Some(&countries);
        let session = || DigitalFilter {
            first_heard: live.common.decoder.first_heard,
            ..Default::default()
        };
        let mut output = session();
        let mut first = ft8("CQ W1AW fn31ab");
        first.low_confidence = true;
        let mut other = ft8("G2XYZ K2ABC FN31");
        other.mode = Mode::Ft4;
        other.slice = "kiwi2-ft4".into();
        assert!(output.accepts(&first, table));
        assert!(!output.accepts(&other, table));
        assert!(output.accepts(&ft8("K2ABC G2XYZ FN31"), table));
        assert!(output.accepts(&ft8("CQ G2XYZ IO91"), table));
        assert!(!output.accepts(&ft8("CQ G2XYZ IO91xx"), table));
        assert!(session().accepts(&other, table));
    }

    #[test]
    fn first_heard_dxcc_resolves_portable_and_exact_calls_without_dx_info() {
        let mut output = DigitalFilter {
            first_heard: Some(FirstHeard::Dxcc),
            ..Default::default()
        };
        let countries = CountryFile::bundled();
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
                output.accepts(&ft8(message), Some(&countries)),
                show,
                "{message}"
            );
        }
    }

    #[test]
    fn first_heard_grid_requires_a_valid_locator_and_parsed_sender() {
        let mut output = DigitalFilter {
            first_heard: Some(FirstHeard::Grid),
            ..Default::default()
        };
        for message in [
            "CQ <...> FN42",
            "CQ K1ABC FN42zy",
            "K1ABC W1AW RR73",
            "CQ K1ABC",
        ] {
            assert!(!output.accepts(&ft8(message), None), "{message}");
        }
        assert!(output.accepts(&ft8("CQ K0EDL/MM FN42"), None));
        assert!(!output.accepts(&ft8("CQ G2XYZ FN42ab"), None));
    }

    #[test]
    fn directed_calls_do_not_claim_locations_in_a_cq_feed() {
        let mut output = DigitalFilter {
            cq_only: true,
            first_heard: Some(FirstHeard::Either),
            ..Default::default()
        };
        let countries = CountryFile::bundled();
        let table = Some(&countries);
        assert!(!output.accepts(&ft8("G2XYZ K2ABC FN31"), table));
        assert!(output.accepts(&ft8("CQ W1AW FN31"), table));
        assert!(!output.accepts(&ft8("CQ K2ABC FN31"), table));
    }

    #[test]
    fn dx_flags_keep_default_output_opt_in_and_resolve_portable_call() {
        for subcommand in ["replay", "live"] {
            let cli =
                Cli::try_parse_from(["tdigi", "m1", subcommand, "--config", "test.yaml"]).unwrap();
            let common = match cli.command {
                Command::M1 {
                    command: M1::Replay(args),
                } => args.common,
                Command::M1 {
                    command: M1::Live(args),
                } => args.common,
                _ => panic!("expected m1 command"),
            };
            assert!(common.decoder.first_heard.is_none());
            assert!(!common.decoder.dx_info);
            assert!(common.decoder.own_grid.is_empty());
        }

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
        assert!(replay.common.decoder.disable_modes[0].matches(Mode::Js8Fast));
        assert!(replay.common.decoder.dx_info);
        let countries = CountryFile::bundled();
        let suffix = dx_suffix(&ft8("CQ 9V1/K0EDL OJ11"), "OJ11", &countries);
        assert!(suffix.contains("dxcc=Singapore"), "{suffix}");
        assert!(suffix.contains("approx=false"), "{suffix}");
        assert!(suffix.contains("distance_km=0"), "{suffix}");
    }

    #[test]
    fn direct_mode_builds_one_slice_with_the_selected_profile() {
        let source = parse_config(include_str!("../../../examples/m1-rtl-tcp.yaml"))
            .unwrap()
            .source;
        for (flag, expected, decoder) in [
            (None, Mode::Ft8, "jt9"),
            (Some("--mode=FT8"), Mode::Ft8, "jt9"),
            (Some("--mode=fT4"), Mode::Ft4, "jt9"),
            (Some("--mode=cw"), Mode::Cw, "cw"),
            (Some("--mode=RTTY"), Mode::Rtty, "rtty"),
            (Some("--mode=PSK31"), Mode::Psk31, "psk31"),
            (Some("--mode=Olivia"), Mode::Olivia, "olivia"),
            (Some("--mode=Olivia16"), Mode::Olivia16, "olivia"),
            (Some("--mode=JS8Call"), Mode::Js8, "js8call"),
            (Some("--mode=jS8"), Mode::Js8, "js8call"),
            (Some("--mode=JS8Fast"), Mode::Js8Fast, "js8call"),
            (Some("--mode=JS8Turbo"), Mode::Js8Turbo, "js8call"),
            (Some("--mode=JS8Slow"), Mode::Js8Slow, "js8call"),
        ] {
            let cli = Cli::try_parse_from(
                ["tdigi", "m1", "live", "--offset", "-2500"]
                    .into_iter()
                    .chain(flag),
            )
            .unwrap();
            let Command::M1 {
                command: M1::Live(live),
            } = cli.command
            else {
                panic!("expected live")
            };
            let config = live.common.config(source.clone()).unwrap();
            validate(&config, true).unwrap();
            assert_eq!(config.slices.len(), 1);
            let slice = &config.slices[0];
            assert_eq!(slice.mode, expected);
            assert_eq!(slice.decoder, decoder);
            assert_eq!(slice.offset_hz, -2500);
            if flag.is_none() {
                assert_eq!(slice.name, "ft8");
            }
        }
    }
}
