//! Versioned receiver settings and the single runtime-plan resolver.
use crate::{
    Cancel, Result, bands,
    config::{self, Config, InactiveReason, Slice, Source, Station},
    decoder::{Depth, Mode},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    fs,
    io::Write,
    path::{Path, PathBuf},
};

pub const MAX_CONFIG_BYTES: usize = 1024 * 1024;
pub const VERSION: u32 = 1;
pub const BAND_AUDIO_INPUT: &str =
    "Band presets need a tunable IQ source. Tune audio receivers on the radio.";
const NO_KIWI_DIAL: &str =
    "No enabled frequency for this mode. Check Working Frequencies or choose another band.";

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    pub version: u32,
    #[serde(deserialize_with = "config::deserialize_swl")]
    pub swl: bool,
    #[serde(default)]
    pub station: StationSettings,
    #[serde(default)]
    pub cluster: crate::cluster::ClusterSettings,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<Source>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub imported_config: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub receive_plan: Option<ReceivePlan>,
    #[serde(default)]
    pub working_frequencies: Vec<WorkingFrequency>,
    #[serde(default)]
    pub decode: DecodeSettings,
    #[serde(default)]
    pub audio: AudioSettings,
    #[serde(default)]
    pub highlights: HighlightSettings,
    #[serde(default)]
    pub reporting: ReportingSettings,
    #[serde(default)]
    pub transmit: TransmitSettings,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            version: VERSION,
            swl: true,
            station: StationSettings::default(),
            cluster: Default::default(),
            source: None,
            imported_config: None,
            receive_plan: None,
            working_frequencies: Vec::new(),
            decode: DecodeSettings::default(),
            audio: AudioSettings::default(),
            highlights: HighlightSettings::default(),
            reporting: ReportingSettings::default(),
            transmit: TransmitSettings::default(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TransmitSettings {
    #[serde(deserialize_with = "strict_bool")]
    pub enabled: bool,
    #[serde(deserialize_with = "strict_bool")]
    pub auto_sequence: bool,
    pub output_device: String,
    pub ptt: Option<TransmitPtt>,
    pub offset_hz: u16,
    pub level: f32,
    pub parity: TransmitParity,
    pub watchdog_seconds: u8,
}

fn default_flrig_address() -> String {
    crate::radio::flrig::DEFAULT_ADDRESS.into()
}

impl Default for TransmitSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            auto_sequence: false,
            output_device: String::new(),
            ptt: None,
            offset_hz: 1500,
            level: 0.15,
            parity: TransmitParity::Even,
            watchdog_seconds: 20,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum TransmitPtt {
    Rigctld {
        address: String,
    },
    Flrig {
        #[serde(default = "default_flrig_address")]
        address: String,
    },
    #[serde(deserialize_with = "deserialize_empty_variant")]
    Ic7760,
    #[serde(deserialize_with = "deserialize_empty_variant")]
    Ic705,
    #[serde(rename = "xiegu-g90")]
    XieguG90 {
        #[serde(default, deserialize_with = "strict_bool")]
        rts: bool,
    },
    #[serde(deserialize_with = "deserialize_empty_variant")]
    Openhpsdr,
    #[serde(deserialize_with = "deserialize_empty_variant")]
    Tci,
    #[serde(deserialize_with = "deserialize_empty_variant")]
    Smartsdr,
    Serial {
        port: String,
        line: SerialPttLine,
    },
    #[serde(deserialize_with = "deserialize_empty_variant")]
    Vox,
}

// Serde discards extra fields on internally tagged unit variants even with deny_unknown_fields.
fn deserialize_empty_variant<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<(), D::Error> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Empty {}

    Empty::deserialize(deserializer).map(|_| ())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SerialPttLine {
    Rts,
    Dtr,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransmitParity {
    Even,
    Odd,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct StationSettings {
    pub call: String,
    pub grid: String,
    pub tz: String,
    pub iaru_region: u8,
    pub antenna: String,
}

impl Default for StationSettings {
    fn default() -> Self {
        Self {
            call: String::new(),
            grid: String::new(),
            tz: String::new(),
            iaru_region: 3,
            antenna: String::new(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ReceivePlan {
    Kiwi { meters: u16, focus: Option<Mode> },
    Band { meters: u16 },
    Explicit { slices: Vec<Slice> },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkingFrequency {
    pub region: u8,
    pub meters: u16,
    pub mode: Mode,
    pub dial_hz: i64,
    #[serde(deserialize_with = "strict_bool")]
    pub enabled: bool,
}

#[derive(Debug)]
pub struct EffectiveWorkingFrequency {
    pub row: WorkingFrequency,
    pub visible: bool,
    pub overridden: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct DecodeSettings {
    pub depth: Depth,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fallback_path: Option<PathBuf>,
    pub hidden_modes: Vec<Mode>,
    pub columns: DecodeColumns,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct DecodeColumns {
    #[serde(deserialize_with = "strict_bool")]
    pub call: bool,
    #[serde(deserialize_with = "strict_bool")]
    pub entity: bool,
    #[serde(deserialize_with = "strict_bool")]
    pub prefix: bool,
    #[serde(deserialize_with = "strict_bool")]
    pub distance: bool,
    #[serde(deserialize_with = "strict_bool")]
    pub bearing: bool,
}

impl Default for DecodeColumns {
    fn default() -> Self {
        Self {
            call: true,
            entity: true,
            prefix: false,
            distance: true,
            bearing: false,
        }
    }
}

impl DecodeSettings {
    /// A family exclusion also covers its profiles. A profile exclusion is exact.
    pub fn hides(exclusion: Mode, mode: Mode) -> bool {
        exclusion == mode
            || (exclusion == Mode::Js8 && mode.js8_speed().is_some())
            || (exclusion == Mode::Olivia && mode == Mode::Olivia16)
    }

    pub fn visible(&self, mode: Mode) -> bool {
        !self
            .hidden_modes
            .iter()
            .any(|&hidden| Self::hides(hidden, mode))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AudioSettings {
    pub listen_output: String,
}

impl Default for AudioSettings {
    fn default() -> Self {
        Self {
            listen_output: "default".into(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HighlightRule {
    #[serde(deserialize_with = "strict_bool")]
    pub enabled: bool,
    pub fg: String,
    pub bg: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct HighlightSettings {
    pub cq: HighlightRule,
    pub own_call: HighlightRule,
    pub new_grid: HighlightRule,
    pub new_dxcc: HighlightRule,
}

impl Default for HighlightSettings {
    fn default() -> Self {
        // Mockup 1's dark :root tokens (Edmund t612u); novelty uses
        // the same DX palette for grid and entity, distinguished by text.
        let rule = |enabled, bg: &str, fg: &str| HighlightRule {
            enabled,
            fg: fg.into(),
            bg: bg.into(),
        };
        Self {
            cq: rule(true, "#123326", "#86efac"),
            own_call: rule(true, "#3f1320", "#fda4af"),
            new_grid: rule(false, "#3a2710", "#fdba74"),
            new_dxcc: rule(false, "#3a2710", "#fdba74"),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ReportingSettings {
    #[serde(deserialize_with = "strict_bool")]
    pub qrz_upload: bool,
    pub psk_reporter: PskReporterSettings,
    pub wsjtx_udp: WsjtxUdpSettings,
}

/// Local WSJT-X UDP output for GridTracker, loggers and similar tools.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct WsjtxUdpSettings {
    #[serde(deserialize_with = "strict_bool")]
    pub enabled: bool,
    /// Numeric IPv4 or IPv6 unicast address, or an IPv4 multicast group.
    pub host: String,
    pub port: u16,
    pub client_id: String,
    /// IPv4 multicast time-to-live; 1 keeps datagrams on the local network.
    pub multicast_ttl: u8,
}

impl Default for WsjtxUdpSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            host: "127.0.0.1".into(),
            port: 2237,
            client_id: "TDIGI".into(),
            multicast_ttl: 1,
        }
    }
}

impl WsjtxUdpSettings {
    pub const MAX_CLIENT_ID: usize = 32;

    pub fn target(&self) -> Result<std::net::SocketAddr> {
        let ip = self
            .host
            .trim()
            .parse::<std::net::IpAddr>()
            .map_err(|_| "WSJT-X UDP host: enter a numeric IP address")?
            .to_canonical();
        if ip.is_unspecified() || (ip.is_ipv6() && ip.is_multicast()) {
            return Err("WSJT-X UDP host: use a unicast address or an IPv4 multicast group".into());
        }
        if self.port == 0 {
            return Err("WSJT-X UDP port: expected 1 to 65535".into());
        }
        Ok(std::net::SocketAddr::new(ip, self.port))
    }

    pub fn normalize_validate(&mut self) -> Result<()> {
        self.host = self.host.trim().to_owned();
        // Qt reads an initial U+FEFF as a byte-order mark in a UTF-8 client ID.
        self.client_id = self
            .client_id
            .trim_start_matches(|c: char| c.is_whitespace() || c == '\u{feff}')
            .trim_end()
            .to_owned();
        self.target()?;
        if self.client_id.is_empty()
            || self.client_id.chars().count() > Self::MAX_CLIENT_ID
            || self.client_id.chars().any(char::is_control)
        {
            return Err("WSJT-X UDP client ID: expected 1 to 32 characters".into());
        }
        if self.multicast_ttl == 0 {
            return Err("WSJT-X UDP multicast TTL: expected 1 to 255".into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PskReporterSettings {
    #[serde(deserialize_with = "strict_bool")]
    pub enabled: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub confirmed_call: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub confirmed_grid: String,
}

impl PskReporterSettings {
    pub fn eligible(&self, station: &StationSettings) -> bool {
        self.enabled
            && valid_call(&station.call)
            && valid_grid(&station.grid)
            && self.confirmed_call == station.call
            && self.confirmed_grid == station.grid
    }

    pub fn revoke(&mut self) {
        *self = Self::default();
    }
}

pub use crate::reporter::valid_call;

pub fn valid_grid(grid: &str) -> bool {
    crate::reporter::normalize_grid(grid).is_some()
}

fn canonical_grid(grid: &str) -> Result<String> {
    if grid.chars().any(char::is_control) {
        return Err("My Grid: invalid station text".into());
    }
    if grid.trim().is_empty() {
        return Ok(String::new());
    }
    crate::reporter::normalize_grid(grid)
        .ok_or_else(|| "My Grid: expected a four- or six-character Maidenhead locator".into())
}

fn text_field(value: &str, max: usize) -> bool {
    value.len() <= max && !value.chars().any(char::is_control)
}

fn luminance(hex: &str) -> Option<f64> {
    if hex.len() != 7
        || !hex.starts_with('#')
        || !hex.as_bytes()[1..].iter().all(u8::is_ascii_hexdigit)
    {
        return None;
    }
    let channel = |part: &str| -> Option<f64> {
        let s = f64::from(u8::from_str_radix(part, 16).ok()?) / 255.0;
        Some(if s <= 0.04045 {
            s / 12.92
        } else {
            ((s + 0.055) / 1.055).powf(2.4)
        })
    };
    Some(
        0.2126 * channel(&hex[1..3])?
            + 0.7152 * channel(&hex[3..5])?
            + 0.0722 * channel(&hex[5..7])?,
    )
}

impl HighlightRule {
    fn validate(&self) -> Result<()> {
        let a = luminance(&self.fg).ok_or("Colors: expected six-digit foreground hex")?;
        let b = luminance(&self.bg).ok_or("Colors: expected six-digit background hex")?;
        if (a.max(b) + 0.05) / (a.min(b) + 0.05) < 4.5 {
            return Err("Colors: text contrast must be at least 4.5:1".into());
        }
        Ok(())
    }
}

// V1 stores sparse overrides. Add new defaults by mode without rewriting saved rows.
// R3 inherited from bands.rs; R1/R2 FT8/FT4 dials from WS 3.2.0
// models/FrequencyList.cpp:73,106,109,154,157,189,194,236,240,272,275,280,286,290,293,298,304.
// Leave 60m unseeded outside R3: its country-specific allocations are not universal.
fn seeded_rows(region: u8, meters: u16) -> Vec<WorkingFrequency> {
    let Some(band) = bands::preset(meters) else {
        return vec![];
    };
    if region != 3 && (!matches!(region, 1 | 2) || meters == 60) {
        return vec![];
    }
    let ft4 = if region != 3 && meters == 80 {
        Some(3_575_000)
    } else {
        band.ft4_hz
    };
    let (rtty, olivia, psk31) = band.text_dials();
    [
        (Mode::Ft8, Some(band.ft8_hz)),
        (Mode::Ft4, ft4),
        (
            Mode::Cw,
            (region == 3).then_some(band.cw_hz - bands::CW_AUDIO_HZ),
        ),
        (Mode::Js8, band.js8_hz),
        (Mode::Rtty, Some(rtty)),
        (Mode::Psk31, Some(psk31)),
        (Mode::Olivia, Some(olivia)),
    ]
    .into_iter()
    .filter_map(|(mode, dial)| {
        Some(WorkingFrequency {
            region,
            meters,
            mode,
            dial_hz: dial?,
            enabled: true,
        })
    })
    .collect()
}

// Bounds for the supported band in each region, not a country-specific TX allocation.
// R1: https://www.iaru-r1.org/wp-content/uploads/2021/06/hf_r1_bandplan.pdf (2020).
// R2: https://www.iaru-r2.org/wp-content/uploads/2020/02/IARU-Region-2-Band-plan.pdf (September 2020).
// Keep uncertain country-specific 60m bounds out of R1/R2 entirely.
fn band_bounds(region: u8, meters: u16) -> Option<(i64, i64)> {
    let band = bands::preset(meters)?;
    match (region, meters) {
        (3, _) => Some((band.low_hz, band.high_hz)),
        (1 | 2, 60) => None,
        (1, 160) => Some((1_810_000, 2_000_000)),
        (2, 160) => Some((1_800_000, 2_000_000)),
        (1, 80) => Some((3_500_000, 3_800_000)),
        (2, 80) => Some((3_500_000, 4_000_000)),
        (1, 40) => Some((7_000_000, 7_200_000)),
        (2, 40) => Some((7_000_000, 7_300_000)),
        (1 | 2, 30) => Some((10_100_000, 10_150_000)),
        (1 | 2, 20) => Some((14_000_000, 14_350_000)),
        (1 | 2, 17) => Some((18_068_000, 18_168_000)),
        (1 | 2, 15) => Some((21_000_000, 21_450_000)),
        (1 | 2, 12) => Some((24_890_000, 24_990_000)),
        (1 | 2, 10) => Some((28_000_000, 29_700_000)),
        _ => None,
    }
}

pub fn transmit_band_allowed(region: u8, dial_hz: i64, offset_hz: u16) -> bool {
    // Reserve the entire digital passband, including all waveform tones.
    let margin = i64::from(offset_hz) + 200;
    let (Some(low_edge), Some(high)) = (dial_hz.checked_sub(margin), dial_hz.checked_add(margin))
    else {
        return false;
    };
    bands::PRESETS.iter().any(|band| {
        band.meters != 60
            && band_bounds(region, band.meters)
                .is_some_and(|(low, upper)| low_edge >= low && high <= upper)
    })
}

/// Retain only the inputs needed to replan at the negotiated rate, including
/// the original helper availability. Never reload the profile during startup.
#[derive(Clone, Debug)]
pub(crate) struct KiwiPreset {
    meters: u16,
    primary_rate: u32,
    cuts: (i32, i32),
    focus: Option<Mode>,
    extra_foci: Vec<Mode>,
    active_dials_only: bool,
    rows: Vec<WorkingFrequency>,
    js8: bool,
    hidden_modes: Vec<Mode>,
}

impl KiwiPreset {
    fn slices(
        &self,
        id: usize,
        rate: u32,
        preferred: &[Slice],
    ) -> Result<Option<(i64, Vec<Slice>)>> {
        let focus = if id == 0 {
            self.focus
        } else {
            Some(
                *self
                    .extra_foci
                    .get(id - 1)
                    .ok_or("Choose a mode for each receiver slice.")?,
            )
        };
        let meters = self.meters;
        let rows = &self.rows;
        let js8 = self.js8;
        crate::source::validate_rate(rate)?;
        let band = bands::preset(meters).ok_or("Unknown band preset")?;
        let dial = |mode, fallback| {
            // A one-session band change tunes active dials. A saved secondary
            // still needs its original focus to anchor the required passband.
            if self.active_dials_only && Some(mode) != focus && self.hidden_modes.contains(&mode) {
                return None;
            }
            match rows.iter().find(|row| row.mode == mode) {
                Some(row) => row.enabled.then_some(row.dial_hz),
                None => fallback,
            }
        };
        let ft8 = dial(Mode::Ft8, None);
        let ft4 = dial(Mode::Ft4, None);
        let js = dial(Mode::Js8, band.js8_hz);
        let focus = focus
            .or_else(|| ft8.map(|_| Mode::Ft8))
            .unwrap_or(Mode::Ft4);
        let mut digital = [
            (Mode::Ft8, ft8, "ft8", "jt9"),
            (Mode::Ft4, ft4, "ft4", "jt9"),
            (Mode::Js8, js, "js8", "js8call"),
        ];
        if focus == Mode::Js8 && !js8 {
            return Err(
                "JS8Call needs the js8 and tdigi-js8-text helpers. Install both and restart TDIGI."
                    .into(),
            );
        }
        let (cut_low, cut_high) = self.passband(rate);
        let cannot_fit = || {
            format!(
                "The KiwiSDR filter cannot fit {focus}. Widen the filter cuts or choose another mode."
            )
        };
        if !digital.iter().any(|entry| entry.0 == focus) {
            // Use the CW search window and the tuned text receivers' tones.
            let (name, fallback, audio_low, audio_high) = match focus {
                Mode::Cw => ("cw", band.cw_hz - bands::CW_AUDIO_HZ, 350, 1_100),
                Mode::Rtty => ("rtty", band.text_dials().0, 1_415, 1_585),
                Mode::Olivia => ("olivia", band.text_dials().1, 1_250, 1_750),
                Mode::Psk31 => ("psk31", band.text_dials().2, 1_500, 1_500),
                _ => return Err(NO_KIWI_DIAL.into()),
            };
            let Some(dial) = dial(focus, Some(fallback)) else {
                return Ok(None);
            };
            let min_offset = cut_low - audio_low;
            let max_offset = cut_high - audio_high;
            if min_offset > max_offset {
                return Err(cannot_fit().into());
            }
            let offset_hz = 0_i64.clamp(min_offset, max_offset);
            crate::slice::validate_channel(rate, offset_hz)?;
            return Ok(Some((
                dial - offset_hz,
                vec![Slice {
                    name: name.into(),
                    mode: focus,
                    decoder: name.into(),
                    offset_hz,
                }],
            )));
        }
        let Some(primary) = digital
            .iter()
            .find(|entry| entry.0 == focus)
            .and_then(|entry| entry.1)
        else {
            return Ok(None);
        };
        let width = |mode| if mode == Mode::Js8 { 2000 } else { 3000 };
        let bandwidth = cut_high - cut_low;
        if width(focus) > bandwidth {
            return Err(cannot_fit().into());
        }
        let mut low = primary;
        let mut high = primary + width(focus);
        // The saved focus fixes the required passband. Give visible decoders
        // first choice of space, then keep inactive dials if they still fit.
        let mut candidates = digital.each_mut();
        candidates.sort_by_key(|(mode, ..)| {
            (
                self.hidden_modes.contains(mode) || (*mode == Mode::Js8 && !js8),
                !preferred.iter().any(|slice| slice.mode == *mode),
            )
        });
        for (mode, dial, ..) in candidates {
            let Some(freq) = *dial else { continue };
            let next_low = low.min(freq);
            let next_high = high.max(freq + width(*mode));
            if next_high - next_low > bandwidth {
                *dial = None;
                continue;
            }
            low = next_low;
            high = next_high;
        }
        // Every center from high - cut_high to low - cut_low fits the selected RF span.
        let center = (high - cut_high).midpoint(low - cut_low);
        let mut slices = Vec::new();
        for (mode, freq, name, decoder) in digital {
            let Some(freq) = freq else { continue };
            if mode != Mode::Js8 || js8 {
                crate::slice::validate_channel(rate, freq - center)?;
                slices.push(Slice {
                    name: name.into(),
                    mode,
                    decoder: decoder.into(),
                    offset_hz: freq - center,
                });
            }
        }
        slices.sort_by_key(|slice| slice.mode != focus);
        Ok(Some((center, slices)))
    }

    fn passband(&self, rate: u32) -> (i64, i64) {
        let edge = crate::source::kiwi::filter_edge(rate);
        let (low, high) = self.cuts;
        if crate::source::kiwi::rate_dependent_cuts(low, high) {
            (-edge + 500, edge - 500)
        } else {
            (
                i64::from(low).max(-edge) + 500,
                i64::from(high).min(edge) - 500,
            )
        }
    }

    pub(crate) fn retain_modes(
        &mut self,
        extras: &[crate::source::multi_kiwi::KiwiSliceConfig],
        enabled: impl Fn(Mode) -> bool,
    ) {
        self.extra_foci = self
            .extra_foci
            .iter()
            .zip(extras)
            .filter_map(|(focus, extra)| (!extra.slices.is_empty()).then_some(*focus))
            .collect();
        // A wider receiver can bring back a digital companion absent at the requested rate.
        for mode in [Mode::Ft8, Mode::Ft4, Mode::Js8] {
            if !enabled(mode) && !self.hidden_modes.contains(&mode) {
                self.hidden_modes.push(mode);
            }
        }
    }

    fn negotiated(
        &self,
        id: usize,
        rate: u32,
        requested: &[Slice],
        jt9: &Path,
    ) -> Result<(i64, Vec<Slice>)> {
        let (center, mut slices) = self.slices(id, rate, requested)?.ok_or(NO_KIWI_DIAL)?;
        slices.retain(|slice| {
            !self
                .hidden_modes
                .iter()
                .any(|&hidden| DecodeSettings::hides(hidden, slice.mode))
        });
        // A newly available FT companion must not make a JS8-only receiver
        // depend on jt9. Keep required FT slices so setup reports a missing decoder.
        if !requested.iter().any(|s| s.mode.is_jt9())
            && slices.iter().any(|s| s.mode.is_jt9())
            && slices.iter().any(|s| !s.mode.is_jt9())
            && crate::decoder::resolve_executable(jt9).is_err()
        {
            slices.retain(|s| !s.mode.is_jt9());
        }
        Ok((center, slices))
    }

    pub(crate) fn apply(
        &self,
        id: usize,
        source: &mut dyn crate::source::IqSource,
        requested: &[Slice],
        jt9: &Path,
        cancel: &crate::Cancel,
    ) -> Result<Vec<Slice>> {
        let info = source.info();
        let (mut center, mut slices) = self.negotiated(id, info.rate_hz, requested, jt9)?;
        // A restored JS8 companion may only fit after the handshake, so its
        // helpers were not necessarily checked when loading the profile.
        if !requested.iter().any(|s| s.mode.js8_speed().is_some())
            && slices.iter().any(|s| s.mode.js8_speed().is_some())
            && !crate::js8::available_cancellable(cancel)?
        {
            slices.retain(|s| s.mode.js8_speed().is_none());
        }
        if slices.is_empty() {
            return Err(config::NoEnabledSlices.into());
        }
        // A second SET discards confirmed IQ and needs a fresh acknowledgment.
        // Widening with no new active dial never requires that interruption.
        let requested_rate = if id == 0 { self.primary_rate } else { 12_000 };
        if info.rate_hz > requested_rate
            && slices.len() == requested.len()
            && slices.iter().zip(requested).all(|(new, old)| {
                old.mode == new.mode
                    && info.rf_center_hz.checked_add(old.offset_hz) == Some(center + new.offset_hz)
            })
        {
            center = info.rf_center_hz;
            for (new, old) in slices.iter_mut().zip(requested) {
                new.offset_hz = old.offset_hz;
            }
        }
        config::validate_slices(&slices, info.rate_hz, center)?;
        if center != info.rf_center_hz {
            source.set_rx_center(center, cancel)?;
        }
        Ok(slices)
    }
}

impl Settings {
    fn parse_versioned(input: &str) -> Result<Option<Self>> {
        match version(input)? {
            Some(VERSION) => Ok(Some(parse_yaml(input)?)),
            Some(_) => Err("unsupported settings version".into()),
            None => Ok(None),
        }
    }

    pub fn parse(input: &str) -> Result<Self> {
        Self::parse_cancellable(input, &Cancel::new())
    }

    pub(crate) fn parse_cancellable(input: &str, cancel: &Cancel) -> Result<Self> {
        let mut document = Self::parse_document(input)?;
        document.normalize_validate_cancellable(cancel)?;
        Ok(document)
    }

    fn parse_document(input: &str) -> Result<Self> {
        match Self::parse_versioned(input)? {
            Some(document) => Ok(document),
            None => Ok(Self::from_config(config::parse_legacy_config(input)?)),
        }
    }

    pub(crate) fn parse_runtime(
        input: &str,
        cancel: &Cancel,
        enabled: &dyn Fn(Mode) -> bool,
    ) -> Result<Config> {
        let Some(mut document) = Self::parse_versioned(input)? else {
            return config::parse_legacy_config(input);
        };
        // Resolve once, while each extra's first slice still holds its saved focus.
        let mut config = document
            .normalize_and_resolve(cancel, enabled)?
            .ok_or("expected a receive source")?;
        config.retain_modes(|mode| document.decode.visible(mode))?;
        Ok(config)
    }

    /// Inspect a desktop profile without resolving a receive plan, which can probe JS8 helpers.
    pub fn load_working_frequencies(path: &Path) -> Result<Vec<EffectiveWorkingFrequency>> {
        let mut document = Self::parse_versioned(&config::read_file(path)?)?
            .ok_or("unsupported settings version")?;
        document.normalize_validate_document()?;
        document.validate_rows()?;
        let region = document.station.iaru_region;
        let mut rows = Vec::new();
        for band in bands::PRESETS {
            for row in document.effective_rows(region, band.meters) {
                rows.push(EffectiveWorkingFrequency {
                    visible: document.decode.visible(row.mode),
                    overridden: document.working_frequencies.contains(&row),
                    row,
                });
            }
        }
        Ok(rows)
    }

    pub fn load(path: &Path, owned: bool) -> Result<Self> {
        Self::load_cancellable(path, owned, &Cancel::new())
    }

    pub fn load_cancellable(path: &Path, owned: bool, cancel: &Cancel) -> Result<Self> {
        let mut settings = Self::parse_cancellable(&config::read_file(path)?, cancel)?;
        settings.rebase_path(path)?;
        if !owned {
            settings.cluster = Default::default();
            settings.reporting.psk_reporter.revoke();
            settings.reporting.wsjtx_udp.enabled = false;
            settings.reporting.qrz_upload = false;
            settings.transmit = TransmitSettings::default();
            settings.decode.fallback_path = None;
            settings.imported_config = Some(std::path::absolute(path)?);
        }
        Ok(settings)
    }

    /// Migrate the pre-versioned desktop's owned last-receiver.json. Its newer
    /// wrapper carries the already-applied config and trusted local decoder path.
    /// This is deliberately distinct from the YAML config loader.
    pub fn load_legacy_desktop(path: &Path) -> Result<Self> {
        Self::parse_legacy_desktop(path, &config::read_file(path)?)
    }

    fn parse_legacy_desktop(path: &Path, input: &str) -> Result<Self> {
        #[derive(Deserialize)]
        #[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
        enum SliceLayout {
            BandPreset {
                meters: u16,
            },
            #[serde(deserialize_with = "deserialize_empty_variant")]
            YamlImport,
            #[serde(deserialize_with = "deserialize_empty_variant")]
            UserEdit,
        }
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct SavedReceiver {
            #[serde(default)]
            version: u32,
            slice_layout: Option<SliceLayout>,
            config: Config,
            path: Option<PathBuf>,
            decoder_fallback: Option<PathBuf>,
        }
        let mut settings = match serde_json::from_str::<SavedReceiver>(input) {
            Ok(mut saved) => {
                let preset = match (saved.version, saved.slice_layout) {
                    (0, None) => None,
                    (1 | 2, Some(SliceLayout::BandPreset { meters })) => Some(meters),
                    (1 | 2, Some(SliceLayout::YamlImport | SliceLayout::UserEdit)) => None,
                    (1 | 2, None) => return Err("Missing saved slice layout".into()),
                    _ => return Err("Unsupported saved receiver version".into()),
                };
                if saved.version < 2
                    && saved.path.is_none()
                    && (saved.version == 0 || preset.is_some())
                {
                    Self::upgrade_legacy_preset(&mut saved.config, preset);
                }
                let mut settings = Self::from_config(saved.config);
                settings.decode.fallback_path = saved.decoder_fallback;
                settings.imported_config = saved.path;
                settings
            }
            Err(wrapper_error) => match serde_json::from_str::<Config>(input) {
                Ok(mut config) => {
                    Self::upgrade_legacy_preset(&mut config, None);
                    Self::from_config(config)
                }
                Err(legacy_error) => {
                    // The layout that parsed furthest usually has the most useful location.
                    let error = std::cmp::max_by_key(wrapper_error, legacy_error, |e| {
                        (e.line(), e.column())
                    });
                    return Err(format!(
                        "Invalid saved receiver at line {}, column {}",
                        error.line(),
                        error.column()
                    )
                    .into());
                }
            },
        };
        settings.normalize_validate()?;
        let import_path = settings
            .imported_config
            .clone()
            .unwrap_or_else(|| path.to_owned());
        settings.rebase_path(&import_path)?;
        Ok(settings)
    }

    fn upgrade_legacy_preset(config: &mut Config, meters: Option<u16>) {
        if !config.source.is_live() {
            return;
        }
        let (rate, center) = config.source.rate_and_center();
        for band in bands::PRESETS
            .iter()
            .filter(|band| meters.is_none_or(|m| m == band.meters))
        {
            let slices: Vec<_> = band
                .slices()
                .filter_map(|preset| {
                    let mode = match preset.mode {
                        "FT8" => Mode::Ft8,
                        "FT4" => Mode::Ft4,
                        "CW" => Mode::Cw,
                        _ => return None,
                    };
                    let offset_hz = (band.center_hz + preset.offset_hz).checked_sub(center)?;
                    (mode == Mode::Ft8 || crate::slice::validate_channel(rate, offset_hz).is_ok())
                        .then(|| Slice {
                            name: preset.name.into(),
                            mode,
                            decoder: preset.decoder.into(),
                            offset_hz,
                        })
                })
                .collect();
            let previous: Vec<_> = slices
                .iter()
                .filter(|slice| slice.mode != Mode::Cw)
                .collect();
            if config.slices.len() == previous.len()
                && config.slices.iter().zip(previous).all(|(old, expected)| {
                    old.name == expected.name
                        && old.mode == expected.mode
                        && old.decoder == expected.decoder
                        && old.offset_hz == expected.offset_hz
                })
            {
                config.slices = slices;
                break;
            }
        }
    }

    fn rebase_path(&mut self, path: &Path) -> Result<()> {
        if let Some(Source::File { path: iq, .. }) = &mut self.source {
            *iq = std::path::absolute(path.parent().unwrap_or(Path::new(".")).join(&*iq))?;
        }
        Ok(())
    }

    pub fn from_config(config: Config) -> Self {
        let mut settings = Self::default();
        if let Some(station) = &config._station {
            settings.station.call = station._call.clone();
            settings.station.tz = station._tz.clone();
        }
        settings.replace_runtime(config);
        settings
    }

    pub fn replace_runtime(&mut self, config: Config) {
        self.source = Some(config.source);
        self.receive_plan = Some(ReceivePlan::Explicit {
            slices: config.slices,
        });
        self.decode.depth = config.depth;
    }

    pub fn effective_rows(&self, region: u8, meters: u16) -> Vec<WorkingFrequency> {
        let mut rows = seeded_rows(region, meters);
        for row in self
            .working_frequencies
            .iter()
            .filter(|r| r.region == region && r.meters == meters)
        {
            if let Some(seed) = rows.iter_mut().find(|r| r.mode == row.mode) {
                *seed = row.clone();
            } else {
                rows.push(row.clone());
            }
        }
        rows.sort_by_key(|r| match r.mode {
            Mode::Ft8 => 0,
            Mode::Ft4 => 1,
            Mode::Cw => 2,
            _ => 3,
        });
        rows
    }

    pub fn set_band(&mut self, source: Source, meters: u16) -> Result<()> {
        self.set_band_mode(source, meters, None)
    }

    pub fn set_band_mode(
        &mut self,
        source: Source,
        meters: u16,
        focus: Option<Mode>,
    ) -> Result<()> {
        let mut next = self.clone();
        if !source.is_live() {
            return Err("Band presets require a live source".into());
        }
        next.receive_plan = Some(if matches!(source, Source::WebSdr { .. }) {
            ReceivePlan::Kiwi { meters, focus }
        } else if focus.is_some() {
            return Err("Mode tuning requires a KiwiSDR source.".into());
        } else {
            ReceivePlan::Band { meters }
        });
        next.source = Some(source);
        next.normalize_validate()?;
        *self = next;
        Ok(())
    }

    fn kiwi_preset(
        &self,
        meters: u16,
        focus: Option<Mode>,
        primary_rate: u32,
        js8: bool,
        active: impl Fn(Mode) -> bool,
    ) -> KiwiPreset {
        let cuts = match self.source {
            Some(Source::WebSdr {
                low_cut_hz,
                high_cut_hz,
                ..
            }) => (low_cut_hz, high_cut_hz),
            _ => (-5_000, 5_000),
        };
        KiwiPreset {
            meters,
            primary_rate,
            active_dials_only: false,
            focus,
            extra_foci: Vec::new(),
            rows: self.effective_rows(self.station.iaru_region, meters),
            js8,
            cuts,
            hidden_modes: [Mode::Ft8, Mode::Ft4, Mode::Js8]
                .into_iter()
                .filter(|mode| !active(*mode))
                .collect(),
        }
    }

    /// Validate the station region, all working frequencies and the IQ rate before planning.
    pub fn kiwi_slices(
        &self,
        meters: u16,
        focus: Option<Mode>,
        rate: u32,
        js8: bool,
    ) -> Result<(i64, Vec<Slice>)> {
        self.validate_rows()?;
        self.kiwi_preset(meters, focus, rate, js8, |mode| self.decode.visible(mode))
            .slices(0, rate, &[])?
            .ok_or_else(|| NO_KIWI_DIAL.into())
    }

    pub fn runtime(&self) -> Result<Config> {
        self.runtime_cancellable(&Cancel::new())
    }

    pub fn runtime_cancellable(&self, cancel: &Cancel) -> Result<Config> {
        let mut config =
            self.resolve_plan(cancel, &|_| true, &|mode| self.decode.visible(mode), None)?;
        config.retain_modes(|mode| self.decode.visible(mode))?;
        Ok(config)
    }

    pub(crate) fn runtime_with_mode_overrides(
        input: &str,
        cancel: &Cancel,
        visibility: impl Fn(Mode) -> Option<bool>,
    ) -> Result<Config> {
        let enabled = |mode| visibility(mode) != Some(false);
        let Some(mut document) = Self::parse_versioned(input)? else {
            let mut config = config::parse_legacy_config(input)?;
            config::validate(&config, config.source.is_live())?;
            config.retain_modes(enabled)?;
            return Ok(config);
        };
        // Validate permission for the saved receivers before selecting a subset.
        document.normalize_and_resolve(cancel, &enabled)?;
        document.session_runtime(cancel, visibility, None)
    }

    /// Resolve one live profile and confirm this invocation's receiver identity
    /// against the same file contents. No permission or antenna is imported.
    pub fn load_for_spotting(
        path: &Path,
        call: &str,
        grid: &str,
        band: Option<bands::BandPreset>,
        cancel: &Cancel,
        visibility: impl Fn(Mode) -> Option<bool>,
    ) -> Result<(Config, crate::reporter::Receiver)> {
        let mut settings = config::read_file(path)
            .and_then(|input| Self::parse_document(&input))
            .map_err(|_| "PSK Reporter requires a readable, valid settings profile")?;
        // Check before plan resolution can remove hidden secondary receivers.
        match &settings.source {
            // Radio audio alone cannot verify the sideband used for spot frequencies.
            Some(Source::Soapy { .. }) => {}
            Some(Source::WebSdr { extra_slices, .. }) if extra_slices.is_empty() => {}
            _ => {
                return Err("PSK Reporter requires one SoapySDR or KiwiSDR receiver".into());
            }
        }
        if !valid_call(call) || !valid_grid(grid) {
            return Err("PSK Reporter requires a valid receiving-site callsign and locator".into());
        }
        settings.reporting.psk_reporter = PskReporterSettings {
            enabled: true,
            confirmed_call: call.into(),
            confirmed_grid: grid.into(),
        };
        settings.normalize_and_resolve(cancel, &|mode| visibility(mode) != Some(false))?;
        let config = settings.session_runtime(cancel, visibility, band)?;
        let confirmed = settings.reporting.psk_reporter;
        Ok((
            config,
            crate::reporter::Receiver {
                call: confirmed.confirmed_call,
                grid: confirmed.confirmed_grid,
                antenna: String::new(),
            },
        ))
    }

    /// Validate the whole saved profile, including consent for receivers the
    /// session will filter out. Keep the original secondary tuning references.
    pub fn load_band_session(
        path: &Path,
        band: bands::BandPreset,
        cancel: &Cancel,
        visibility: impl Fn(Mode) -> Option<bool>,
    ) -> Result<Config> {
        let mut settings = Self::parse_document(&config::read_file(path)?)?;
        settings.normalize_and_resolve(cancel, &|mode| visibility(mode) != Some(false))?;
        settings.runtime_on_band(band, cancel, visibility)
    }

    /// Select a band for this session without updating the saved settings.
    pub fn runtime_on_band(
        &self,
        band: bands::BandPreset,
        cancel: &Cancel,
        visibility: impl Fn(Mode) -> Option<bool>,
    ) -> Result<Config> {
        self.session_runtime(cancel, visibility, Some(band))
    }

    fn select_band(source: &mut Source, band: bands::BandPreset) -> Result<ReceivePlan> {
        let meters = band.meters;
        Ok(match source {
            Source::File { .. } => return Err("Band presets require a live source".into()),
            Source::Ic7760 { .. } => return Err(BAND_AUDIO_INPUT.into()),
            Source::Driver { driver, .. } if driver == "ic7760-iq" => {
                return Err("Tune Main on the IC-7760 and select a slice offset.".into());
            }
            Source::Driver { driver, .. } if matches!(driver.as_str(), "usbAudio" | "tci") => {
                return Err(BAND_AUDIO_INPUT.into());
            }
            Source::RtlTcp { freq_hz, .. }
            | Source::Soapy { freq_hz, .. }
            | Source::Driver { freq_hz, .. } => {
                *freq_hz = band.center_hz;
                ReceivePlan::Band { meters }
            }
            Source::WebSdr { .. } => ReceivePlan::Kiwi {
                meters,
                focus: None,
            },
        })
    }

    fn session_runtime(
        &self,
        cancel: &Cancel,
        visibility: impl Fn(Mode) -> Option<bool>,
        band: Option<bands::BandPreset>,
    ) -> Result<Config> {
        let enabled = |mode| visibility(mode) != Some(false);
        let visible = |mode| visibility(mode).unwrap_or_else(|| self.decode.visible(mode));
        let mut config = self.resolve_plan(cancel, &enabled, &visible, band)?;
        config.retain_modes(visible)?;
        let restored_js8 =
            |slice: &Slice| slice.mode.js8_speed().is_some() && !self.decode.visible(slice.mode);
        if (config.slices.iter().any(restored_js8)
            || matches!(&config.source, Source::WebSdr { extra_slices, .. }
                if extra_slices.iter().any(|extra| extra.slices.iter().any(restored_js8))))
            && !crate::js8::available_cancellable(cancel)?
        {
            return Err(
                "JS8Call needs the js8 and tdigi-js8-text helpers. Install both and restart TDIGI."
                    .into(),
            );
        }
        Ok(config)
    }

    fn resolve_plan(
        &self,
        cancel: &Cancel,
        enabled: &dyn Fn(Mode) -> bool,
        visible: &dyn Fn(Mode) -> bool,
        band: Option<bands::BandPreset>,
    ) -> Result<Config> {
        let mut source = self.source.clone().ok_or("expected a receive source")?;
        let selected = band
            .map(|band| Self::select_band(&mut source, band))
            .transpose()?;
        let plan = selected
            .as_ref()
            .or(self.receive_plan.as_ref())
            .ok_or("expected a receive plan")?;
        let (rate, center) = source.rate_and_center();
        let mut inactive = Vec::new();
        self.validate_rows()?;
        let mut kiwi_preset = None;
        let slices = match plan {
            ReceivePlan::Explicit { slices } => slices.clone(),
            ReceivePlan::Kiwi { meters, focus } => {
                let Source::WebSdr {
                    rate,
                    freq_hz,
                    extra_slices,
                    low_cut_hz,
                    high_cut_hz,
                    ..
                } = &mut source
                else {
                    return Err("Choose a KiwiSDR source for this plan.".into());
                };
                // A hidden JS8 focus still anchors the tuning, but never starts a decoder.
                let active = |mode| enabled(mode) && visible(mode);
                let include_js8 = !enabled(Mode::Js8)
                    || !self.decode.visible(Mode::Js8)
                    || crate::js8::available_cancellable(cancel)?;
                let mut preset = self.kiwi_preset(*meters, *focus, *rate, include_js8, active);
                preset.active_dials_only = selected.is_some();
                let explicit = selected.is_some()
                    && matches!(self.receive_plan, Some(ReceivePlan::Explicit { .. }));
                if explicit {
                    // Only explicit lists opt out as a unit. A generated
                    // receiver may gain a companion on the requested band.
                    extra_slices
                        .retain(|extra| extra.slices.iter().any(|slice| visible(slice.mode)));
                }
                let (center, slices) = preset.slices(0, *rate, &[])?.ok_or(NO_KIWI_DIAL)?;
                *freq_hz = center;
                for extra in extra_slices.iter_mut() {
                    let focus = extra
                        .slices
                        .first()
                        .ok_or("Choose a mode for each receiver slice.")?
                        .mode;
                    preset.extra_foci.push(focus);
                    let id = preset.extra_foci.len();
                    let mut target = preset.slices(id, 12_000, &[])?;
                    // An explicit list promotes a visible companion only if
                    // it still fits alongside the old focus on the new band.
                    if explicit
                        && !visible(focus)
                        && let Some((_, slices)) = &target
                        && let Some(first) = slices.iter().find(|s| visible(s.mode))
                    {
                        preset.extra_foci[id - 1] = first.mode;
                        target = preset.slices(id, 12_000, &[])?;
                    }
                    match target {
                        Some((center, slices)) => {
                            extra.center_hz = center;
                            extra.slices = slices;
                        }
                        // Keep the hidden focus without running companion slices from the old band.
                        None if !visible(focus) => extra.slices.truncate(1),
                        None => return Err(NO_KIWI_DIAL.into()),
                    }
                }
                // Only the default cuts expand with the negotiated sample rate.
                if crate::source::kiwi::rate_dependent_cuts(*low_cut_hz, *high_cut_hz) {
                    kiwi_preset = Some(Box::new(preset));
                }
                slices
            }
            ReceivePlan::Band { meters } => {
                if matches!(&source, Source::Driver { driver, .. } if driver == "ic7760-iq") {
                    return Err("Tune Main on the IC-7760 and select a slice offset.".into());
                }
                if !source.is_live() {
                    return Err("Band presets require a live source".into());
                }
                let mut rows = self.effective_rows(self.station.iaru_region, *meters);
                if source.requires_zero_offset() {
                    rows.retain(|row| row.dial_hz == center);
                    if rows.is_empty() {
                        return Err(
                            "Change frequency on the radio, then select the source again.".into(),
                        );
                    }
                }
                let mut slices = Vec::new();
                for row in rows.into_iter().filter(|row| visible(row.mode)) {
                    // Profiles that share a display name or dial still need separate state.
                    let (name, decoder) = match row.mode {
                        Mode::Ft8 => ("ft8", "jt9"),
                        Mode::Ft4 => ("ft4", "jt9"),
                        Mode::Cw => ("cw", "cw"),
                        Mode::Rtty => ("rtty", "rtty"),
                        Mode::Psk31 => ("psk31", "psk31"),
                        Mode::Olivia => ("olivia", "olivia"),
                        Mode::Olivia16 => ("olivia16", "olivia"),
                        Mode::Js8 => ("js8", "js8call"),
                        Mode::Js8Fast => ("js8-fast", "js8call"),
                        Mode::Js8Turbo => ("js8-turbo", "js8call"),
                        Mode::Js8Slow => ("js8-slow", "js8call"),
                    };
                    let slice = Slice {
                        name: name.into(),
                        mode: row.mode,
                        offset_hz: row
                            .dial_hz
                            .checked_sub(center)
                            .ok_or("dial frequency overflow")?,
                        decoder: decoder.into(),
                    };
                    let reason = if !row.enabled {
                        Some(InactiveReason::Disabled)
                    } else if !matches!(row.mode, Mode::Ft8 | Mode::Ft4 | Mode::Cw)
                        && !crate::radio::slice_usable(
                            center,
                            crate::radio::usable_half_width(rate),
                            crate::radio::RfFootprint {
                                low_hz: row.dial_hz,
                                high_hz: row.dial_hz + crate::slice::PASSBAND_HZ,
                            },
                        )
                    {
                        Some(InactiveReason::OutsideUsableSpan)
                    } else if row.mode.js8_speed().is_some()
                        && enabled(row.mode)
                        // An explicit CLI restore must report missing helpers in session_runtime.
                        && self.decode.visible(row.mode)
                        && !crate::js8::available_cancellable(cancel)?
                    {
                        Some(InactiveReason::MissingJs8Helpers)
                    } else {
                        None
                    };
                    if let Some(reason) = reason {
                        inactive.push((slice, reason));
                    } else {
                        slices.push(slice);
                    }
                }
                slices
            }
        };
        let slices: Vec<Slice> = slices
            .into_iter()
            .filter(|slice| visible(slice.mode))
            .collect();
        if slices.is_empty() {
            if inactive
                .iter()
                .any(|(_, reason)| matches!(reason, InactiveReason::MissingJs8Helpers))
            {
                return Err("JS8Call needs the js8 and tdigi-js8-text helpers. Install both and restart TDIGI.".into());
            }
            return Err("Enable at least one decoder mode used by this receive plan".into());
        }
        let mut config = Config::new(source, slices);
        config.kiwi_preset = kiwi_preset;
        config.inactive_slices = inactive;
        config.depth = self.decode.depth;
        config._station = Some(Station {
            _call: self.station.call.clone(),
            _tz: self.station.tz.clone(),
        });
        config::validate(&config, config.source.is_live())?;
        Ok(config)
    }

    pub fn normalize_validate(&mut self) -> Result<()> {
        self.normalize_validate_cancellable(&Cancel::new())
    }

    fn normalize_validate_cancellable(&mut self, cancel: &Cancel) -> Result<()> {
        if let Some(config) = self.normalize_and_resolve(cancel, &|_| true)?
            && matches!(self.receive_plan, Some(ReceivePlan::Kiwi { .. }))
        {
            self.source = Some(config.source);
        }
        Ok(())
    }

    fn normalize_and_resolve(
        &mut self,
        cancel: &Cancel,
        enabled: &dyn Fn(Mode) -> bool,
    ) -> Result<Option<Config>> {
        self.normalize_validate_document()?;
        if self.source.is_none() {
            self.validate_rows()?;
            return Ok(None);
        }
        self.resolve_plan(cancel, enabled, &|mode| self.decode.visible(mode), None)
            .map(Some)
    }

    fn normalize_validate_document(&mut self) -> Result<()> {
        if self.version != VERSION || !self.swl {
            return Err("unsupported settings version or non-SWL configuration".into());
        }
        if [
            Mode::Ft8,
            Mode::Ft4,
            Mode::Js8,
            Mode::Olivia,
            Mode::Rtty,
            Mode::Cw,
            Mode::Psk31,
        ]
        .iter()
        .all(|mode| !self.decode.visible(*mode))
        {
            return Err("Keep at least one decoder mode visible".into());
        }
        if !text_field(&self.station.call, 32) {
            return Err("My Call: invalid station text".into());
        }
        self.station.call = self.station.call.trim().to_ascii_uppercase();
        if self.cluster.enabled {
            self.cluster.login(&self.station.call)?;
        }
        self.station.grid = canonical_grid(&self.station.grid)?;
        if !text_field(&self.station.antenna, 128) || !text_field(&self.station.tz, 128) {
            return Err("Station Details: invalid antenna or time zone text".into());
        }
        if self
            .decode
            .fallback_path
            .as_ref()
            .is_some_and(|path| !path.is_absolute())
        {
            return Err("decoder fallback must be an absolute path".into());
        }
        if self
            .imported_config
            .as_ref()
            .is_some_and(|path| !path.is_absolute())
        {
            return Err("imported config path must be absolute".into());
        }
        self.reporting.wsjtx_udp.normalize_validate()?;
        if !text_field(&self.audio.listen_output, 1024) || self.audio.listen_output.is_empty() {
            return Err("Output: expected a device identifier".into());
        }
        if !text_field(&self.transmit.output_device, 1024)
            || !(100..=3000).contains(&self.transmit.offset_hz)
            || !self.transmit.level.is_finite()
            || !(0.0..=1.0).contains(&self.transmit.level)
            || self.transmit.level == 0.0
            || !(15..=60).contains(&self.transmit.watchdog_seconds)
        {
            return Err(crate::transmit::text::INVALID_SETTINGS.into());
        }
        match &self.transmit.ptt {
            Some(TransmitPtt::Rigctld { address } | TransmitPtt::Flrig { address })
                if address
                    .parse::<std::net::SocketAddr>()
                    .ok()
                    .is_none_or(|address| address.port() == 0 || address.ip().is_unspecified()) =>
            {
                return Err(crate::transmit::text::INVALID_PTT_ADDRESS.into());
            }
            Some(TransmitPtt::Serial { port, .. })
                if port.is_empty() || !text_field(port, 1024) =>
            {
                return Err(crate::transmit::text::INVALID_PTT_PORT.into());
            }
            Some(TransmitPtt::Serial { .. } | TransmitPtt::Vox) if self.transmit.enabled => {
                return Err(crate::transmit::text::PTT_UNAVAILABLE.into());
            }
            _ => {}
        }
        for rule in [
            &self.highlights.cq,
            &self.highlights.own_call,
            &self.highlights.new_grid,
            &self.highlights.new_dxcc,
        ] {
            rule.validate()?;
        }
        let consent = &mut self.reporting.psk_reporter;
        if consent.enabled {
            consent.confirmed_call = consent.confirmed_call.trim().to_ascii_uppercase();
            consent.confirmed_grid = canonical_grid(&consent.confirmed_grid)?;
            if !consent.eligible(&self.station) {
                return Err(
                    "PSK Reporter: valid My Call and My Grid and explicit confirmation required"
                        .into(),
                );
            }
        } else {
            consent.revoke();
        }
        if self.source.is_some() != self.receive_plan.is_some() {
            return Err("receive source and plan must both be present or absent".into());
        }
        Ok(())
    }

    fn validate_rows(&self) -> Result<()> {
        if !matches!(self.station.iaru_region, 1..=3) {
            return Err("IARU Region: expected 1, 2 or 3".into());
        }
        let mut seen = HashSet::new();
        for row in &self.working_frequencies {
            if !seen.insert((row.region, row.meters, row.mode)) {
                return Err("Working Frequencies: duplicate region/band/mode".into());
            }
            if band_bounds(row.region, row.meters)
                .is_none_or(|(low, high)| !(low..=high).contains(&row.dial_hz))
            {
                return Err(format!(
                    "Working Frequencies: {} m {} dial is outside the supported band",
                    row.meters, row.mode
                )
                .into());
            }
        }
        Ok(())
    }
}

// strict_booleans restricts spelling, but a typed bool still coerces quoted
// text. Request the actual scalar type so that a string cannot grant consent.
pub(crate) fn strict_bool<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> std::result::Result<bool, D::Error> {
    struct Visitor;
    impl serde::de::Visitor<'_> for Visitor {
        type Value = bool;
        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("a YAML boolean (true or false)")
        }
        fn visit_bool<E: serde::de::Error>(self, value: bool) -> std::result::Result<bool, E> {
            Ok(value)
        }
    }
    d.deserialize_any(Visitor)
}

pub(crate) fn parse_yaml<T: serde::de::DeserializeOwned>(input: &str) -> Result<T> {
    let mut options = serde_saphyr::Options::default();
    options.strict_booleans = true;
    options.with_snippet = false;
    serde_saphyr::from_str_with_options(input, options).map_err(|error| {
        // Even without snippets, the parser's own message can quote an
        // arbitrary value, key or tag. Only schema literals may be displayed.
        use serde_saphyr::Error::*;
        let reason = match &error {
            SerdeUnknownField { .. } => "Unknown field".to_owned(),
            SerdeMissingField { field, .. } => format!("Missing required field '{field}'"),
            DuplicateMappingKey { .. } => "Duplicate field".into(),
            MultipleDocuments { .. } => "Expected one settings document".into(),
            Message { msg, .. } if msg == config::GAIN_HINT => config::GAIN_HINT.into(),
            Message { msg, .. } if msg == "SWL must be true" => "SWL must be true".into(),
            SerdeInvalidType { expected, .. } if expected == "an integer settings version" => {
                "Expected an integer settings version".into()
            }
            SerdeInvalidType { expected, .. } if expected == "the YAML boolean true" => {
                "SWL must be true".into()
            }
            InvalidBooleanStrict { .. } => "Expected true or false".into(),
            InvalidScalar { .. }
            | SerdeInvalidType { .. }
            | SerdeInvalidValue { .. }
            | SerdeUnknownVariant { .. }
            | NonFiniteFloat { .. } => "Invalid setting value".into(),
            _ => "Invalid settings YAML".into(),
        };
        match error.location() {
            Some(at) if at.line() > 0 && at.column() > 0 => {
                format!("{reason} at line {}, column {}", at.line(), at.column()).into()
            }
            _ => reason.into(),
        }
    })
}

// A missing version selects the legacy parser. A present null, string or float must not.
fn version(input: &str) -> Result<Option<u32>> {
    #[derive(Deserialize)]
    struct Probe {
        #[serde(default, deserialize_with = "strict_version")]
        version: Option<u32>,
    }
    fn strict_version<'de, D: serde::Deserializer<'de>>(
        d: D,
    ) -> std::result::Result<Option<u32>, D::Error> {
        struct Visitor;
        impl serde::de::Visitor<'_> for Visitor {
            type Value = Option<u32>;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("an integer settings version")
            }
            fn visit_u64<E: serde::de::Error>(self, v: u64) -> std::result::Result<Self::Value, E> {
                u32::try_from(v).map(Some).map_err(E::custom)
            }
            fn visit_i64<E: serde::de::Error>(self, v: i64) -> std::result::Result<Self::Value, E> {
                u32::try_from(v).map(Some).map_err(E::custom)
            }
        }
        d.deserialize_any(Visitor)
    }
    if input.len() > MAX_CONFIG_BYTES {
        return Err("config file exceeds size limit".into());
    }
    Ok(parse_yaml::<Probe>(input)?.version)
}

#[derive(Debug)]
pub struct DurabilityUncertain(String);

impl std::fmt::Display for DurabilityUncertain {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "config was replaced but directory sync failed; durability uncertain: {}",
            self.0
        )
    }
}
impl std::error::Error for DurabilityUncertain {}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum PersistStep {
    TempCreate,
    Write,
    FileSync,
    Replace,
    #[cfg(unix)]
    DirectorySync,
}

/// A desktop can migrate from the legacy receiver to YAML, never the reverse.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum DesktopDocument {
    LegacyReceiver,
    Yaml,
}

/// Tracks the bytes loaded under a stable sibling lock so a second desktop cannot
/// overwrite a more recent profile. The fingerprint is the exact bounded document bytes.
pub struct SettingsFile {
    pub settings: Settings,
    path: PathBuf,
    loaded: Option<String>,
    legacy: Option<String>,
}

struct SettingsLock(fs::File);

impl SettingsLock {
    fn acquire(file: fs::File) -> Result<Self> {
        file.try_lock()
            .map_err(|e| format!("config is locked by another writer: {e}"))?;
        Ok(Self(file))
    }
}

impl Drop for SettingsLock {
    fn drop(&mut self) {
        // A decoder subprocess can fork while the lock is held. Explicitly
        // unlock the shared file description instead of waiting for every
        // inherited descriptor to close at exec.
        let _ = self.0.unlock();
    }
}

impl SettingsFile {
    pub fn desktop_document(&self) -> Option<DesktopDocument> {
        if self.loaded.is_some() {
            Some(DesktopDocument::Yaml)
        } else {
            self.legacy
                .as_ref()
                .map(|_| DesktopDocument::LegacyReceiver)
        }
    }

    /// Load the owned desktop profile, migrating its trusted predecessor in memory.
    /// Callers importing an arbitrary file must use `Settings::load(path, false)`.
    pub fn load_desktop(path: &Path, previous: Option<DesktopDocument>) -> Result<Self> {
        let mut file = Self::load(path)?;
        // Use the same snapshot as save's conflict check, even if YAML changes now.
        if file.loaded.is_some() {
            return Ok(file);
        }
        let legacy = path.with_file_name("last-receiver.json");
        if previous != Some(DesktopDocument::Yaml)
            && path.ends_with("config.yaml")
            && let Some(input) = read_optional(&legacy)?
        {
            file.settings = Settings::parse_legacy_desktop(&legacy, &input)?;
            file.legacy = Some(input);
        } else if previous.is_some() {
            return Err("No settings file to reload".into());
        }
        Ok(file)
    }

    pub fn load(path: &Path) -> Result<Self> {
        let loaded = read_optional(path)?;
        let mut settings = match &loaded {
            Some(input) => Settings::parse(input)?,
            None => Settings::default(),
        };
        // The old desktop picker default was a single 12 kHz receiver.
        if settings.imported_config.is_none()
            && let Some(Source::WebSdr {
                rate: 12_000,
                freq_hz: 14_074_000,
                low_cut_hz: -5000,
                high_cut_hz: 5000,
                extra_slices,
                ..
            }) = &settings.source
            && extra_slices.is_empty()
            && let Some(ReceivePlan::Explicit { slices }) = &settings.receive_plan
            && matches!(slices.as_slice(), [slice] if slice.mode == Mode::Ft8 && slice.offset_hz == 0 && slice.name == "ft8")
            && settings
                .effective_rows(settings.station.iaru_region, 20)
                .iter()
                .any(|row| row.mode == Mode::Ft8 && row.enabled && row.dial_hz == 14_074_000)
        {
            settings.receive_plan = Some(ReceivePlan::Kiwi {
                meters: 20,
                focus: None,
            });
            settings.normalize_validate()?;
        }
        settings.rebase_path(path)?;
        Ok(Self {
            settings,
            path: path.into(),
            loaded,
            legacy: None,
        })
    }

    pub fn save(&mut self, candidate: Settings) -> Result<()> {
        self.save_attempt(candidate, |_| Ok(()))
    }

    fn save_attempt(
        &mut self,
        mut candidate: Settings,
        mut before: impl FnMut(PersistStep) -> std::io::Result<()>,
    ) -> Result<()> {
        candidate.normalize_validate()?;
        candidate.rebase_path(&self.path)?;
        let parent = self
            .path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        fs::create_dir_all(parent)?;
        let mut lock_name = self.path.as_os_str().to_owned();
        lock_name.push(".lock");
        let lock = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(lock_name)?;
        let _lock = SettingsLock::acquire(lock)?;
        if read_optional(&self.path)? != self.loaded
            || (self.legacy.is_some()
                && read_optional(&self.path.with_file_name("last-receiver.json"))? != self.legacy)
        {
            return Err("config changed on disk; reload settings before applying".into());
        }
        let serialized = serde_saphyr::to_string(&candidate)?;
        if serialized.len() > MAX_CONFIG_BYTES {
            return Err("config file exceeds size limit".into());
        }
        before(PersistStep::TempCreate)?;
        let mut temp = tempfile::NamedTempFile::new_in(parent)?;
        before(PersistStep::Write)?;
        temp.write_all(serialized.as_bytes())?;
        temp.flush()?;
        before(PersistStep::FileSync)?;
        temp.as_file().sync_all()?;
        before(PersistStep::Replace)?;
        // tempfile::persist is MoveFileExW(MOVEFILE_REPLACE_EXISTING) and returns
        // ERROR_ACCESS_DENIED while any handle has the destination open, including
        // a reader that shared delete. std::fs::rename falls back to
        // FileRenameInfoEx with POSIX semantics: the open reader keeps the old
        // bytes, and the next open sees this document. A holder that did not
        // share delete still denies the replace.
        publish_tempfile(temp, &self.path)?;
        self.loaded = Some(serialized);
        self.legacy = None;
        self.settings = candidate;
        #[cfg(unix)]
        if let Err(error) = before(PersistStep::DirectorySync)
            .and_then(|()| fs::File::open(parent))
            .and_then(|directory| directory.sync_all())
        {
            // The rename has happened. Retain its fingerprint unless reread proves
            // it was replaced again; do not treat an unrelated file as our own.
            let detail = match read_optional(&self.path) {
                Ok(bytes) if bytes == self.loaded => error.to_string(),
                Ok(_) => format!("{error}; profile changed after replacement"),
                Err(reread) => format!("{error}; could not reread profile: {reread}"),
            };
            return Err(DurabilityUncertain(detail).into());
        }
        Ok(())
    }
}

fn publish_tempfile(temp: tempfile::NamedTempFile, dest: &Path) -> std::io::Result<()> {
    // keep() clears FILE_ATTRIBUTE_TEMPORARY on Windows. persist() would rename
    // that away and then refuse an open destination.
    let staging = temp.into_temp_path().keep()?;
    if let Err(error) = retry_staging_operation(|| fs::rename(&staging, dest)) {
        retry_staging_operation(|| match fs::remove_file(&staging) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            result => result,
        })?;
        return Err(error);
    }
    Ok(())
}

fn retry_staging_operation(operation: impl Fn() -> std::io::Result<()>) -> std::io::Result<()> {
    // Antivirus and indexers can briefly hold either path without sharing delete.
    #[cfg(windows)]
    for _ in 1..8 {
        match operation() {
            // ERROR_ACCESS_DENIED or ERROR_SHARING_VIOLATION.
            Err(error) if matches!(error.raw_os_error(), Some(5 | 32)) => {
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            result => return result,
        }
    }
    operation()
}

fn read_optional(path: &Path) -> Result<Option<String>> {
    match config::read_file(path) {
        Ok(input) => Ok(Some(input)),
        Err(error)
            if error
                .downcast_ref::<std::io::Error>()
                .is_some_and(|e| e.kind() == std::io::ErrorKind::NotFound) =>
        {
            Ok(None)
        }
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn highlight_defaults_match_mockup_dark_palette() {
        let mockup = include_str!("../../../docs/mockups/tdigi-1-contest.html");
        let root = mockup
            .split(":root{")
            .nth(1)
            .unwrap()
            .split('}')
            .next()
            .unwrap();
        let value = |token: &str| {
            root.split(';')
                .find_map(|item| item.trim().strip_prefix(token))
                .unwrap()
        };
        let defaults = HighlightSettings::default();
        for (rule, bg, fg) in [
            (&defaults.cq, "--cqbg:", "--cqfg:"),
            (&defaults.own_call, "--ownbg:", "--ownfg:"),
            (&defaults.new_grid, "--dxbg:", "--dxfg:"),
            (&defaults.new_dxcc, "--dxbg:", "--dxfg:"),
        ] {
            assert_eq!(rule.bg, value(bg));
            assert_eq!(rule.fg, value(fg));
            rule.validate().unwrap();
        }
    }

    use super::*;
    use crate::source::multi_kiwi::KiwiSliceConfig;
    const RTL_YAML: &str = include_str!("../../../examples/m1-rtl-tcp.yaml");
    const SOAPY_YAML: &str = include_str!("../../../examples/m2-soapy.yaml");
    const REPLAY_YAML: &str = include_str!("../../../examples/m1-file.yaml");

    fn encoded(settings: &Settings) -> String {
        serde_saphyr::to_string(settings).unwrap()
    }

    #[test]
    fn transmit_and_automatic_sequencing_are_independently_disabled_by_default() {
        let previous_profile = Settings::parse("version: 1\nswl: true\n").unwrap();
        assert!(!previous_profile.transmit.enabled);
        assert!(!previous_profile.transmit.auto_sequence);
        let configured =
            Settings::parse("version: 1\nswl: true\ntransmit: {enabled: true}\n").unwrap();
        assert!(configured.transmit.enabled);
        assert!(!configured.transmit.auto_sequence);
        let roundtrip = Settings::parse(&encoded(&configured)).unwrap();
        assert_eq!(roundtrip.transmit, configured.transmit);
    }

    #[test]
    fn tx_passband_and_watchdog_are_bounded() {
        assert!(transmit_band_allowed(3, 14_074_000, 1500));
        assert!(!transmit_band_allowed(3, 14_349_000, 1500));
        assert!(!transmit_band_allowed(3, 14_001_000, 1500));
        assert!(!transmit_band_allowed(3, 6_000_000, 1500));
        assert!(!transmit_band_allowed(0, 14_074_000, 1500));
        let mut settings = Settings::default();
        settings.transmit.watchdog_seconds = 14;
        assert!(settings.normalize_validate().is_err());
        settings.transmit.watchdog_seconds = 15;
        assert!(settings.normalize_validate().is_ok());
        settings.transmit.enabled = true;
        settings.transmit.ptt = Some(TransmitPtt::Vox);
        assert!(settings.normalize_validate().is_err());
        settings.transmit.ptt = Some(TransmitPtt::Serial {
            port: "test".into(),
            line: SerialPttLine::Rts,
        });
        assert!(settings.normalize_validate().is_err());
    }

    #[test]
    fn flrig_ptt_defaults_and_validates_address() {
        let mut settings = Settings::default();
        settings.transmit.ptt = Some(serde_json::from_str(r#"{"kind":"flrig"}"#).unwrap());
        assert_eq!(
            settings.transmit.ptt,
            Some(TransmitPtt::Flrig {
                address: "127.0.0.1:12345".into()
            })
        );
        settings.normalize_validate().unwrap();
        assert_eq!(
            Settings::parse(&encoded(&settings)).unwrap().transmit,
            settings.transmit
        );
        settings.transmit.ptt = Some(TransmitPtt::Flrig {
            address: "127.0.0.1:0".into(),
        });
        assert!(settings.normalize_validate().is_err());
    }

    #[test]
    fn transmit_device_settings_are_validated_and_round_trip() {
        let mut settings = Settings::default();
        assert!(settings.transmit.output_device.is_empty());
        assert!(settings.transmit.ptt.is_none());
        settings.transmit.output_device = "usb-audio-id".into();
        settings.transmit.ptt = Some(TransmitPtt::Rigctld {
            address: "127.0.0.1:4532".into(),
        });
        settings.transmit.parity = TransmitParity::Odd;
        settings.normalize_validate().unwrap();
        assert_eq!(
            Settings::parse(&encoded(&settings)).unwrap().transmit,
            settings.transmit
        );
        for invalid in [0.0, -0.1, 1.1, f32::NAN, f32::INFINITY] {
            let mut copy = settings.clone();
            copy.transmit.level = invalid;
            assert!(copy.normalize_validate().is_err());
        }
        settings.transmit.ptt = Some(TransmitPtt::Rigctld {
            address: "not-an-address".into(),
        });
        assert!(settings.normalize_validate().is_err());
        settings.transmit.ptt = Some(TransmitPtt::Rigctld {
            address: "127.0.0.1:0".into(),
        });
        assert!(settings.normalize_validate().is_err());
        settings.transmit.ptt = Some(TransmitPtt::Serial {
            port: "".into(),
            line: SerialPttLine::Rts,
        });
        assert!(settings.normalize_validate().is_err());
    }

    #[test]
    fn g90_ptt_defaults_to_cat_and_round_trips_rts_without_enabling_tx() {
        let yaml = "version: 1\nswl: true\ntransmit:\n  ptt:\n    kind: xiegu-g90\n";
        for (suffix, rts) in [("", false), ("    rts: true\n", true)] {
            let settings = Settings::parse(&format!("{yaml}{suffix}")).unwrap();
            assert_eq!(settings.transmit.ptt, Some(TransmitPtt::XieguG90 { rts }));
            assert!(!settings.transmit.enabled);
            assert_eq!(
                Settings::parse(&encoded(&settings)).unwrap().transmit,
                settings.transmit
            );
        }
        assert!(Settings::parse(&format!("{yaml}    port: COM1\n")).is_err());
        assert!(Settings::parse(&format!("{yaml}    rts: 1\n")).is_err());
    }

    fn unit_ptt_kinds() -> [(&'static str, TransmitPtt); 6] {
        [
            ("ic7760", TransmitPtt::Ic7760),
            ("ic705", TransmitPtt::Ic705),
            ("openhpsdr", TransmitPtt::Openhpsdr),
            ("tci", TransmitPtt::Tci),
            ("smartsdr", TransmitPtt::Smartsdr),
            ("vox", TransmitPtt::Vox),
        ]
    }

    #[test]
    fn ptt_unit_variants_reject_stray_fields() {
        for (kind, ptt) in unit_ptt_kinds() {
            let yaml = format!("version: 1\nswl: true\ntransmit:\n  ptt:\n    kind: {kind}\n");
            let settings = Settings::parse(&yaml).unwrap();
            assert_eq!(settings.transmit.ptt, Some(ptt));
            assert_eq!(
                Settings::parse(&encoded(&settings)).unwrap().transmit,
                settings.transmit
            );
            assert!(
                Settings::parse(&format!("{yaml}    port: fixture\n")).is_err(),
                "{kind} accepted a stray port"
            );
        }
    }

    #[test]
    fn ptt_unit_variants_remain_strict_in_desktop_json() {
        use serde_json::json;
        for (kind, expected) in unit_ptt_kinds() {
            let payload = json!({
                "version": 1,
                "swl": true,
                "transmit": { "ptt": { "kind": kind } }
            });
            let settings = serde_json::from_value::<Settings>(payload).unwrap();
            assert_eq!(settings.transmit.ptt, Some(expected));
            let mut draft = serde_json::to_value(&settings).unwrap();
            assert_eq!(draft["transmit"]["ptt"], json!({ "kind": kind }));
            assert_eq!(
                serde_json::from_value::<Settings>(draft.clone())
                    .unwrap()
                    .transmit,
                settings.transmit
            );
            draft["transmit"]["ptt"]["port"] = json!("fixture");
            assert!(
                serde_json::from_value::<Settings>(draft).is_err(),
                "{kind} accepted an unused port"
            );
        }
    }

    #[test]
    fn profile_diagnostics_omit_values_keys_and_nearby_yaml() {
        for (input, line) in [
            ("version: PRIVATE_VERSION\nswl: true", 1),
            (
                "version: 1\nswl: true\nstation: {antenna: PRIVATE_ANTENNA, typo: 1}",
                3,
            ),
            ("version: 1\nswl: true\nstation: {PRIVATE_KEY: 42}", 3),
            ("swl: true\nsource: {type: PRIVATE_VARIANT}", 2),
            (
                "swl: true\nsource: {type: rtl_tcp, password: PRIVATE_PASSWORD}",
                2,
            ),
            ("version: 1\nswl: true\nstation: [PRIVATE_TEXT", 3),
            ("version: 1\nswl: true\nPRIVATE_KEY: 1\nPRIVATE_KEY: 2", 4),
        ] {
            let cli = config::parse_config(input).unwrap_err();
            let desktop = Settings::parse(input).unwrap_err();
            for error in [cli, desktop] {
                let message = error.to_string();
                assert!(!message.contains("PRIVATE"), "{message}");
                assert!(!format!("{error:?}").contains("PRIVATE"));
                assert!(
                    message.contains(&format!("line {line}, column ")),
                    "{message}"
                );
                assert_eq!(message.lines().count(), 1);
            }
        }
    }

    #[test]
    fn profile_diagnostics_keep_field_hints_and_validation() {
        let gain = SOAPY_YAML.replace("gain: auto", "gain: PRIVATE_GAIN");
        for (input, expected) in [
            (gain.as_str(), "gain must be auto, driver_default"),
            (
                "version: PRIVATE_VERSION\nswl: true",
                "an integer settings version",
            ),
            ("version: 1\nswl: true\nsource: {type: web_sdr}", "url"),
            ("version: 1\nswl: true\nswl: false", "Duplicate field"),
            ("version: 1\nswl: false", "SWL must be true"),
            ("version: 2\nswl: true", "unsupported settings version"),
            ("version: 1\nswl: true\nstation: {grid: ZZ99}", "My Grid"),
        ] {
            let message = Settings::parse(input).unwrap_err().to_string();
            assert!(message.contains(expected), "{message}");
            assert!(!message.contains("PRIVATE"), "{message}");
        }
    }

    #[test]
    fn profile_diagnostics_protect_legacy_json_during_migration() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("last-receiver.json");
        for original in [
            r#"{"PRIVATE_KEY":3}"#,
            r#"{"version":2,"config":{"swl":"PRIVATE_VALUE"}}"#,
            r#"{"swl":true,"source":{"type":"PRIVATE_RADIO"}}"#,
        ] {
            fs::write(&path, original).unwrap();
            let error = Settings::load_legacy_desktop(&path).unwrap_err();
            assert!(!error.to_string().contains("PRIVATE"), "{error}");
            assert!(error.to_string().contains("line 1"));
            assert_eq!(fs::read_to_string(&path).unwrap(), original);
        }
    }

    #[test]
    fn version_probe_is_strict_and_bad_documents_do_not_load() {
        let valid = "version: 1\nswl: true\n";
        assert!(Settings::parse(valid).is_ok());
        for version in [
            "0",
            "2",
            "1.0",
            "null",
            "true",
            "'1'",
            "\"1\"",
            "-1",
            "4294967296",
        ] {
            assert!(
                Settings::parse(&format!("version: {version}\nswl: true\n")).is_err(),
                "version {version} accepted"
            );
        }
        for tail in [
            "version: 1\n",
            "swl: false\n",
            "station: {call: K1ABC, call: W1AW}\n",
            "station: {grid: XZ22}\n",
            "station: {iaru_region: 0}\n",
            "decode: {depth: intense}\n",
            "reporting: {psk_reporter: {enabled: true}}\n",
            "radio: {ptt: true}\n",
            "source: {type: file\n",
        ] {
            assert!(
                Settings::parse(&format!("{valid}{tail}")).is_err(),
                "tail {tail} accepted"
            );
        }
        let row = seeded_rows(3, 20)[0].clone();
        let duplicate = Settings {
            working_frequencies: vec![row.clone(), row],
            ..Settings::default()
        };
        assert!(Settings::parse(&encoded(&duplicate)).is_err());
        assert!(Settings::parse(&"a".repeat(MAX_CONFIG_BYTES + 1)).is_err());
    }

    #[test]
    fn yaml_switches_require_boolean_scalars_in_an_otherwise_valid_profile() {
        let base = "version: 1\nswl: true\nstation: {call: K1ABC, grid: FN42}\n";
        for section in [
            "reporting: {psk_reporter: {enabled: VALUE, confirmed_call: K1ABC, confirmed_grid: FN42}}",
            "reporting: {wsjtx_udp: {enabled: VALUE}}",
            "reporting: {qrz_upload: VALUE}",
            "transmit: {enabled: VALUE}",
            "transmit: {auto_sequence: VALUE}",
            "working_frequencies: [{region: 3, meters: 20, mode: FT8, dial_hz: 14074000, enabled: VALUE}]",
            "highlights: {cq: {enabled: VALUE, fg: '#FFFFFF', bg: '#000000'}}",
            "decode: {columns: {call: VALUE}}",
            "decode: {columns: {entity: VALUE}}",
            "decode: {columns: {prefix: VALUE}}",
            "decode: {columns: {distance: VALUE}}",
            "decode: {columns: {bearing: VALUE}}",
        ] {
            let parse = |value: &str| {
                Settings::parse(&format!("{base}{}", section.replace("VALUE", value)))
            };
            for value in ["true", "false"] {
                let settings = parse(value).unwrap();
                if section.contains("psk_reporter") {
                    assert_eq!(
                        settings.reporting.psk_reporter.eligible(&settings.station),
                        value == "true"
                    );
                }
            }
            for bad in [
                "'true'",
                "\"false\"",
                "!!str true",
                "yes",
                "1",
                "null",
                "[]",
            ] {
                assert!(parse(bad).is_err(), "{section} accepted {bad}");
            }
        }
    }

    #[test]
    fn receiver_switches_reject_quoted_booleans() {
        let kiwi = r#"swl: true
source:
  type: web_sdr
  url: "ws://localhost:8073"
  rate: 12000
  freq_hz: 14074000
  opted_in: true
  allow_shared_receiver: false
slices: [{name: ft8, mode: FT8, offset_hz: 0, decoder: jt9}]
"#;
        for (input, field, value) in [
            (RTL_YAML, "bias_tee", "false"),
            (RTL_YAML, "invert", "false"),
            (kiwi, "opted_in", "true"),
            (kiwi, "allow_shared_receiver", "false"),
        ] {
            assert!(Settings::parse(input).is_ok());
            let quoted =
                input.replace(&format!("{field}: {value}"), &format!("{field}: '{value}'"));
            assert!(Settings::parse(&quoted).is_err(), "{field}");
        }
    }

    #[test]
    fn migrations_preserve_units_and_explicit_slice_order() {
        let rtl = RTL_YAML.replace("gain: auto", "gain: '197'");
        let soapy = SOAPY_YAML.replace("gain: auto", "gain: {manual_db: 19.7}");
        let replay = REPLAY_YAML.replace(
            "decoder: jt9}]",
            "decoder: jt9}, {name: second, mode: FT4, offset_hz: 30000, decoder: jt9}]",
        );
        for legacy in [&rtl, &soapy, &replay] {
            let old = config::parse_config(legacy).unwrap();
            let settings = Settings::parse(legacy).unwrap();
            assert!(matches!(
                settings.receive_plan,
                Some(ReceivePlan::Explicit { .. })
            ));
            assert_eq!(settings.station.call, "K0EDL");
            assert_eq!(settings.station.tz, "Asia/Singapore");
            assert_eq!(settings.station.iaru_region, 3);
            assert!(!settings.reporting.psk_reporter.enabled);
            let roundtrip = Settings::parse(&encoded(&settings))
                .unwrap()
                .runtime()
                .unwrap();
            assert_eq!(
                encoded(&Settings::from_config(old.clone())),
                encoded(&Settings::from_config(roundtrip))
            );
            let versioned = config::parse_config(&encoded(&settings)).unwrap();
            assert_eq!(old.slices.len(), versioned.slices.len());
            for (expected, actual) in old.slices.iter().zip(&versioned.slices) {
                assert_eq!(
                    (
                        &expected.name,
                        expected.mode,
                        expected.offset_hz,
                        &expected.decoder
                    ),
                    (&actual.name, actual.mode, actual.offset_hz, &actual.decoder)
                );
            }
        }
        let noncanonical = RTL_YAML.replace("K0EDL", "old station");
        assert_eq!(
            Settings::parse(&noncanonical).unwrap().station.call,
            "OLD STATION"
        );
    }

    #[test]
    fn old_desktop_json_is_a_strict_legacy_document() {
        let input = r#"{"station":null,"swl":true,"source":{"type":"soapy","driver":"rtlsdr","serial":"00000001","channel":0,"rate":2048000,"freq_hz":14050000,"gain":{"manual_db":19.7}},"slices":[{"name":"ft8","mode":"FT8","offset_hz":24000,"decoder":"jt9"}]}"#;
        let settings = Settings::parse(input).unwrap();
        assert!(settings.station.call.is_empty());
        let Some(Source::Soapy { serial, gain, .. }) = settings.source else {
            panic!("Soapy expected")
        };
        assert_eq!(serial, "00000001");
        assert_eq!(gain, config::SoapyGain::ManualDb(19.7));
    }

    #[test]
    fn desktop_json_wrapper_preserves_owned_fallback_and_import_provenance() {
        let dir = tempfile::tempdir().unwrap();
        let settings_path = dir.path().join("last-receiver.json");
        let imported = dir.path().join("import with spaces").join("example.yaml");
        let fallback = dir.path().join("local decoder");
        let config = config::parse_config(REPLAY_YAML).unwrap();
        fs::write(&settings_path, serde_json::to_string(&config).unwrap()).unwrap();
        let old = Settings::load_legacy_desktop(&settings_path).unwrap();
        assert!(old.decode.fallback_path.is_none());
        assert!(old.imported_config.is_none());
        let wrapped =
            serde_json::json!({"config": config, "path": imported, "decoder_fallback": fallback});
        fs::write(&settings_path, wrapped.to_string()).unwrap();
        assert!(Settings::parse(&wrapped.to_string()).is_err());
        let migrated = Settings::load_legacy_desktop(&settings_path).unwrap();
        assert_eq!(migrated.decode.fallback_path.as_ref(), Some(&fallback));
        assert_eq!(migrated.imported_config.as_ref(), Some(&imported));
        let Some(Source::File { path, .. }) = &migrated.source else {
            panic!("file expected")
        };
        assert_eq!(
            path,
            &std::path::absolute(imported.parent().unwrap().join("../demo-iq/sample.cf32"))
                .unwrap()
        );
        let roundtrip = Settings::parse(&encoded(&migrated)).unwrap();
        assert_eq!(roundtrip.decode.fallback_path.as_ref(), Some(&fallback));
        assert_eq!(roundtrip.imported_config.as_ref(), Some(&imported));
        let mut bad = wrapped.clone();
        bad["decoder_fallback"] = serde_json::json!("relative-jt9");
        fs::write(&settings_path, bad.to_string()).unwrap();
        assert!(Settings::load_legacy_desktop(&settings_path).is_err());
        let mut bad = wrapped.clone();
        bad["extra"] = serde_json::json!(true);
        fs::write(&settings_path, bad.to_string()).unwrap();
        assert!(Settings::load_legacy_desktop(&settings_path).is_err());
        let profile = dir.path().join("untrusted.yaml");
        fs::write(&profile, encoded(&migrated)).unwrap();
        let imported = Settings::load(&profile, false).unwrap();
        assert!(imported.decode.fallback_path.is_none());
        assert_eq!(imported.imported_config.as_ref(), Some(&profile));
        assert_eq!(
            Settings::load(&profile, true)
                .unwrap()
                .decode
                .fallback_path
                .as_ref(),
            Some(&fallback)
        );
    }

    #[test]
    fn first_yaml_save_checks_the_receiver_used_for_migration() {
        let dir = tempfile::tempdir().unwrap();
        let yaml = dir.path().join("config.yaml");
        let legacy = dir.path().join("last-receiver.json");
        let config = config::parse_config(REPLAY_YAML).unwrap();
        fs::write(&legacy, serde_json::to_vec(&config).unwrap()).unwrap();
        let mut first = SettingsFile::load_desktop(&yaml, None).unwrap();
        let mut newer = config;
        newer.slices[0].offset_hz = 25_000;
        let updated = serde_json::to_vec(&newer).unwrap();
        fs::write(&legacy, &updated).unwrap();
        let mut assert_stale = || {
            let error = first.save(first.settings.clone()).unwrap_err();
            assert!(error.to_string().contains("changed on disk"));
            assert!(!yaml.exists());
        };
        assert_stale();
        assert_eq!(fs::read(&legacy).unwrap(), updated);
        fs::remove_file(&legacy).unwrap();
        assert_stale();
        fs::write(&legacy, &updated).unwrap();
        let mut reloaded = SettingsFile::load_desktop(&yaml, first.desktop_document()).unwrap();
        reloaded.save(reloaded.settings.clone()).unwrap();
        assert_eq!(fs::read(&legacy).unwrap(), updated);
        fs::remove_file(&legacy).unwrap();
        reloaded.settings.station.call = "K1ABC".into();
        reloaded.save(reloaded.settings.clone()).unwrap();
        let saved = Settings::load(&yaml, true).unwrap();
        assert_eq!(saved.station.call, "K1ABC");
        let Some(ReceivePlan::Explicit { slices }) = saved.receive_plan else {
            panic!("missing migrated slices");
        };
        assert_eq!(slices[0].offset_hz, 25_000);
    }

    #[test]
    fn legacy_slice_layout_unit_variants_reject_stray_fields() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("last-receiver.json");
        let config = config::parse_config(REPLAY_YAML).unwrap();
        for version in [1, 2] {
            for kind in ["yaml_import", "user_edit"] {
                let mut saved = serde_json::json!({
                    "version": version, "slice_layout": {"kind": kind}, "config": config
                });
                fs::write(&path, saved.to_string()).unwrap();
                Settings::load_legacy_desktop(&path).unwrap();
                saved["slice_layout"]["meters"] = serde_json::json!(40);
                fs::write(&path, saved.to_string()).unwrap();
                assert!(
                    Settings::load_legacy_desktop(&path).is_err(),
                    "v{version} {kind} accepted stray meters"
                );
            }
        }
    }

    #[test]
    fn imported_replay_rebased_and_never_inherits_consent() {
        let dir = tempfile::tempdir().unwrap();
        let input_dir = dir.path().join("import with spaces");
        fs::create_dir(&input_dir).unwrap();
        let input = input_dir.join("source.yaml");
        let mut settings = Settings::parse(REPLAY_YAML).unwrap();
        settings.station.grid = "FN42hn".into();
        settings.reporting.psk_reporter = PskReporterSettings {
            enabled: true,
            confirmed_call: "K0EDL".into(),
            confirmed_grid: "FN42hn".into(),
        };
        settings.transmit.enabled = true;
        settings.transmit.auto_sequence = true;
        fs::write(&input, encoded(&settings)).unwrap();
        let imported = Settings::load(&input, false).unwrap();
        assert!(!imported.reporting.psk_reporter.enabled);
        assert_eq!(imported.transmit, TransmitSettings::default());
        assert!(Settings::load(&input, true).unwrap().transmit.enabled);
        assert!(
            Settings::load(&input, true)
                .unwrap()
                .reporting
                .psk_reporter
                .enabled
        );
        let Some(Source::File { path, .. }) = imported.source else {
            panic!("expected file source")
        };
        assert_eq!(
            path,
            std::path::absolute(input_dir.join("../demo-iq/sample.cf32")).unwrap()
        );
        assert!(path.is_absolute());
    }

    fn kiwi_with_cuts(low_cut_hz: i32, high_cut_hz: i32) -> Settings {
        Settings {
            source: Some(Source::WebSdr {
                url: "ws://primary.example".into(),
                extra_slices: Vec::new(),
                allow_shared_receiver: false,
                password: None,
                callsign: String::new(),
                rate: 12_000,
                freq_hz: 14_078_500,
                low_cut_hz,
                high_cut_hz,
                opted_in: true,
            }),
            receive_plan: Some(ReceivePlan::Kiwi {
                meters: 20,
                focus: None,
            }),
            ..Settings::default()
        }
    }

    #[test]
    fn kiwi_custom_cuts_fit_the_focus_before_companions() {
        use Mode::{Ft4, Ft8, Js8};
        let ft8 = (Ft8, 14_074_000);
        let ft4 = (Ft4, 14_080_000);
        let js8 = (Js8, 14_078_000);
        for (low, high, focus, center, expected) in [
            (0, 4_000, Ft8, 14_073_500, vec![ft8]),
            (-5_000, -1_000, Ft4, 14_084_500, vec![ft4]),
            (2_000, 5_000, Js8, 14_075_500, vec![js8]),
            (-3_500, 4_500, Ft8, 14_076_500, vec![ft8, js8]),
            (-3_500, 4_500, Ft4, 14_080_000, vec![ft4, js8]),
            (i32::MIN, i32::MAX, Ft8, 14_078_500, vec![ft8, ft4, js8]),
        ] {
            let (actual, slices) = kiwi_with_cuts(low, high)
                .kiwi_slices(20, Some(focus), 12_000, true)
                .unwrap();
            assert_eq!(actual, center, "{low}..{high} {focus}");
            let dials: Vec<_> = slices
                .iter()
                .map(|s| (s.mode, actual + s.offset_hz))
                .collect();
            assert_eq!(dials, expected, "{low}..{high} {focus}");
            for s in slices {
                let width = if s.mode == Js8 { 2_000 } else { 3_000 };
                assert!(s.offset_hz >= i64::from(low).max(-5_000) + 500);
                assert!(s.offset_hz + width <= i64::from(high).min(5_000) - 500);
                crate::slice::validate_channel(12_000, s.offset_hz).unwrap();
            }
        }
    }

    #[test]
    fn kiwi_custom_cuts_reject_an_impossible_focus_but_leave_explicit_slices_alone() {
        for (low, high) in [
            (0, 3_500),
            (0, 3_999),
            (1_001, i32::MAX),
            (i32::MIN, -1_001),
            (i32::MAX, i32::MIN),
        ] {
            let error = kiwi_with_cuts(low, high).runtime().unwrap_err().to_string();
            assert!(
                error.contains("KiwiSDR filter") && error.contains("FT8"),
                "{error}"
            );
        }
        let mut settings = kiwi_with_cuts(0, 3_500);
        settings.receive_plan = Some(ReceivePlan::Explicit {
            slices: vec![Slice {
                name: "manual".into(),
                mode: Mode::Ft8,
                decoder: "jt9".into(),
                offset_hz: -4_500,
            }],
        });
        let config = settings.runtime().unwrap();
        assert_eq!(config.source.rate_and_center(), (12_000, 14_078_500));
        assert_eq!(config.slices[0].name, "manual");
        assert_eq!(config.slices[0].offset_hz, -4_500);
    }

    #[test]
    fn kiwi_custom_cuts_preserve_the_rate_dependent_default_pair_only() {
        let defaults = kiwi_with_cuts(-5_000, 5_000);
        let fixed = kiwi_with_cuts(-5_000, 4_999);
        for rate in [12_000, 16_400, 16_450, 20_250, 24_000, 48_000, 3_200_000] {
            let (center, slices) = defaults.kiwi_slices(30, None, rate, true).unwrap();
            // The 13 kHz span from JS8 through FT4 first fits at 16,450 S/s.
            let wide = rate >= 16_450;
            assert_eq!(center, if wide { 10_136_500 } else { 10_139_500 });
            assert_eq!(slices.len(), if wide { 3 } else { 2 });
            assert_eq!(center + slices[0].offset_hz, 10_136_000);
            assert_eq!(center + slices[1].offset_hz, 10_140_000);
            let (without_js8, ft) = defaults.kiwi_slices(30, None, rate, false).unwrap();
            assert_eq!(without_js8, center);
            assert_eq!(ft.len(), 2);
            let (center, slices) = fixed.kiwi_slices(30, None, rate, true).unwrap();
            assert_eq!(center, 10_139_500);
            assert_eq!(slices.len(), 2);
        }
    }

    #[test]
    fn kiwi_custom_cuts_replan_the_primary_and_extras_at_their_own_rates() {
        use crate::source::multi_kiwi::MultiKiwiSource;
        let mut settings = Settings::parse(
            r#"
version: 1
swl: true
source:
  type: web_sdr
  url: ws://primary.example
  rate: 24000
  freq_hz: 14074000
  opted_in: true
  low_cut_hz: -6000
  high_cut_hz: 4000
  extra_slices:
    - url: ws://extra.example
      center_hz: 7047500
      slices: [{name: ft4, mode: FT4, decoder: jt9, offset_hz: 0}]
receive_plan: {kind: kiwi, meters: 20, focus: FT8}
working_frequencies:
  - {region: 3, meters: 20, mode: JS8, dial_hz: 14078000, enabled: false}
"#,
        )
        .unwrap();
        for (rate, center, offsets) in [
            (24_000, 14_079_500, vec![-5_500, 500]),
            (12_000, 14_076_000, vec![-2_000]),
        ] {
            let Some(Source::WebSdr {
                rate: primary_rate, ..
            }) = &mut settings.source
            else {
                panic!()
            };
            *primary_rate = rate;
            let config = settings.runtime().unwrap();
            let multi = MultiKiwiSource::from_config(&config.source, &config.slices).unwrap();
            let [primary, extra] = multi.plans() else {
                panic!()
            };
            for plan in [primary, extra] {
                assert_eq!(
                    (plan.receiver.low_cut_hz, plan.receiver.high_cut_hz),
                    (-6_000, 4_000)
                );
            }
            assert_eq!(primary.receiver.dial_hz, center);
            assert_eq!(
                primary
                    .slices
                    .iter()
                    .map(|s| s.offset_hz)
                    .collect::<Vec<_>>(),
                offsets
            );
            assert_eq!(center + primary.slices[0].offset_hz, 14_074_000);
            assert_eq!(extra.receiver.dial_hz, 14_082_000);
            assert_eq!(extra.slices.len(), 1);
            assert_eq!(extra.slices[0].mode, Mode::Ft4);
            assert_eq!(
                extra.receiver.dial_hz + extra.slices[0].offset_hz,
                14_080_000
            );
        }
        let Some(Source::WebSdr {
            rate,
            low_cut_hz,
            high_cut_hz,
            ..
        }) = &mut settings.source
        else {
            panic!()
        };
        // The 24 kHz primary can use the full 4.5 kHz, but the extra clips at +5 kHz.
        *rate = 24_000;
        *low_cut_hz = 1_500;
        *high_cut_hz = 6_000;
        let error = settings.runtime().unwrap_err().to_string();
        assert!(
            error.contains("KiwiSDR filter") && error.contains("FT4"),
            "{error}"
        );
    }

    #[test]
    fn kiwi_custom_cuts_keep_cw_and_text_tones_inside_the_filter() {
        let settings = kiwi_with_cuts(-3_500, -1_000);
        for (mode, dial, offset) in [
            (Mode::Cw, 14_059_300, -2_600),
            (Mode::Rtty, 14_083_000, -3_085),
            (Mode::Olivia, 14_107_000, -3_250),
            (Mode::Psk31, 14_070_000, -3_000),
        ] {
            let (center, slices) = settings.kiwi_slices(20, Some(mode), 12_000, false).unwrap();
            assert_eq!(slices[0].offset_hz, offset);
            assert_eq!(center + offset, dial);
        }
        // The CW tones would fit, but the USB converter cannot start above +2.5 kHz.
        assert!(
            kiwi_with_cuts(2_500, 5_000)
                .kiwi_slices(20, Some(Mode::Cw), 12_000, false)
                .is_err()
        );
    }

    #[test]
    fn explicit_multi_kiwi_plan_survives_save_and_reload() {
        fn assert_plan(settings: &Settings) {
            assert!(matches!(
                settings.receive_plan,
                Some(ReceivePlan::Explicit { .. })
            ));
            let runtime = settings.runtime().unwrap();
            assert_eq!(runtime.source.rate_and_center(), (12_000, 14_074_000));
            assert_eq!(runtime.slices.len(), 1);
            assert_eq!(runtime.slices[0].mode, Mode::Ft8);
            assert_eq!(runtime.slices[0].offset_hz, 0);
            let Source::WebSdr { extra_slices, .. } = runtime.source else {
                panic!("expected KiwiSDR")
            };
            let [extra] = extra_slices.as_slice() else {
                panic!("expected one extra receiver")
            };
            assert_eq!(extra.url, "ws://second.example:8073");
            assert_eq!(extra.center_hz, 14_030_000);
            assert_eq!(extra.slices.len(), 1);
            assert_eq!(extra.slices[0].name, "custom-cw");
            assert_eq!(extra.slices[0].mode, Mode::Cw);
            assert_eq!(extra.slices[0].offset_hz, 0);
        }

        let document = r#"version: 1
swl: true
source:
  type: web_sdr
  url: "ws://first.example:8073"
  rate: 12000
  freq_hz: 14074000
  opted_in: true
  extra_slices:
    - url: "ws://second.example:8073"
      center_hz: 14030000
      slices:
        - {name: custom-cw, mode: CW, offset_hz: 0, decoder: cw}
receive_plan:
  kind: explicit
  slices:
    - {name: ft8, mode: FT8, offset_hz: 0, decoder: jt9}
"#;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.yaml");
        let mut profile = SettingsFile::load(&path).unwrap();
        profile.save(Settings::parse(document).unwrap()).unwrap();
        let mut reloaded = SettingsFile::load(&path).unwrap();
        assert_plan(&reloaded.settings);
        reloaded.save(reloaded.settings.clone()).unwrap();
        assert_plan(&SettingsFile::load(&path).unwrap().settings);
    }

    #[test]
    fn only_owned_legacy_kiwi_defaults_gain_automatic_slices() {
        let path = tempfile::tempdir().unwrap();
        let file = path.path().join("config.yaml");
        let document = r#"version: 1
swl: true
source: {type: web_sdr, url: "ws://localhost:8073", rate: 12000, freq_hz: 14074000, opted_in: true}
receive_plan:
  kind: explicit
  slices:
    - {name: ft8, mode: FT8, offset_hz: 0, decoder: jt9}
"#;
        std::fs::write(&file, document).unwrap();
        let imported = Settings::load(&file, false).unwrap().runtime().unwrap();
        assert_eq!(imported.slices.len(), 1);
        let upgraded = SettingsFile::load(&file)
            .unwrap()
            .settings
            .runtime()
            .unwrap();
        assert_eq!(upgraded.source.rate_and_center(), (12000, 14_078_500));
        assert!(upgraded.slices.iter().any(|slice| slice.mode == Mode::Ft4));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), document);
        std::fs::write(&file, document.replace("14074000", "14076000")).unwrap();
        let custom = SettingsFile::load(&file)
            .unwrap()
            .settings
            .runtime()
            .unwrap();
        assert_eq!(custom.source.rate_and_center(), (12000, 14_076_000));
        assert_eq!(custom.slices.len(), 1);

        // The old picker always created a 12 kHz receiver. A different
        // rate came from an explicit edit, even on the default FT8 dial.
        for rate in [20_250, 24_000] {
            std::fs::write(&file, document.replace("12000", &rate.to_string())).unwrap();
            let mut profile = SettingsFile::load(&file).unwrap();
            let mut edited = profile.settings.clone();
            edited.station.antenna = "Dipole".into();
            profile.save(edited).unwrap();

            let saved = SettingsFile::load(&file).unwrap().settings;
            assert_eq!(saved.station.antenna, "Dipole");
            let runtime = saved.runtime().unwrap();
            assert_eq!(runtime.source.rate_and_center(), (rate, 14_074_000));
            assert!(matches!(
                saved.receive_plan,
                Some(ReceivePlan::Explicit { .. })
            ));
            assert_eq!(runtime.slices.len(), 1);
            assert_eq!(runtime.slices[0].mode, Mode::Ft8);
            assert_eq!(runtime.slices[0].offset_hz, 0);
        }
    }

    fn kiwi_pair(focus: Mode) -> Settings {
        let mut settings = Settings::default();
        let (center_hz, slices) = settings
            .kiwi_slices(20, Some(focus), 12_000, false)
            .unwrap();
        let source = Source::WebSdr {
            url: "ws://first.example:8073".into(),
            extra_slices: vec![KiwiSliceConfig {
                url: "wss://second.example".into(),
                center_hz,
                slices,
            }],
            allow_shared_receiver: false,
            password: None,
            callsign: String::new(),
            rate: 12_000,
            freq_hz: 14_074_000,
            low_cut_hz: -5000,
            high_cut_hz: 5000,
            opted_in: true,
        };
        settings.set_band(source, 20).unwrap();
        settings
    }

    fn kiwi_extras(source: &Source) -> &[KiwiSliceConfig] {
        let Source::WebSdr { extra_slices, .. } = source else {
            panic!("expected Kiwi source")
        };
        extra_slices
    }

    #[test]
    #[cfg(unix)]
    fn hidden_kiwi_js8_keeps_the_dials_without_running_helpers() {
        use std::{env, process::Command};
        const MARKER: &str = "TDIGI_TEST_KIWI_JS8_PROBE";
        let Some(marker) = env::var_os(MARKER) else {
            // Helper qualification is cached for the lifetime of the process.
            let dir = tempfile::tempdir().unwrap();
            let helper = dir.path().join("unavailable");
            crate::test_script::write(
                &helper,
                "#!/bin/sh\n: > \"$TDIGI_TEST_KIWI_JS8_PROBE\"\nexit 1\n",
            );
            let output = Command::new(env::current_exe().unwrap())
                .args([
                    "--exact",
                    "settings::tests::hidden_kiwi_js8_keeps_the_dials_without_running_helpers",
                ])
                .env(MARKER, dir.path().join("called"))
                .env("TDIGI_JS8_TEXT", &helper)
                .env("TDIGI_JS8", &helper)
                .output()
                .unwrap();
            assert!(output.status.success(), "{output:?}");
            assert!(String::from_utf8_lossy(&output.stdout).contains("1 passed"));
            return;
        };

        let settings = Settings::parse(
            r#"
version: 1
swl: true
source:
  type: web_sdr
  url: ws://first.example:8073
  rate: 12000
  freq_hz: 10134500
  opted_in: true
  extra_slices:
    - url: ws://second.example:8073
      center_hz: 10134500
      slices: [{name: js8, mode: JS8Call, decoder: js8call, offset_hz: -4500}]
receive_plan: {kind: kiwi, meters: 30, focus: JS8Call}
decode: {hidden_modes: [JS8Call]}
"#,
        )
        .unwrap();
        let dir = tempfile::tempdir().unwrap();
        let profile = dir.path().join("receiver.yaml");
        SettingsFile::load(&profile)
            .unwrap()
            .save(settings)
            .unwrap();
        let mut saved = SettingsFile::load(&profile).unwrap().settings;
        let extra = &kiwi_extras(saved.source.as_ref().unwrap())[0];
        assert_eq!(extra.slices[0].mode, Mode::Js8);
        assert_eq!(extra.center_hz + extra.slices[0].offset_hz, 10_130_000);

        let runtime = saved.runtime().unwrap();
        let extra = &kiwi_extras(&runtime.source)[0];
        for (center, slices) in [
            (runtime.source.rate_and_center().1, &runtime.slices),
            (extra.center_hz, &extra.slices),
        ] {
            assert_eq!(center, 10_134_500);
            assert_eq!(slices.len(), 1);
            assert_eq!(slices[0].mode, Mode::Ft8);
            assert_eq!(center + slices[0].offset_hz, 10_136_000);
        }
        assert!(!Path::new(&marker).exists());

        saved.decode.hidden_modes.clear();
        let error = saved.runtime().unwrap_err();
        assert!(error.to_string().contains("JS8Call needs"), "{error}");
        assert!(Path::new(&marker).is_file());
    }

    #[test]
    fn hidden_kiwi_receiver_survives_save_and_reload() {
        let mut settings = kiwi_pair(Mode::Cw);
        settings.decode.hidden_modes.push(Mode::Cw);
        settings.normalize_validate().unwrap();
        let hidden = settings.runtime().unwrap();
        assert!(kiwi_extras(&hidden.source).is_empty());
        assert_eq!(hidden.slices[0].mode, Mode::Ft8);

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("profile.yaml");
        SettingsFile::load(&path).unwrap().save(settings).unwrap();
        let mut reloaded = SettingsFile::load(&path).unwrap().settings;
        assert!(kiwi_extras(&reloaded.runtime().unwrap().source).is_empty());
        reloaded.decode.hidden_modes.clear();
        reloaded.normalize_validate().unwrap();
        let restored = reloaded.runtime().unwrap();
        let [extra] = kiwi_extras(&restored.source) else {
            panic!("expected the secondary receiver")
        };
        assert_eq!(extra.url, "wss://second.example");
        assert_eq!(extra.slices[0].mode, Mode::Cw);
        assert_eq!(extra.center_hz, 14_059_300);
    }

    #[test]
    fn hidden_kiwi_receiver_waits_for_a_band_with_an_enabled_dial() {
        let mut settings = kiwi_pair(Mode::Cw);
        settings.decode.hidden_modes.push(Mode::Cw);
        settings.working_frequencies.push(WorkingFrequency {
            region: 3,
            meters: 40,
            mode: Mode::Cw,
            dial_hz: 7_029_300,
            enabled: false,
        });
        settings
            .set_band(settings.source.clone().unwrap(), 40)
            .unwrap();
        let tuned = settings.runtime().unwrap();
        assert_eq!(
            tuned.source.rate_and_center().1 + tuned.slices[0].offset_hz,
            7_074_000
        );
        assert!(kiwi_extras(&tuned.source).is_empty());

        let mut saved = Settings::parse(&encoded(&settings)).unwrap();
        assert!(kiwi_extras(&saved.runtime().unwrap().source).is_empty());
        saved.decode.hidden_modes.clear();
        assert_eq!(
            saved.normalize_validate().unwrap_err().to_string(),
            NO_KIWI_DIAL
        );
        saved.decode.hidden_modes.push(Mode::Cw);
        saved.set_band(saved.source.clone().unwrap(), 20).unwrap();
        assert!(kiwi_extras(&saved.runtime().unwrap().source).is_empty());
        saved.decode.hidden_modes.clear();
        let restored = saved.runtime().unwrap();
        let extra = &kiwi_extras(&restored.source)[0];
        assert_eq!(extra.url, "wss://second.example");
        assert_eq!(extra.slices[0].mode, Mode::Cw);
        assert_eq!(extra.center_hz, 14_059_300);
    }

    #[test]
    fn missing_hidden_ft4_dial_keeps_the_old_ft8_slice_inactive() {
        let mut settings = kiwi_pair(Mode::Ft4);
        settings.decode.hidden_modes.push(Mode::Ft4);
        assert_eq!(
            kiwi_extras(&settings.runtime().unwrap().source)[0].slices[0].mode,
            Mode::Ft8
        );
        settings
            .set_band(settings.source.clone().unwrap(), 160)
            .unwrap();
        assert!(kiwi_extras(&settings.runtime().unwrap().source).is_empty());
        let Some(Source::WebSdr { extra_slices, .. }) = &mut settings.source else {
            unreachable!()
        };
        assert_eq!(extra_slices[0].slices[0].mode, Mode::Ft4);
        extra_slices[0].url = "wss://FIRST.example".into();
        assert!(settings.normalize_validate().is_err());
    }

    #[test]
    fn hidden_kiwi_focus_survives_a_band_change() {
        let mut settings = kiwi_pair(Mode::Ft4);
        settings.decode.hidden_modes.push(Mode::Ft4);
        settings.normalize_validate().unwrap();
        let hidden = settings.runtime().unwrap();
        assert_eq!(kiwi_extras(&hidden.source)[0].slices[0].mode, Mode::Ft8);
        settings.working_frequencies.push(WorkingFrequency {
            region: 3,
            meters: 40,
            mode: Mode::Ft4,
            dial_hz: 7_048_000,
            enabled: true,
        });
        settings
            .set_band(settings.source.clone().unwrap(), 40)
            .unwrap();
        let tuned = settings.runtime().unwrap();
        assert!(kiwi_extras(&tuned.source).is_empty());
        let saved = settings.source.as_ref().unwrap();
        assert_eq!(saved.rate_and_center(), tuned.source.rate_and_center());
        let extra = &kiwi_extras(saved)[0];
        assert_eq!(extra.center_hz + extra.slices[0].offset_hz, 7_048_000);
        settings.decode.hidden_modes.clear();
        let restored = settings.runtime().unwrap();
        let extra = &kiwi_extras(&restored.source)[0];
        assert_eq!(extra.slices[0].mode, Mode::Ft4);
        assert_eq!(extra.center_hz + extra.slices[0].offset_hz, 7_048_000);
    }

    #[test]
    fn a_visible_kiwi_secondary_cannot_replace_a_hidden_primary() {
        let mut settings = kiwi_pair(Mode::Ft4);
        settings.receive_plan = Some(ReceivePlan::Kiwi {
            meters: 20,
            focus: Some(Mode::Cw),
        });
        settings.decode.hidden_modes.push(Mode::Cw);
        assert!(settings.normalize_validate().is_err());
    }

    #[test]
    fn hiding_a_kiwi_receiver_does_not_bypass_shared_slot_consent() {
        let mut settings = kiwi_pair(Mode::Cw);
        let Some(Source::WebSdr { extra_slices, .. }) = &mut settings.source else {
            unreachable!()
        };
        extra_slices[0].url = "wss://FIRST.example".into();
        settings.decode.hidden_modes.push(Mode::Cw);
        assert!(settings.normalize_validate().is_err());
    }

    #[test]
    fn kiwi_companions_prefer_active_dials_without_moving_the_focus() {
        let mut settings = Settings::default();
        let dials = |(center, slices): (i64, Vec<Slice>)| {
            let dials = slices
                .into_iter()
                .map(|s| (s.mode, center + s.offset_hz))
                .collect::<Vec<_>>();
            (center, dials)
        };
        let ft8 = (Mode::Ft8, 3_573_000);
        let ft4 = (Mode::Ft4, 3_568_000);
        let js8 = (Mode::Js8, 3_578_000);
        let focus = Some(Mode::Ft8);
        assert_eq!(
            dials(settings.kiwi_slices(80, focus, 12_000, true).unwrap()),
            (3_572_000, vec![ft8, ft4])
        );
        let session_only = settings
            .kiwi_preset(80, focus, 12_000, true, |m| m != Mode::Ft4)
            .slices(0, 12_000, &[])
            .unwrap()
            .unwrap();
        assert_eq!(dials(session_only), (3_576_500, vec![ft8, js8]));
        settings.decode.hidden_modes.push(Mode::Ft4);
        assert_eq!(
            dials(settings.kiwi_slices(80, focus, 12_000, true).unwrap()),
            (3_576_500, vec![ft8, js8])
        );
        assert_eq!(
            dials(settings.kiwi_slices(80, None, 12_000, false).unwrap()),
            (3_572_000, vec![ft8, ft4])
        );
        assert_eq!(
            dials(settings.kiwi_slices(80, focus, 20_250, true).unwrap()),
            (3_574_000, vec![ft8, ft4, js8])
        );
        assert_eq!(
            dials(
                settings
                    .kiwi_slices(80, Some(Mode::Ft4), 12_000, true)
                    .unwrap()
            ),
            (3_572_000, vec![ft4, ft8])
        );
    }

    #[test]
    fn negotiated_kiwi_preset_leaves_explicit_and_edited_offsets_alone() {
        let mut config = config::parse_config(
            r#"version: 1
swl: true
source:
  type: web_sdr
  url: ws://first.example:8073
  rate: 12000
  freq_hz: 14074000
  opted_in: true
receive_plan: {kind: kiwi, meters: 20, focus: FT8}
decode: {hidden_modes: [JS8Call]}
"#,
        )
        .unwrap();
        assert!(config.kiwi_preset.is_some());
        let explicit = Settings::from_config(config.clone()).runtime().unwrap();
        assert!(explicit.kiwi_preset.is_none());

        config
            .apply_receiver(12_000, 14_078_000, -4_000, None)
            .unwrap();
        assert!(config.kiwi_preset.is_none());
        assert_eq!(config.slices[0].offset_hz, -4_000);
    }

    #[test]
    fn negotiated_kiwi_preset_keeps_the_first_mode_of_a_filtered_receiver() {
        let document = serde_json::json!({
            "version": 1, "swl": true, "station": {"iaru_region": 3},
            "source": {"type": "web_sdr", "url": "localhost:8073", "rate": 12_000,
                       "freq_hz": 14_074_000, "opted_in": true, "extra_slices": [{
                           "url": "secondary.invalid:8074", "center_hz": 14_080_000,
                           "slices": [{"name":"ft4","mode":"FT4","offset_hz":0,"decoder":"jt9"}]
                       }]},
            "receive_plan": {"kind": "kiwi", "meters": 20, "focus": "CW"},
            "decode": {"hidden_modes": ["FT4", "JS8Call"]}
        });
        let plan = config::parse_config(&document.to_string()).unwrap();
        let Source::WebSdr { extra_slices, .. } = plan.source else {
            unreachable!()
        };
        assert_eq!(extra_slices[0].slices.len(), 1);
        assert_eq!(extra_slices[0].slices[0].mode, Mode::Ft8);
        // The first dial anchors the next passband even when only its companion is visible.
        let (center, dials) = plan
            .kiwi_preset
            .unwrap()
            .slices(1, 20_250, &[])
            .unwrap()
            .unwrap();
        assert_eq!(center + dials[0].offset_hz, 14_080_000);
        assert_eq!(center + dials[1].offset_hz, 14_074_000);
    }

    #[test]
    fn negotiated_kiwi_preset_keeps_js8_when_disabled_ft4_becomes_wide_enough() {
        let mut settings = Settings::default();
        settings.working_frequencies.push(WorkingFrequency {
            region: 3,
            meters: 30,
            mode: Mode::Ft4,
            dial_hz: 10_146_000,
            enabled: true,
        });
        let mut preset = KiwiPreset {
            meters: 30,
            primary_rate: 12_000,
            active_dials_only: false,
            focus: Some(Mode::Ft8),
            extra_foci: vec![],
            cuts: (-5_000, 5_000),
            rows: settings.effective_rows(3, 30),
            js8: true,
            hidden_modes: vec![Mode::Ft4],
        };
        let (_, mut initial) = settings
            .kiwi_slices(30, preset.focus, 12_000, true)
            .unwrap();
        let executable = std::env::current_exe().unwrap();
        for hide_ft8 in [false, true] {
            if hide_ft8 {
                preset.hidden_modes.push(Mode::Ft8);
                initial.retain(|s| s.mode != Mode::Ft8);
            }
            let (center, planned) = preset.negotiated(0, 20_250, &initial, &executable).unwrap();
            let dials: Vec<_> = planned
                .iter()
                .map(|s| (s.mode, center + s.offset_hz))
                .collect();
            assert_eq!(dials.last(), Some(&(Mode::Js8, 10_130_000)));
            assert_eq!(dials.len(), if hide_ft8 { 1 } else { 2 });
            if !hide_ft8 {
                assert_eq!(dials[0], (Mode::Ft8, 10_136_000));
            }
        }
    }

    #[test]
    fn negotiated_kiwi_preset_can_add_ft4_without_making_jt9_mandatory_for_js8() {
        let settings = Settings::default();
        let preset = KiwiPreset {
            meters: 30,
            primary_rate: 12_000,
            active_dials_only: false,
            focus: Some(Mode::Js8),
            extra_foci: vec![],
            cuts: (-5_000, 5_000),
            rows: settings.effective_rows(3, 30),
            js8: true,
            hidden_modes: vec![Mode::Ft8],
        };
        let (_, mut initial) = settings
            .kiwi_slices(30, preset.focus, 12_000, true)
            .unwrap();
        initial.retain(|s| s.mode != Mode::Ft8);
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("absent-jt9");
        let (center, only) = preset.negotiated(0, 20_250, &initial, &missing).unwrap();
        assert_eq!(only.len(), 1);
        assert_eq!(
            (only[0].mode, center + only[0].offset_hz),
            (Mode::Js8, 10_130_000)
        );

        let executable = std::env::current_exe().unwrap();
        let (center, both) = preset.negotiated(0, 20_250, &initial, &executable).unwrap();
        assert_eq!(both.len(), 2);
        assert_eq!(
            (both[1].mode, center + both[1].offset_hz),
            (Mode::Ft4, 10_140_000)
        );
        let (_, required) = preset.negotiated(0, 20_250, &both, &missing).unwrap();
        assert!(required.iter().any(|s| s.mode == Mode::Ft4));
    }

    #[test]
    fn kiwi_passbands_follow_the_receiver_rate_and_working_frequencies() {
        let mut settings = Settings::default();
        let (center, slices) = settings.kiwi_slices(20, None, 12000, true).unwrap();
        assert_eq!(center, 14_078_500);
        assert_eq!(
            slices
                .iter()
                .map(|s| (s.mode, s.offset_hz))
                .collect::<Vec<_>>(),
            [(Mode::Ft8, -4500), (Mode::Ft4, 1500), (Mode::Js8, -500)]
        );
        for (meters, count) in [(12, 3), (17, 3), (15, 2), (10, 2), (40, 2), (30, 2)] {
            let (center, slices) = settings.kiwi_slices(meters, None, 12000, true).unwrap();
            assert_eq!(slices.len(), count, "{meters}m");
            for s in slices {
                assert!(
                    s.offset_hz >= -4500
                        && s.offset_hz + if s.mode == Mode::Js8 { 2000 } else { 3000 } <= 4500
                );
                crate::slice::validate_channel(12000, s.offset_hz).unwrap();
                assert!(center + s.offset_hz >= bands::preset(meters).unwrap().low_hz);
            }
        }
        let (_, wide) = settings.kiwi_slices(30, None, 20250, true).unwrap();
        assert_eq!(wide.len(), 3);
        for (mode, expected) in [
            (Mode::Cw, 14_059_300),
            (Mode::Olivia, 14_107_000),
            (Mode::Rtty, 14_083_000),
        ] {
            let (center, slices) = settings.kiwi_slices(20, Some(mode), 12000, false).unwrap();
            assert_eq!(center, expected);
            assert_eq!(slices[0].mode, mode);
        }
        assert!(
            settings
                .kiwi_slices(20, Some(Mode::Js8), 12000, false)
                .is_err()
        );
        let region = settings.station.iaru_region;
        settings.working_frequencies.push(WorkingFrequency {
            region,
            meters: 20,
            mode: Mode::Ft4,
            dial_hz: 14_080_000,
            enabled: false,
        });
        let (_, slices) = settings.kiwi_slices(20, None, 12000, false).unwrap();
        assert_eq!(slices.len(), 1);
        assert_eq!(slices[0].mode, Mode::Ft8);
        assert!(
            settings
                .kiwi_slices(20, Some(Mode::Ft4), 12000, true)
                .is_err()
        );
    }

    #[test]
    fn kiwi_slices_reject_invalid_planner_inputs() {
        let mut settings = Settings::default();
        for rate in [0, 11_950, 12_001, 3_200_050, u32::MAX] {
            for focus in [None, Some(Mode::Cw)] {
                assert!(
                    settings.kiwi_slices(20, focus, rate, false).is_err(),
                    "{rate} {focus:?}"
                );
            }
        }
        settings.replace_runtime(config::parse_config(RTL_YAML).unwrap());
        settings.runtime().unwrap();
        settings.station.iaru_region = 0;
        assert!(settings.runtime().is_err());
        assert!(
            settings
                .kiwi_slices(20, Some(Mode::Cw), 12_000, false)
                .is_err()
        );
    }

    fn kiwi_row(mode: Mode, dial_hz: i64) -> WorkingFrequency {
        WorkingFrequency {
            region: 3,
            meters: 20,
            mode,
            dial_hz,
            enabled: true,
        }
    }

    #[test]
    fn kiwi_slices_validate_all_overrides_before_selection() {
        let mut settings = Settings::default();
        for (focus, row) in [
            (None, kiwi_row(Mode::Ft8, i64::MAX)),
            (None, kiwi_row(Mode::Ft4, i64::MIN)),
            (None, kiwi_row(Mode::Js8, i64::MAX)),
            (None, kiwi_row(Mode::Js8Fast, i64::MIN)),
            (None, kiwi_row(Mode::Js8Slow, i64::MAX)),
            (None, kiwi_row(Mode::Js8Turbo, i64::MIN)),
            (None, kiwi_row(Mode::Olivia16, i64::MAX)),
            (Some(Mode::Olivia), kiwi_row(Mode::Olivia, i64::MIN)),
            (Some(Mode::Psk31), kiwi_row(Mode::Psk31, i64::MAX)),
            (Some(Mode::Cw), kiwi_row(Mode::Cw, 13_999_999)),
            (Some(Mode::Rtty), kiwi_row(Mode::Rtty, 14_350_001)),
            (
                None,
                WorkingFrequency {
                    region: 1,
                    meters: 80,
                    enabled: false,
                    ..kiwi_row(Mode::Ft8, 3_800_001)
                },
            ),
        ] {
            settings.working_frequencies = vec![row];
            assert!(
                settings.kiwi_slices(20, focus, 12_000, false).is_err(),
                "{:?}",
                settings.working_frequencies
            );
        }
        settings.working_frequencies = vec![
            kiwi_row(Mode::Ft8, 14_074_000),
            WorkingFrequency {
                enabled: false,
                ..kiwi_row(Mode::Ft8, 14_075_000)
            },
        ];
        assert!(settings.kiwi_slices(20, None, 12_000, false).is_err());
    }

    #[test]
    fn kiwi_slices_preserve_overridden_dials_and_focus() {
        let settings = Settings {
            working_frequencies: vec![
                kiwi_row(Mode::Ft8, 14_000_000),
                kiwi_row(Mode::Ft4, 14_006_000),
                kiwi_row(Mode::Js8, 14_004_000),
            ],
            ..Settings::default()
        };
        let (center, slices) = settings
            .kiwi_slices(20, Some(Mode::Ft4), 12_000, true)
            .unwrap();
        assert_eq!(center, 14_004_500);
        assert_eq!(
            slices
                .iter()
                .map(|s| (s.mode, center + s.offset_hz))
                .collect::<Vec<_>>(),
            [
                (Mode::Ft4, 14_006_000),
                (Mode::Ft8, 14_000_000),
                (Mode::Js8, 14_004_000)
            ]
        );
    }

    #[test]
    fn band_uses_the_full_usb_passband_at_the_receiver_edge() {
        let settings = Settings::parse(r#"version: 1
swl: true
source: {type: rtl_tcp, endpoint: "127.0.0.1:1", receiver_profile: tuner, rate: 240000, freq_hz: 13997000}
receive_plan: {kind: band, meters: 20}
decode: {hidden_modes: [JS8Call]}
working_frequencies:
  - {region: 3, meters: 20, mode: RTTY, dial_hz: 14101500, enabled: true}
  - {region: 3, meters: 20, mode: OLIVIA, dial_hz: 14101501, enabled: true}
"#).unwrap();
        let plan = settings.runtime().unwrap();
        assert!(
            plan.slices
                .iter()
                .any(|s| s.mode == Mode::Rtty && s.offset_hz == 104_500)
        );
        assert!(!plan.slices.iter().any(|s| s.mode == Mode::Olivia));
        assert!(
            matches!(plan.inactive_slices.as_slice(), [(slice, InactiveReason::OutsideUsableSpan)] if slice.mode == Mode::Olivia && slice.offset_hz == 104_501)
        );
    }

    #[test]
    fn band_plan_keeps_js8_profiles_distinct_at_the_same_dial() {
        let document = r#"
version: 1
swl: true
source: {type: rtl_tcp, endpoint: "127.0.0.1:1", receiver_profile: tuner, rate: 240000, freq_hz: 14050000}
receive_plan: {kind: band, meters: 20}
working_frequencies:
  - {region: 3, meters: 20, mode: JS8,      dial_hz: 14078000, enabled: true}
  - {region: 3, meters: 20, mode: JS8Fast,  dial_hz: 14078000, enabled: true}
  - {region: 3, meters: 20, mode: JS8Turbo, dial_hz: 14078000, enabled: true}
  - {region: 3, meters: 20, mode: JS8Slow,  dial_hz: 14079000, enabled: true}
"#;
        let mut settings = Settings::parse(document).unwrap();
        let runtime = settings.runtime().unwrap();
        for (mode, offset) in [
            (Mode::Js8, 28_000),
            (Mode::Js8Fast, 28_000),
            (Mode::Js8Turbo, 28_000),
            (Mode::Js8Slow, 29_000),
        ] {
            let slice = runtime
                .slices
                .iter()
                .chain(runtime.inactive_slices.iter().map(|(slice, _)| slice))
                .find(|s| s.mode == mode)
                .unwrap();
            assert_eq!(slice.offset_hz, offset);
            assert_eq!(slice.decoder, "js8call");
        }
        settings.decode.hidden_modes.push(Mode::Js8);
        let visible = settings.runtime().unwrap();
        let modes: Vec<_> = visible.slices.iter().map(|s| s.mode).collect();
        assert_eq!(
            modes,
            [
                Mode::Ft8,
                Mode::Ft4,
                Mode::Cw,
                Mode::Rtty,
                Mode::Psk31,
                Mode::Olivia
            ]
        );
        assert!(Settings::parse(&document.replace("JS8Fast", "JS8Call")).is_err());
    }

    #[test]
    fn band_plan_resolves_text_profiles_at_their_saved_dials() {
        let mut settings = Settings::parse(
            r#"
version: 1
swl: true
source: {type: rtl_tcp, endpoint: "127.0.0.1:1", receiver_profile: tuner, rate: 240000, freq_hz: 14050000}
receive_plan: {kind: band, meters: 20}
decode: {hidden_modes: [FT8, FT4, CW, JS8Call]}
working_frequencies:
  - {region: 3, meters: 20, mode: RTTY,     dial_hz: 14083000, enabled: true}
  - {region: 3, meters: 20, mode: PSK31,    dial_hz: 14070000, enabled: true}
  - {region: 3, meters: 20, mode: OLIVIA,   dial_hz: 14107000, enabled: true}
  - {region: 3, meters: 20, mode: OLIVIA16, dial_hz: 14107000, enabled: true}
"#,
        )
        .unwrap();
        let plan = settings.runtime().unwrap();
        let (_, center) = plan.source.rate_and_center();
        let dials = plan
            .slices
            .iter()
            .map(|s| (s.mode, center + s.offset_hz))
            .collect::<Vec<_>>();
        assert_eq!(
            dials,
            [
                (Mode::Rtty, 14_083_000),
                (Mode::Psk31, 14_070_000),
                (Mode::Olivia, 14_107_000),
                (Mode::Olivia16, 14_107_000),
            ]
        );
        config::validate_desktop(&plan).unwrap();
        assert_ne!(plan.slices[2].name, plan.slices[3].name);
        settings.decode.hidden_modes.push(Mode::Olivia16);
        let filtered = settings.runtime().unwrap();
        assert_eq!(filtered.slices.len(), 3);
        assert_eq!(filtered.slices[2].mode, Mode::Olivia);
        assert_eq!(filtered.slices[2].name, plan.slices[2].name);
        settings.decode.hidden_modes.push(Mode::Olivia);
        assert_eq!(settings.runtime().unwrap().slices.len(), 2);
    }

    #[test]
    fn band_plan_uses_only_enabled_rows_and_actual_center() {
        let source = config::parse_config(RTL_YAML).unwrap().source;
        let mut settings = Settings {
            working_frequencies: vec![
                WorkingFrequency {
                    region: 3,
                    meters: 20,
                    mode: Mode::Ft8,
                    dial_hz: 14_074_000,
                    enabled: false,
                },
                WorkingFrequency {
                    region: 3,
                    meters: 20,
                    mode: Mode::Cw,
                    dial_hz: 14_059_300,
                    enabled: false,
                },
                WorkingFrequency {
                    region: 3,
                    meters: 20,
                    mode: Mode::Ft4,
                    dial_hz: 14_081_001,
                    enabled: true,
                },
            ],
            ..Settings::default()
        };
        settings.decode.hidden_modes = vec![Mode::Js8, Mode::Rtty, Mode::Psk31, Mode::Olivia];
        settings.set_band(source.clone(), 20).unwrap();
        let runtime = settings.runtime().unwrap();
        assert_eq!(runtime.slices.len(), 1);
        assert_eq!(
            (
                runtime.slices[0].name.as_str(),
                runtime.slices[0].mode,
                runtime.slices[0].offset_hz
            ),
            ("ft4", Mode::Ft4, 31_001)
        );
        let mut invalid = settings.clone();
        invalid.working_frequencies[2].enabled = false;
        assert!(invalid.normalize_validate().is_err());
        invalid.working_frequencies[2].enabled = true;
        invalid.working_frequencies[2].dial_hz = 7_047_500;
        assert!(invalid.normalize_validate().is_err());
        settings.station.iaru_region = 1;
        assert_eq!(
            settings
                .effective_rows(1, 80)
                .iter()
                .find(|r| r.mode == Mode::Ft4)
                .unwrap()
                .dial_hz,
            3_575_000
        );
        assert_eq!(
            settings
                .effective_rows(3, 80)
                .iter()
                .find(|r| r.mode == Mode::Ft4)
                .unwrap()
                .dial_hz,
            3_568_000
        );
        assert!(settings.effective_rows(1, 60).is_empty());
        assert!(
            settings
                .effective_rows(2, 20)
                .iter()
                .all(|r| r.mode != Mode::Cw)
        );
        settings.station.iaru_region = 3;
        let mut low_rate = source;
        if let Source::RtlTcp { rate, freq_hz, .. } = &mut low_rate {
            *rate = 240_000;
            *freq_hz = 14_205_000;
        }
        assert!(settings.set_band(low_rate, 20).is_err());
        assert_eq!(settings.runtime().unwrap().slices[0].offset_hz, 31_001);
    }

    #[test]
    fn station_validation_and_explicit_consent_binding() {
        let mut settings = Settings::default();
        settings.station.call = " n1dq/p ".into();
        settings.station.grid = "fn42HN".into();
        settings.normalize_validate().unwrap();
        assert_eq!(settings.station.call, "N1DQ/P");
        assert_eq!(settings.station.grid, "FN42hn");
        assert!(!settings.reporting.psk_reporter.eligible(&settings.station));
        settings.reporting.psk_reporter = PskReporterSettings {
            enabled: true,
            confirmed_call: "N1DQ/P".into(),
            confirmed_grid: "FN42hn".into(),
        };
        settings.normalize_validate().unwrap();
        assert!(settings.reporting.psk_reporter.eligible(&settings.station));
        let mut changed = settings.clone();
        changed.station.grid = "FN31".into();
        assert!(changed.normalize_validate().is_err());
        assert!(changed.reporting.psk_reporter.enabled);
        assert!(!changed.reporting.psk_reporter.eligible(&changed.station));
        changed.reporting.psk_reporter.revoke();
        assert!(changed.normalize_validate().is_ok());
        changed.highlights.cq.bg = "#eeeeee".into();
        assert!(changed.normalize_validate().is_err());
    }

    #[test]
    fn saves_atomically_detect_stale_writer_and_preserve_bad_file() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("config.yaml");
        let mut active = SettingsFile::load(&file).unwrap();
        assert!(!file.exists());
        let mut stale = SettingsFile::load(&file).unwrap();
        let mut candidate = Settings::default();
        candidate.station.call = "N1DQ".into();
        candidate.station.grid = "FN42hn".into();
        active.save(candidate.clone()).unwrap();
        let initial = fs::read(&file).unwrap();
        assert_eq!(
            SettingsFile::load(&file).unwrap().settings.station.call,
            "N1DQ"
        );
        let lock_path = dir.path().join("config.yaml.lock");
        let lock = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(lock_path)
            .unwrap();
        let lock = SettingsLock::acquire(lock).unwrap();
        // Another test can fork a decoder while this simulated writer holds the lock.
        #[cfg(unix)]
        let _inherited = lock.0.try_clone().unwrap();
        assert!(
            active
                .save(candidate.clone())
                .unwrap_err()
                .to_string()
                .contains("locked")
        );
        drop(lock);
        assert!(
            stale
                .save(Settings::default())
                .unwrap_err()
                .to_string()
                .contains("changed on disk")
        );
        assert_eq!(fs::read(&file).unwrap(), initial);
        candidate.station.grid = "blah".into();
        assert!(active.save(candidate.clone()).is_err());
        assert_eq!(active.settings.station.grid, "FN42hn");
        assert_eq!(fs::read(&file).unwrap(), initial);
        candidate.station.grid = "FN31".into();
        active.save(candidate).unwrap();
        assert_eq!(
            SettingsFile::load(&file).unwrap().settings.station.grid,
            "FN31"
        );
        fs::write(&file, b"broken: [").unwrap();
        assert!(SettingsFile::load(&file).is_err());
        assert!(active.save(Settings::default()).is_err());
        assert_eq!(fs::read(&file).unwrap(), b"broken: [");
    }

    #[test]
    fn pre_replace_io_failures_keep_the_previous_profile() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.yaml");
        let mut active = SettingsFile::load(&path).unwrap();
        active.save(Settings::default()).unwrap();
        let original = fs::read(&path).unwrap();
        let mut candidate = Settings::default();
        candidate.station.call = "W1AW".into();
        for failure in [
            PersistStep::TempCreate,
            PersistStep::Write,
            PersistStep::FileSync,
            PersistStep::Replace,
        ] {
            let error = active
                .save_attempt(candidate.clone(), |step| {
                    if failure == step {
                        Err(std::io::Error::other("injected persistence failure"))
                    } else {
                        Ok(())
                    }
                })
                .unwrap_err();
            assert!(error.to_string().contains("injected persistence failure"));
            assert_eq!(active.settings.station.call, "");
            assert_eq!(fs::read(&path).unwrap(), original);
        }
        // A retry after all of the failures still succeeds; they did not corrupt the fingerprint.
        active.save(candidate).unwrap();
        assert_eq!(active.settings.station.call, "W1AW");
    }

    #[cfg(unix)]
    #[test]
    fn directory_sync_failure_reports_a_committed_but_uncertain_profile() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.yaml");
        let mut active = SettingsFile::load(&path).unwrap();
        active.save(Settings::default()).unwrap();
        let mut candidate = Settings::default();
        candidate.station.call = "W1AW".into();
        let error = active
            .save_attempt(candidate.clone(), |step| {
                if step == PersistStep::DirectorySync {
                    Err(std::io::Error::other("injected directory sync failure"))
                } else {
                    Ok(())
                }
            })
            .unwrap_err();
        assert!(error.is::<DurabilityUncertain>());
        assert_eq!(active.settings.station.call, "W1AW");
        assert_eq!(
            SettingsFile::load(&path).unwrap().settings.station.call,
            "W1AW"
        );
        active.save(candidate).unwrap();
    }

    #[test]
    fn lock_open_failure_does_not_replace_profile() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.yaml");
        let mut active = SettingsFile::load(&path).unwrap();
        active.save(Settings::default()).unwrap();
        let original = fs::read(&path).unwrap();
        let lock = dir.path().join("config.yaml.lock");
        fs::remove_file(&lock).unwrap();
        fs::create_dir(&lock).unwrap();
        let mut candidate = Settings::default();
        candidate.station.call = "W1AW".into();
        assert!(active.save(candidate).is_err());
        assert_eq!(active.settings.station.call, "");
        assert_eq!(fs::read(&path).unwrap(), original);
    }

    #[cfg(unix)]
    #[test]
    fn lock_release_does_not_wait_for_inherited_descriptor_close() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.yaml.lock");
        let open = || {
            fs::OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false)
                .open(&path)
                .unwrap()
        };
        let lock = SettingsLock::acquire(open()).unwrap();
        let inherited = lock.0.try_clone().unwrap();
        let contender = open();
        assert!(contender.try_lock().is_err());
        drop(lock);
        contender.try_lock().unwrap();
        drop(inherited);
        contender.unlock().unwrap();
    }

    #[test]
    fn concurrent_readers_only_see_complete_documents() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.yaml");
        let mut active = SettingsFile::load(&path).unwrap();
        let mut candidate = Settings::default();
        candidate.station.call = "N1DQ".into();
        active.save(candidate.clone()).unwrap();
        let ready = std::sync::Barrier::new(2);
        std::thread::scope(|scope| {
            let reader = scope.spawn(|| {
                ready.wait();
                for _ in 0..20 {
                    let settings = SettingsFile::load(&path).unwrap().settings;
                    assert!(matches!(settings.station.call.as_str(), "N1DQ" | "W1AW"));
                }
            });
            ready.wait();
            for call in ["W1AW", "N1DQ"].into_iter().cycle().take(10) {
                candidate.station.call = call.into();
                active.save(candidate.clone()).unwrap();
            }
            reader.join().unwrap();
        });
    }

    #[cfg(windows)]
    #[test]
    fn windows_replace_preserves_open_reader_with_delete_sharing() {
        use std::{io::Read, os::windows::fs::OpenOptionsExt};

        const FILE_SHARE_READ: u32 = 1;
        const FILE_SHARE_WRITE: u32 = 2;
        const FILE_SHARE_DELETE: u32 = 4;

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.yaml");
        let mut active = SettingsFile::load(&path).unwrap();
        active.save(Settings::default()).unwrap();
        let original = fs::read(&path).unwrap();
        let mut reader = fs::OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
            .open(&path)
            .unwrap();

        let mut candidate = Settings::default();
        candidate.station.call = "K1ABC".into();
        active.save(candidate).unwrap();

        let mut old_bytes = Vec::new();
        reader.read_to_end(&mut old_bytes).unwrap();
        assert_eq!(old_bytes, original);
        let replacement = SettingsFile::load(&path).unwrap();
        assert_eq!(replacement.settings.station.call, "K1ABC");
    }

    #[cfg(windows)]
    #[test]
    fn windows_sharing_violation_preserves_existing_file() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.yaml");
        let mut active = SettingsFile::load(&path).unwrap();
        active.save(Settings::default()).unwrap();
        let original = fs::read(&path).unwrap();
        let reader = fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(&path)
            .unwrap();
        let mut candidate = Settings::default();
        candidate.station.call = "K1ABC".into();
        assert!(active.save(candidate.clone()).is_err());
        assert_eq!(fs::read(&path).unwrap(), original);
        assert_eq!(active.settings.station.call, "");
        drop(reader);
        active.save(candidate).unwrap();
        assert_eq!(active.settings.station.call, "K1ABC");
    }

    #[test]
    fn mapped_ipv4_addresses_follow_the_same_udp_target_rules() {
        let mut udp = WsjtxUdpSettings::default();
        for invalid in ["0.0.0.0", "::", "::ffff:0.0.0.0", "::ffff:0:0", "ff02::1"] {
            udp.host = invalid.into();
            assert!(udp.target().is_err(), "{invalid}");
        }
        for (host, target) in [
            ("::ffff:127.0.0.1", "127.0.0.1:2237"),
            ("::ffff:efff:1", "239.255.0.1:2237"),
            ("::ffff:255.255.255.255", "255.255.255.255:2237"),
            ("::1", "[::1]:2237"),
            ("2001:db8::1", "[2001:db8::1]:2237"),
        ] {
            udp.host = host.into();
            assert_eq!(udp.target().unwrap(), target.parse().unwrap(), "{host}");
        }
    }

    #[test]
    fn wsjtx_udp_defaults_validation_and_import() {
        let defaults = Settings::parse(REPLAY_YAML).unwrap();
        let udp = &defaults.reporting.wsjtx_udp;
        assert!(!udp.enabled);
        assert_eq!(udp.target().unwrap(), "127.0.0.1:2237".parse().unwrap());
        assert_eq!((udp.client_id.as_str(), udp.multicast_ttl), ("TDIGI", 1));

        let mut settings = defaults.clone();
        settings.reporting.wsjtx_udp = WsjtxUdpSettings {
            enabled: true,
            host: " 239.255.0.1 ".into(),
            port: 2238,
            client_id: " TDIGI shack ".into(),
            multicast_ttl: 4,
        };
        settings.normalize_validate().unwrap();
        assert_eq!(settings.reporting.wsjtx_udp.host, "239.255.0.1");
        assert_eq!(settings.reporting.wsjtx_udp.client_id, "TDIGI shack");
        let reparsed = Settings::parse(&encoded(&settings)).unwrap();
        assert_eq!(reparsed.reporting.wsjtx_udp, settings.reporting.wsjtx_udp);

        for (host, port, id, ttl) in [
            ("localhost", 2237, "TDIGI", 1),
            ("0.0.0.0", 2237, "TDIGI", 1),
            ("ff02::1", 2237, "TDIGI", 1),
            ("127.0.0.1", 0, "TDIGI", 1),
            ("127.0.0.1", 2237, "", 1),
            ("127.0.0.1", 2237, "a\tb", 1),
            ("127.0.0.1", 2237, &"x".repeat(33), 1),
            ("127.0.0.1", 2237, "TDIGI", 0),
        ] {
            let mut bad = defaults.clone();
            bad.reporting.wsjtx_udp = WsjtxUdpSettings {
                enabled: true,
                host: host.into(),
                port,
                client_id: id.into(),
                multicast_ttl: ttl,
            };
            assert!(
                bad.normalize_validate().is_err(),
                "{host} {port} {id:?} {ttl}"
            );
        }
        let mut v6 = defaults.clone();
        v6.reporting.wsjtx_udp.host = "::1".into();
        v6.normalize_validate().unwrap();

        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("shared.yaml");
        fs::write(&input, encoded(&settings)).unwrap();
        let imported = Settings::load(&input, false).unwrap();
        assert!(!imported.reporting.wsjtx_udp.enabled);
        assert_eq!(imported.reporting.wsjtx_udp.host, "239.255.0.1");
        assert!(
            Settings::load(&input, true)
                .unwrap()
                .reporting
                .wsjtx_udp
                .enabled
        );
    }

    #[test]
    fn wsjtx_unicode_client_ids_survive_profile_round_trips() {
        let mut settings = Settings::parse(REPLAY_YAML).unwrap();
        for id in [
            "📻".repeat(32),
            "é".repeat(32),
            "e\u{301}".repeat(16),
            "sh\u{feff}ack".into(),
            "rx\u{feff}".into(),
        ] {
            settings.reporting.wsjtx_udp.client_id =
                format!(" \u{feff}\u{85}\u{feff} {id}\u{2003}");
            settings.normalize_validate().unwrap();
            let saved = Settings::parse(&encoded(&settings)).unwrap();
            assert_eq!(saved.reporting.wsjtx_udp.client_id, id);
        }
        for id in [
            "📻".repeat(33),
            "e\u{301}".repeat(16) + "A",
            "\u{85}".into(),
            "\u{feff}".into(),
            " \u{feff}\u{2003}".into(),
            "a\u{85}b".into(),
        ] {
            settings.reporting.wsjtx_udp.client_id = id;
            assert!(settings.normalize_validate().is_err());
        }
    }

    #[test]
    fn decode_preferences_round_trip_and_old_files_load() {
        let old = r#"{"version":1,"swl":true,"decode":{"depth":"normal"}}"#;
        let old: Settings = serde_json::from_str(old).unwrap();
        assert!(old.decode.hidden_modes.is_empty());
        assert!(old.decode.columns.distance);
        let mut changed = old.clone();
        changed.decode.hidden_modes = vec![Mode::Js8, Mode::Rtty];
        changed.decode.columns.bearing = true;
        changed.decode.columns.distance = false;
        let saved = serde_json::to_string(&changed).unwrap();
        let restored: Settings = serde_json::from_str(&saved).unwrap();
        assert_eq!(restored.decode, changed.decode);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("profile.yaml");
        let mut file = SettingsFile::load(&path).unwrap();
        file.save(changed.clone()).unwrap();
        assert_eq!(
            SettingsFile::load(&path).unwrap().settings.decode,
            changed.decode
        );
        assert!(!restored.decode.visible(Mode::Js8Fast));
        assert!(restored.decode.visible(Mode::Ft8));
        changed.decode.hidden_modes = vec![
            Mode::Ft8,
            Mode::Ft4,
            Mode::Js8,
            Mode::Olivia,
            Mode::Rtty,
            Mode::Cw,
            Mode::Psk31,
        ];
        assert!(changed.normalize_validate().is_err());
    }

    #[test]
    fn hidden_mode_is_removed_before_decoder_session() {
        let mut config = config::parse_config(RTL_YAML).unwrap();
        config.slices.push(Slice {
            name: "ft4".into(),
            mode: Mode::Ft4,
            offset_hz: 30_000,
            decoder: "jt9".into(),
        });
        let mut settings = Settings {
            source: Some(config.source),
            receive_plan: Some(ReceivePlan::Explicit {
                slices: config.slices,
            }),
            ..Settings::default()
        };
        let original = settings.runtime().unwrap();
        assert_eq!(original.slices.len(), 2);
        settings.decode.hidden_modes.push(Mode::Ft4);
        let filtered = settings.runtime().unwrap();
        assert_eq!(filtered.slices.len(), 1);
        assert_eq!(filtered.slices[0].mode, Mode::Ft8);
        settings.decode.hidden_modes.push(Mode::Ft8);
        assert!(settings.runtime().is_err());
    }
}
