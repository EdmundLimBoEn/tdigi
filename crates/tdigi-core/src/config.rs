//! Receive configuration shared by the terminal and desktop applications.

use crate::{
    Cancel, Result,
    decoder::{Depth, Mode},
    radio::{RfFootprint, valid_rf_edges},
    slice::{PASSBAND_HZ, validate_passband},
    source::{
        Gain, IqSource, ReceiverProfile, RtlConfig,
        kiwi::{KiwiIqConfig, ReceiverPassword},
    },
};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Format {
    Cf32le,
    S16le,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Profile {
    Tuner,
    DirectQ,
    Converter,
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum InactiveReason {
    OutsideUsableSpan,
    MissingJs8Helpers,
    Disabled,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    #[serde(skip)]
    pub inactive_slices: Vec<(Slice, InactiveReason)>,
    #[serde(rename = "station")]
    pub(crate) _station: Option<Station>,
    #[serde(deserialize_with = "deserialize_swl")]
    swl: bool,
    pub source: Source,
    pub slices: Vec<Slice>,
    #[serde(skip)]
    pub depth: Depth,
    #[serde(skip)]
    pub(crate) kiwi_preset: Option<Box<crate::settings::KiwiPreset>>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Station {
    #[serde(rename = "call")]
    pub(crate) _call: String,
    #[serde(rename = "tz")]
    pub(crate) _tz: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Slice {
    pub name: String,
    pub mode: Mode,
    pub offset_hz: i64,
    pub decoder: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Source {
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
    Soapy {
        driver: String,
        serial: String,
        #[serde(default)]
        channel: usize,
        rate: u32,
        freq_hz: i64,
        gain: SoapyGain,
    },
    WebSdr {
        url: String,
        #[serde(default)]
        extra_slices: Vec<crate::source::multi_kiwi::KiwiSliceConfig>,
        #[serde(default)]
        allow_shared_receiver: bool,
        #[serde(skip)]
        password: Option<ReceiverPassword>,
        #[serde(default)]
        callsign: String,
        rate: u32,
        freq_hz: i64,
        #[serde(default = "kiwi_low_cut")]
        low_cut_hz: i32,
        #[serde(default = "kiwi_high_cut")]
        high_cut_hz: i32,
        #[serde(default)]
        opted_in: bool,
    },
    Driver {
        driver: String,
        rate: u32,
        freq_hz: i64,
        settings: DriverSettings,
    },
    Ic7760 {
        port: String,
        virtual_port: String,
        baud: u32,
        address: u8,
        ptt_method: String,
        audio_device: String,
        audio_channel: usize,
        receiver: String,
        rate: u32,
        freq_hz: i64,
        #[serde(default)]
        secondary: Option<Ic7760Secondary>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        radio_scope: bool,
    },
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Ic7760Secondary {
    pub receiver: String,
    pub audio_channel: usize,
    pub freq_hz: i64,
}

/// Driver configuration is redacted from diagnostic Debug output. Driver
/// settings are persisted as ordinary configuration and must not hold secrets.
#[derive(Clone, Deserialize, Serialize)]
#[serde(transparent)]
pub struct DriverSettings(pub serde_json::Value);

impl std::fmt::Debug for DriverSettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("<driver settings>")
    }
}

fn kiwi_low_cut() -> i32 {
    -5_000
}

fn kiwi_high_cut() -> i32 {
    5_000
}

/// Manual native gain is expressed in dB. rtl_tcp's YAML/CLI uses tenths of a dB.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(try_from = "GainYaml")]
pub enum SoapyGain {
    Auto,
    DriverDefault,
    ManualDb(f64),
}

impl Serialize for SoapyGain {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        match self {
            Self::Auto => serializer.serialize_str("auto"),
            Self::DriverDefault => serializer.serialize_str("driver_default"),
            Self::ManualDb(db) => {
                use serde::ser::SerializeStruct;
                let mut map = serializer.serialize_struct("GainYaml", 1)?;
                map.serialize_field("manual_db", db)?;
                map.end()
            }
        }
    }
}

impl SoapyGain {
    fn rtl_tcp_setting(self) -> Result<String> {
        match self {
            Self::Auto => Ok(auto_gain()),
            Self::DriverDefault => Err("rtl_tcp requires auto or manual gain".into()),
            Self::ManualDb(db) => {
                let tenths = db * 10.0;
                if !(f64::from(i32::MIN)..=f64::from(i32::MAX)).contains(&tenths)
                    || (tenths - tenths.round()).abs() > 1e-6
                {
                    return Err("rtl_tcp manual gain must be in whole tenths of a dB".into());
                }
                Ok((tenths.round() as i32).to_string())
            }
        }
    }
}

#[derive(Deserialize)]
#[serde(untagged, deny_unknown_fields)]
enum GainYaml {
    Mode(String),
    Manual { manual_db: f64 },
}

pub(crate) const GAIN_HINT: &str = "gain must be auto, driver_default or {manual_db: <finite dB>}";

impl TryFrom<GainYaml> for SoapyGain {
    type Error = &'static str;

    fn try_from(value: GainYaml) -> std::result::Result<Self, Self::Error> {
        match value {
            GainYaml::Mode(mode) if mode == "auto" => Ok(Self::Auto),
            GainYaml::Mode(mode) if mode == "driver_default" => Ok(Self::DriverDefault),
            GainYaml::Manual { manual_db } if manual_db.is_finite() => {
                Ok(Self::ManualDb(manual_db))
            }
            _ => Err(GAIN_HINT),
        }
    }
}

pub(crate) fn local_soapy_driver(driver: &str) -> bool {
    let key = driver.trim().to_ascii_lowercase();
    !key.is_empty() && !key.contains('\0') && key != "remote" && !key.contains("sdrplay")
}

impl Source {
    pub fn is_live(&self) -> bool {
        match self {
            Self::File { .. } => false,
            Self::Driver { driver, .. } => {
                crate::radio::registry::driver_manifest(driver).is_none_or(|m| m.live)
            }
            _ => true,
        }
    }

    pub fn requires_zero_offset(&self) -> bool {
        matches!(self, Self::Ic7760 { .. })
            || crate::radio::tci::is_audio(self)
            || crate::radio::smartsdr::is_audio(self)
            || crate::radio::registry::usb_audio::is_af(self)
    }

    pub fn rate_and_center(&self) -> (u32, i64) {
        match self {
            Self::File { rate, freq_hz, .. }
            | Self::RtlTcp { rate, freq_hz, .. }
            | Self::Soapy { rate, freq_hz, .. }
            | Self::WebSdr { rate, freq_hz, .. }
            | Self::Driver { rate, freq_hz, .. }
            | Self::Ic7760 { rate, freq_hz, .. } => (*rate, *freq_hz),
        }
    }

    fn validate_settings(&self) -> Result<()> {
        match self {
            Self::RtlTcp { .. } => {
                self.rtl_config()?;
            }
            Self::Soapy {
                driver,
                serial,
                gain,
                ..
            } => {
                if serial.contains('\0') {
                    return Err("invalid Soapy driver/serial selector".into());
                }
                if !local_soapy_driver(driver) {
                    return Err("invalid or excluded local Soapy driver".into());
                }
                if matches!(gain, SoapyGain::ManualDb(db) if !db.is_finite()) {
                    return Err("manual gain must be finite".into());
                }
            }
            Self::File {
                path, start_utc, ..
            } => {
                if path.as_os_str().is_empty() {
                    return Err("IQ file path must be nonempty".into());
                }
                crate::source::replay_utc(OffsetDateTime::parse(start_utc, &Rfc3339)?)?;
            }
            Self::WebSdr { extra_slices, .. } => {
                self.kiwi_config()?;
                if !extra_slices.is_empty() {
                    let primary = Slice {
                        name: "validation".into(),
                        mode: Mode::Cw,
                        decoder: "cw".into(),
                        offset_hz: 0,
                    };
                    crate::source::multi_kiwi::MultiKiwiSource::from_config(self, &[primary])?;
                }
            }
            Self::Driver { .. } => crate::radio::registry::validate_driver(self)?,
            Self::Ic7760 {
                port,
                virtual_port,
                baud,
                address,
                ptt_method,
                audio_device,
                audio_channel,
                receiver,
                secondary,
                ..
            } => {
                if port.is_empty()
                    || *baud == 0
                    || !crate::radio::ic7760::valid_address(*address)
                    || !matches!(virtual_port.as_str(), "a" | "b")
                    || !matches!(ptt_method.as_str(), "cat" | "rts" | "dtr")
                    || audio_device.is_empty()
                    || !matches!(receiver.as_str(), "main" | "sub")
                {
                    return Err(
                        "Invalid radio settings. Check the port, address and baud rate.".into(),
                    );
                }
                if secondary.as_ref().is_some_and(|other| {
                    !matches!(other.receiver.as_str(), "main" | "sub")
                        || other.receiver == *receiver
                        || other.audio_channel == *audio_channel
                        || other.freq_hz <= 0
                }) {
                    return Err(
                        "Invalid input channels. Choose separate channels for each receiver."
                            .into(),
                    );
                }
            }
        }
        Ok(())
    }

    pub fn kiwi_config(&self) -> Result<KiwiIqConfig> {
        let Self::WebSdr {
            url,
            password,
            callsign,
            freq_hz,
            low_cut_hz,
            high_cut_hz,
            opted_in,
            ..
        } = self
        else {
            return Err("expected web SDR source".into());
        };
        let config = KiwiIqConfig {
            url: url.clone(),
            password: password.clone(),
            callsign: callsign.clone(),
            dial_hz: *freq_hz,
            low_cut_hz: *low_cut_hz,
            high_cut_hz: *high_cut_hz,
            opted_in: *opted_in,
        };
        config.validate()?;
        Ok(config)
    }

    pub fn rtl_config(&self) -> Result<RtlConfig> {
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

#[derive(Debug)]
pub struct NoEnabledSlices;

impl std::fmt::Display for NoEnabledSlices {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("No enabled decoder slices remain")
    }
}

impl std::error::Error for NoEnabledSlices {}

impl Config {
    pub fn station_call(&self) -> Option<&str> {
        self._station.as_ref().map(|station| station._call.as_str())
    }

    /// Construct a receive-only configuration from already parsed command-line fields.
    pub fn new(source: Source, slices: Vec<Slice>) -> Self {
        Self {
            _station: None,
            swl: true,
            source,
            slices,
            depth: Depth::Normal,
            kiwi_preset: None,
            inactive_slices: Vec::new(),
        }
    }

    /// Apply a session-only mode filter to the current and negotiated receive plans.
    pub fn retain_modes(&mut self, enabled: impl Fn(Mode) -> bool) -> Result<()> {
        self.slices.retain(|slice| enabled(slice.mode));
        self.inactive_slices
            .retain(|(slice, _)| enabled(slice.mode));
        if let Source::WebSdr { extra_slices, .. } = &mut self.source {
            for extra in extra_slices.iter_mut() {
                extra.slices.retain(|slice| enabled(slice.mode));
            }
            if let Some(preset) = &mut self.kiwi_preset {
                preset.retain_modes(extra_slices, enabled);
            }
            extra_slices.retain(|extra| !extra.slices.is_empty());
        }
        if self.slices.is_empty() {
            return Err(NoEnabledSlices.into());
        }
        Ok(())
    }

    pub fn select_cw_decoders(
        &mut self,
        choices: &std::collections::BTreeMap<String, crate::settings::CwDecoderChoice>,
    ) -> usize {
        let mut matched = 0;
        let mut apply = |slices: &mut [Slice], prefix: &str| {
            for slice in slices.iter_mut().filter(|s| s.mode == Mode::Cw) {
                if let Some(choice) = choices.get(&format!("{prefix}{}", slice.name)) {
                    slice.decoder = choice.name().into();
                    matched += 1;
                }
            }
        };
        if let Source::WebSdr { extra_slices, .. } = &mut self.source
            && !extra_slices.is_empty()
        {
            apply(&mut self.slices, "kiwi1-");
            for (index, extra) in extra_slices.iter_mut().enumerate() {
                apply(&mut extra.slices, &format!("kiwi{}-", index + 2));
            }
        } else {
            apply(&mut self.slices, "");
        }
        matched
    }

    /// Replan a single Kiwi preset at the connected rate before starting a session.
    pub fn apply_kiwi_rate(
        &mut self,
        source: &mut dyn IqSource,
        jt9: &Path,
        cancel: &Cancel,
    ) -> Result<bool> {
        let Some(preset) = &self.kiwi_preset else {
            return Ok(false);
        };
        let Source::WebSdr {
            rate,
            freq_hz,
            extra_slices,
            ..
        } = &mut self.source
        else {
            return Ok(false);
        };
        if *rate == source.info().rate_hz || !extra_slices.is_empty() {
            return Ok(false);
        }
        self.slices = preset.apply(0, source, &self.slices, jt9, cancel)?;
        *rate = source.info().rate_hz;
        *freq_hz = source.info().rf_center_hz;
        Ok(true)
    }

    /// Replace the desktop receiver settings only after the whole new plan validates.
    /// The current picker edits the primary (first) slice; other offsets come from the plan.
    pub fn apply_receiver(
        &mut self,
        rate: u32,
        freq_hz: i64,
        offset_hz: i64,
        gain: Option<SoapyGain>,
    ) -> Result<()> {
        let mut next = self.clone();
        let slice = next.slices.first_mut().ok_or("expected a receive slice")?;
        slice.offset_hz = offset_hz;
        match &mut next.source {
            Source::File {
                rate: captured_rate,
                freq_hz: captured_center,
                ..
            } => {
                if rate != *captured_rate || freq_hz != *captured_center || gain.is_some() {
                    return Err("only the slice offset is adjustable for an IQ file".into());
                }
            }
            Source::RtlTcp {
                rate: new_rate,
                freq_hz: new_center,
                gain: new_gain,
                ..
            } => {
                *new_rate = rate;
                *new_center = freq_hz;
                if let Some(setting) = gain {
                    *new_gain = setting.rtl_tcp_setting()?;
                }
            }
            Source::Soapy {
                rate: new_rate,
                freq_hz: new_center,
                gain: new_gain,
                ..
            } => {
                *new_rate = rate;
                *new_center = freq_hz;
                if let Some(setting) = gain {
                    *new_gain = setting;
                }
            }
            Source::WebSdr {
                rate: new_rate,
                freq_hz: new_center,
                ..
            } => {
                *new_rate = rate;
                *new_center = freq_hz;
            }
            Source::Driver {
                rate: new_rate,
                freq_hz: new_center,
                ..
            } => {
                if gain.is_some() {
                    return Err("Driver gain is fixed. Remove the gain setting.".into());
                }
                *new_rate = rate;
                *new_center = freq_hz;
            }
            Source::Ic7760 {
                rate: new_rate,
                freq_hz: new_center,
                ..
            } => {
                if offset_hz != 0 || gain.is_some() {
                    return Err("Audio input requires zero offset. Tune on the radio.".into());
                }
                if rate != *new_rate || freq_hz != *new_center {
                    return Err(
                        "Change frequency on the radio, then select the source again.".into(),
                    );
                }
            }
        }
        validate_desktop(&next)?;
        next.kiwi_preset = None;
        next.inactive_slices.clear();
        *self = next;
        Ok(())
    }
}

fn auto_gain() -> String {
    "auto".into()
}

pub(crate) fn deserialize_swl<'de, D: serde::Deserializer<'de>>(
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

pub(crate) fn parse_legacy_config(input: &str) -> Result<Config> {
    let config: Config = crate::settings::parse_yaml(input)?;
    config.source.validate_settings()?;
    Ok(config)
}

pub fn parse_config(input: &str) -> Result<Config> {
    crate::settings::Settings::parse_runtime(input, &Cancel::new(), &|_| true)
}

pub(crate) fn read_file(path: &Path) -> Result<String> {
    use std::io::Read;
    let (file, _) = crate::regular_file::open(path, "config file")?;
    let mut input = String::new();
    file.take(crate::settings::MAX_CONFIG_BYTES as u64 + 1)
        .read_to_string(&mut input)?;
    if input.len() > crate::settings::MAX_CONFIG_BYTES {
        return Err("config file exceeds size limit".into());
    }
    Ok(input)
}

pub fn load_config(path: &Path) -> Result<Config> {
    load_config_cancellable(path, &Cancel::new())
}

pub fn load_config_cancellable(path: &Path, cancel: &Cancel) -> Result<Config> {
    load_with(path, |input| {
        crate::settings::Settings::parse_runtime(input, cancel, &|_| true)
    })
}

/// Plan with the session's mode choices, then filter the validated receivers.
pub fn load_config_for_session(
    path: &Path,
    cancel: &Cancel,
    enabled: impl Fn(Mode) -> bool,
) -> Result<Config> {
    let mut config = load_with(path, |input| {
        crate::settings::Settings::parse_runtime(input, cancel, &enabled)
    })?;
    // Legacy profiles have only validated their source at this point.
    validate(&config, config.source.is_live())?;
    config.retain_modes(enabled)?;
    Ok(config)
}

/// Select decoder visibility for one session. None retains the saved choice.
/// Legacy receive YAML has no visibility settings. Restoring a hidden JS8
/// slice requires both local helpers before opening the source.
pub fn load_config_with_mode_overrides(
    path: &Path,
    visibility: impl Fn(Mode) -> Option<bool>,
) -> Result<Config> {
    load_config_with_mode_overrides_cancellable(path, &Cancel::new(), visibility)
}

pub fn load_config_with_mode_overrides_cancellable(
    path: &Path,
    cancel: &Cancel,
    visibility: impl Fn(Mode) -> Option<bool>,
) -> Result<Config> {
    load_with(path, |input| {
        crate::settings::Settings::runtime_with_mode_overrides(input, cancel, visibility)
    })
}

fn load_with(path: &Path, parse: impl FnOnce(&str) -> Result<Config>) -> Result<Config> {
    let mut config = parse(&read_file(path)?)?;
    if let Source::File { path: iq, .. } = &mut config.source {
        *iq = path.parent().unwrap_or(Path::new(".")).join(&*iq);
    }
    Ok(config)
}

pub fn validate(config: &Config, live: bool) -> Result<()> {
    if !config.swl {
        return Err("SWL must be true".into());
    }
    if config.source.is_live() != live {
        return Err("source type does not match replay/live command".into());
    }
    config.source.validate_settings()?;
    if config.source.requires_zero_offset()
        && config.slices.iter().any(|slice| slice.offset_hz != 0)
    {
        return Err("Audio input requires zero offset. Tune on the radio.".into());
    }
    let (rate, center) = config.source.rate_and_center();
    let upper = validate_slices(&config.slices, rate, center);
    // Before CAT connects, the whole IQ plan must fit on one common sideband.
    if upper.is_err() && crate::radio::registry::usb_audio::tracks_iq_dial(&config.source) {
        return checked_slice_frequencies(&config.slices, rate, center, true).map(drop);
    }
    upper
}

pub(crate) fn validate_slices(slices: &[Slice], rate: u32, center: i64) -> Result<()> {
    // Saved plans assume USB. A connected source can report LSB at startup or on a dial change.
    checked_slice_frequencies(slices, rate, center, false).map(drop)
}

pub(crate) fn checked_slice_frequencies(
    slices: &[Slice],
    rate: u32,
    center: i64,
    lower: bool,
) -> Result<Vec<(i64, RfFootprint)>> {
    if slices.is_empty() {
        return Err("at least one receive slice is required".into());
    }
    let mut frequencies = Vec::with_capacity(slices.len());
    let mut names = HashSet::new();
    for slice in slices {
        let expected = slice.mode.decoder_name();
        let vail = slice.mode == Mode::Cw && slice.decoder == "vail";
        if (!vail && slice.decoder != expected)
            || slice.name.trim().is_empty()
            || !names.insert(&slice.name)
        {
            return Err(
                "receive slices require unique nonempty names and a matching decoder".into(),
            );
        }
        validate_passband(rate, slice.offset_hz, lower)?;
        let invalid = "invalid RF center or dial frequency";
        let dial = center.checked_add(slice.offset_hz).ok_or(invalid)?;
        let (low_hz, high_hz) = if lower {
            (dial.checked_sub(PASSBAND_HZ).ok_or(invalid)?, dial)
        } else {
            (dial, dial.checked_add(PASSBAND_HZ).ok_or(invalid)?)
        };
        if center <= 0 || !valid_rf_edges(low_hz, high_hz) {
            return Err(invalid.into());
        }
        frequencies.push((dial, RfFootprint { low_hz, high_hz }));
    }
    Ok(frequencies)
}

#[cfg(not(feature = "soapy"))]
pub(crate) const NO_SOAPY: &str =
    "SoapySDR is unavailable in this build. Select an IQ file or rtl_tcp.";

pub fn validate_desktop(config: &Config) -> Result<()> {
    if matches!(config.source, Source::RtlTcp { bias_tee: true, .. }) {
        return Err("desktop receive requires bias_tee: false".into());
    }
    #[cfg(not(feature = "soapy"))]
    if matches!(config.source, Source::Soapy { .. }) {
        return Err(NO_SOAPY.into());
    }
    validate(config, config.source.is_live())?;
    crate::radio::registry::validate_single_ic7760(&config.source)
}

pub fn open_source(source: Source, cancel: &Cancel) -> Result<Box<dyn IqSource>> {
    crate::radio::registry::open(source, cancel)
}

#[cfg(test)]
mod tests {
    use super::*;
    const SOAPY_YAML: &str = include_str!("../../../examples/m2-soapy.yaml");

    fn ic7760_settings(address: u8) -> serde_json::Value {
        serde_json::json!({
            "type":"ic7760", "port":"fixture", "virtual_port":"a", "baud":19200,
            "address":address, "ptt_method":"cat", "audio_device":"fixture", "audio_channel":0,
            "receiver":"main", "rate":48000, "freq_hz":14074000
        })
    }

    #[test]
    fn ic7760_rejects_broadcast_controller_and_reserved_addresses_before_open() {
        for address in 0..=u8::MAX {
            let source: Source = serde_json::from_value(ic7760_settings(address)).unwrap();
            let valid = !matches!(address, 0 | 0xe0 | 0xfc..=0xff);
            assert_eq!(source.validate_settings().is_ok(), valid, "{address:02X}");
            #[cfg(feature = "audio-input")]
            if !valid {
                let Err(error) =
                    crate::radio::registry::open_ic7760_channels(source, &Cancel::new())
                else {
                    panic!("opened address {address:02X}")
                };
                assert_eq!(
                    error.to_string(),
                    "Invalid radio settings. Check the port, address and baud rate."
                );
            }
        }
    }

    #[cfg(feature = "audio-input")]
    #[test]
    fn stereo_iq_plan_must_fit_one_sideband_for_the_whole_receiver() {
        let example = include_str!("../../../examples/usb-audio-iq.yaml");
        let mut paired = parse_config(&example.replace("# rigctld:", "rigctld:")).unwrap();
        let mut fixed = parse_config(example).unwrap();
        for (offset, usb, either) in [
            (-24_001, false, false),
            (-24_000, true, true),
            (20_500, true, true),
            (20_501, false, true),
            (24_000, false, true),
            (24_001, false, false),
            (i64::MIN, false, false),
            (i64::MAX, false, false),
        ] {
            paired.slices[0].offset_hz = offset;
            fixed.slices[0].offset_hz = offset;
            assert_eq!(validate(&fixed, true).is_ok(), usb, "fixed {offset}");
            assert_eq!(validate(&paired, true).is_ok(), either, "CAT {offset}");
        }
        for control in [
            r#"flrig: "127.0.0.1:12345""#,
            "native: {model: kx3, port: ACC1}",
        ] {
            let mut plan =
                parse_config(&example.replace(r#"# rigctld: "127.0.0.1:4532""#, control)).unwrap();
            plan.slices[0].offset_hz = 22_000;
            validate_desktop(&plan).unwrap();
        }
        paired.slices[0].offset_hz = 22_000;
        paired.slices.push(Slice {
            offset_hz: -22_000,
            name: "other".into(),
            ..paired.slices[0].clone()
        });
        assert!(validate_desktop(&paired).is_err());
        paired.slices[1].offset_hz = -20_500;
        validate_desktop(&paired).unwrap();

        let mut mono = parse_config(
            &example
                .replace("# rigctld:", "rigctld:")
                .replace("channel: iq", "channel: mono"),
        )
        .unwrap();
        mono.slices[0].offset_hz = 22_000;
        assert!(validate(&mono, true).is_err());
    }

    #[test]
    fn ic7760_secondary_requires_distinct_receiver_and_audio_channel() {
        let base = ic7760_settings(0xb2);
        let old: Source = serde_json::from_value(base.clone()).unwrap();
        assert!(old.validate_settings().is_ok());
        let mut dual = base.clone();
        dual["secondary"] =
            serde_json::json!({"receiver":"sub", "audio_channel":1, "freq_hz":7074000});
        let slices = vec![Slice {
            name: "main".into(),
            mode: Mode::Ft8,
            decoder: "jt9".into(),
            offset_hz: 0,
        }];
        let mut config = Config::new(serde_json::from_value(dual.clone()).unwrap(), slices);
        validate(&config, true).unwrap();
        assert!(validate_desktop(&config).is_err());
        config.source = old;
        validate_desktop(&config).unwrap();
        for invalid in [
            serde_json::json!({"receiver":"main", "audio_channel":1, "freq_hz":7074000}),
            serde_json::json!({"receiver":"sub", "audio_channel":0, "freq_hz":7074000}),
            serde_json::json!({"receiver":"sub", "audio_channel":1, "freq_hz":0}),
        ] {
            dual["secondary"] = invalid;
            assert!(
                serde_json::from_value::<Source>(dual.clone())
                    .unwrap()
                    .validate_settings()
                    .is_err()
            );
        }
    }

    #[test]
    fn native_yaml_preserves_identity_and_uses_db() {
        let config =
            parse_config(&SOAPY_YAML.replace("gain: auto", "gain: {manual_db: 19.7}")).unwrap();
        validate(&config, true).unwrap();
        assert!(validate(&config, false).is_err());
        let Source::Soapy {
            driver,
            serial,
            channel,
            gain,
            ..
        } = config.source
        else {
            panic!("expected Soapy receiver")
        };
        assert_eq!(driver, "rtlsdr");
        assert_eq!(serial, "00000001");
        assert_eq!(channel, 0);
        assert_eq!(gain, SoapyGain::ManualDb(19.7));
        for bad in [
            SOAPY_YAML.replace("type: soapy", "type: soapy\n  biastee: true"),
            SOAPY_YAML.replace("driver: rtlsdr", "driver: SDRplay3"),
            SOAPY_YAML.replace("driver: rtlsdr", "driver: remote"),
            SOAPY_YAML.replace("driver: rtlsdr", "driver: ''"),
            SOAPY_YAML.replace("  serial: \"00000001\"", ""),
            SOAPY_YAML.replace("channel: 0", "channel: -1"),
            SOAPY_YAML.replace("gain: auto", "gain: 197"),
            SOAPY_YAML.replace("gain: auto", "gain: {manual_db: .nan}"),
            SOAPY_YAML.replace("gain: auto", "gain: {manual_db: 20, lna: 15}"),
            SOAPY_YAML.replace("gain: auto", "gain: {manual_db: .inf}"),
        ] {
            assert!(
                parse_config(&bad).is_err(),
                "accepted invalid config: {bad}"
            );
        }
        for bad in [
            SOAPY_YAML.replace("rate: 2048000", "rate: 2048001"),
            SOAPY_YAML.replace("offset_hz: 24000", "offset_hz: 2048000"),
        ] {
            assert!(validate(&parse_config(&bad).unwrap(), true).is_err());
        }
    }

    #[cfg(not(feature = "soapy"))]
    #[test]
    fn native_yaml_in_portable_build_explains_alternatives() {
        let config = parse_config(SOAPY_YAML).unwrap();
        let error = open_source(config.source, &Cancel::new())
            .err()
            .unwrap()
            .to_string();
        assert!(
            error.contains("unavailable") && error.contains("IQ file") && error.contains("rtl_tcp")
        );
    }

    #[test]
    fn receiver_apply_is_atomic_and_preserves_legacy_units() {
        let rtl = include_str!("../../../examples/m1-rtl-tcp.yaml");
        let mut config = parse_config(rtl).unwrap();
        config
            .apply_receiver(240_000, 7_050_000, 24_000, Some(SoapyGain::ManualDb(19.7)))
            .unwrap();
        let applied = config.source.rtl_config().unwrap();
        assert_eq!(applied.gain, Gain::Manual(197));
        assert_eq!(applied.rf_center_hz + config.slices[0].offset_hz, 7_074_000);
        for (rate, offset, gain) in [
            (480_000, 0, 20.0),
            (240_000, 119_000, 20.0),
            (240_000, 0, 12.34),
            (240_000, 0, f64::NAN),
        ] {
            assert!(
                config
                    .apply_receiver(rate, 14_050_000, offset, Some(SoapyGain::ManualDb(gain)))
                    .is_err()
            );
            assert_eq!(config.source.rate_and_center(), (240_000, 7_050_000));
            assert_eq!(config.slices[0].offset_hz, 24_000);
            assert_eq!(config.source.rtl_config().unwrap().gain, Gain::Manual(197));
        }
        let powered = parse_config(&rtl.replace("bias_tee: false", "bias_tee: true")).unwrap();
        validate(&powered, true).unwrap();
        assert!(
            validate_desktop(&powered)
                .unwrap_err()
                .to_string()
                .contains("bias_tee: false")
        );
        let mut file = parse_config(include_str!("../../../examples/m1-file.yaml")).unwrap();
        assert!(file.apply_receiver(240_000, 7_050_000, 0, None).is_err());
        file.apply_receiver(240_000, 14_050_000, -3_000, None)
            .unwrap();
        assert_eq!(file.slices[0].offset_hz, -3_000);
    }
    #[test]
    fn config_file_accepts_exactly_the_byte_limit() {
        use crate::settings::MAX_CONFIG_BYTES;
        let file = tempfile::NamedTempFile::new().unwrap();
        file.as_file().set_len(MAX_CONFIG_BYTES as u64).unwrap();
        assert_eq!(read_file(file.path()).unwrap().len(), MAX_CONFIG_BYTES);
        file.as_file().set_len(MAX_CONFIG_BYTES as u64 + 1).unwrap();
        assert_eq!(
            read_file(file.path()).unwrap_err().to_string(),
            "config file exceeds size limit"
        );
    }

    #[test]
    fn rejects_non_regular_config_paths() {
        let temp = tempfile::tempdir().unwrap();
        assert!(
            load_config(temp.path())
                .err()
                .unwrap()
                .to_string()
                .contains("not a regular config file")
        );
        #[cfg(unix)]
        assert!(
            load_config(Path::new("/dev/null"))
                .err()
                .unwrap()
                .to_string()
                .contains("not a regular config file")
        );
    }

    #[test]
    fn replay_clock_checks_utc_year_during_plan_validation() {
        let example = include_str!("../../../examples/m1-file.yaml");
        for (start, valid) in [
            ("0000-01-01T00:59:59.999999999+01:00", false),
            ("0000-01-01T01:00:00+01:00", true),
            ("9999-12-31T22:59:59.999999999-01:00", true),
            ("9999-12-31T23:00:00-01:00", false),
        ] {
            let yaml = example.replace("2026-12-04T12:00:00Z", start);
            let config: Config = serde_saphyr::from_str(&yaml).unwrap();
            assert_eq!(parse_config(&yaml).is_ok(), valid, "{start}");
            assert_eq!(validate(&config, false).is_ok(), valid, "{start}");
            assert_eq!(validate_desktop(&config).is_ok(), valid, "{start}");
        }
    }

    #[test]
    fn replay_clock_checks_the_configured_loopback_sample_count() {
        let mut config = parse_config(include_str!("../../../examples/m1-file.yaml")).unwrap();
        for samples in [1, 2] {
            config.source = Source::Driver {
                driver: "loopback".into(),
                rate: 240_000,
                freq_hz: 14_050_000,
                settings: DriverSettings(serde_json::json!({
                    "samples": samples, "i": 0.0, "q": 0.0,
                    "start_utc": "9999-12-31T23:59:59.999999999Z",
                })),
            };
            assert_eq!(validate(&config, false).is_ok(), samples == 1);
        }
    }

    #[test]
    fn validates_the_full_usb_passband_before_capture() {
        let mut config = parse_config(include_str!("../../../examples/m1-file.yaml")).unwrap();
        for (center, offset, valid) in [
            (0, 1, false),
            (1, -1, false),
            (1, 0, true),
            (i64::MAX, -3_500, true),
            (i64::MAX, -3_499, false),
            (i64::MAX - 3_500, 0, true),
            (i64::MAX - 3_499, 0, false),
            (i64::MAX - 120_000, 116_500, true),
            (i64::MAX - 119_999, 116_500, false),
            (i64::MAX, 1, false),
        ] {
            let Source::File { freq_hz, .. } = &mut config.source else {
                unreachable!();
            };
            *freq_hz = center;
            config.slices[0].offset_hz = offset;
            for result in [validate(&config, false), validate_desktop(&config)] {
                assert_eq!(result.is_ok(), valid, "{center} + {offset}: {result:?}");
            }
        }
    }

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
            good.replace("mode: FT8", "mode: JS8"),
            good.replace("mode: FT8", "mode: ft4"),
        ] {
            assert!(parse_config(&bad).map_or(true, |c| validate(&c, false).is_err()));
        }
    }

    #[test]
    fn multiple_receive_slices_are_strict_and_applied_atomically() {
        let yaml = include_str!("../../../examples/m1-file.yaml").replace(
            "decoder: jt9}]",
            "decoder: jt9}, {name: ft4, mode: FT4, offset_hz: 30000, decoder: jt9}]",
        );
        let mut config = parse_config(&yaml).unwrap();
        validate(&config, false).unwrap();
        assert_eq!(config.slices[0].mode, Mode::Ft8);
        assert_eq!(config.slices[1].mode, Mode::Ft4);
        config
            .apply_receiver(240_000, 14_050_000, 20_000, None)
            .unwrap();
        assert_eq!(config.slices[0].offset_hz, 20_000);
        assert_eq!(config.slices[1].offset_hz, 30_000);
        let mut live = parse_config(&include_str!("../../../examples/m1-rtl-tcp.yaml").replace(
            "decoder: jt9}]",
            "decoder: jt9}, {name: ft4, mode: FT4, offset_hz: 200000, decoder: jt9}]",
        ))
        .unwrap();
        validate(&live, true).unwrap();
        // The primary still fits the reduced sample rate; the secondary does not.
        assert!(live.apply_receiver(240_000, 14_050_000, 0, None).is_err());
        assert_eq!(live.source.rate_and_center(), (2_048_000, 14_050_000));
        assert_eq!(live.slices[0].offset_hz, 24_000);
        assert_eq!(live.slices[1].offset_hz, 200_000);
        for bad in [
            yaml.replace("name: ft4", "name: ft8"),
            yaml.replace("name: ft4", "name: ''"),
            yaml.replace("mode: FT4", "mode: CW"),
            yaml.replace("mode: FT4", "mode: FT4, bandwidth: 3000"),
            yaml.replace("offset_hz: 30000", "offset_hz: 120000"),
            yaml.replace("offset_hz: 30000", "offset_hz: 3.5"),
            yaml.replace("decoder: jt9}]", "decoder: other}]"),
            yaml.lines()
                .filter(|line| !line.starts_with("slices:"))
                .collect::<Vec<_>>()
                .join("\n")
                + "\nslices: []\n",
        ] {
            assert!(
                parse_config(&bad).map_or(true, |config| validate(&config, false).is_err()),
                "accepted {bad}"
            );
        }
    }
    #[test]
    fn cw_configuration_accepts_both_cw_decoders() {
        let yaml = include_str!("../../../examples/m1-file.yaml")
            .replace("mode: FT8", "mode: CW")
            .replace("decoder: jt9", "decoder: cw");
        let config = parse_config(&yaml).unwrap();
        assert_eq!(config.slices[0].mode, Mode::Cw);
        let vail = yaml.replace("decoder: cw", "decoder: vail");
        validate(&parse_config(&vail).unwrap(), false).unwrap();
        assert!(
            validate(
                &parse_config(&vail.replace("mode: CW", "mode: FT8")).unwrap(),
                false
            )
            .is_err()
        );
        validate(&config, false).unwrap();
        assert!(
            validate(
                &parse_config(&yaml.replace("decoder: cw", "decoder: jt9")).unwrap(),
                false
            )
            .is_err()
        );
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

    #[test]
    fn relative_iq_path_is_resolved_from_config_directory() {
        let temp = tempfile::Builder::new()
            .prefix("tdigi config ")
            .tempdir()
            .unwrap();
        let examples = temp.path().join("examples");
        let iq = temp.path().join("demo-iq");
        std::fs::create_dir(&examples).unwrap();
        std::fs::create_dir(&iq).unwrap();
        std::fs::write(iq.join("sample.cf32"), [0_u8; 8]).unwrap();
        let yaml = examples.join("m1-file.yaml");
        std::fs::write(&yaml, include_str!("../../../examples/m1-file.yaml")).unwrap();

        let config = load_config(&yaml).unwrap();
        validate(&config, false).unwrap();
        let cancel = Cancel::new();
        let mut source = open_source(config.source, &cancel).unwrap();
        assert_eq!(source.info().rate_hz, 240_000);
        assert_eq!(source.info().rf_center_hz, 14_050_000);
        assert_eq!(
            source.read_block(&cancel).unwrap().unwrap().samples.len(),
            1
        );
        assert!(source.read_block(&cancel).unwrap().is_none());
    }
}
