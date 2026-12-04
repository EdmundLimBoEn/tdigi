use crate::controller::CommandError;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use tdigi_core::{
    Cancel,
    config::{
        Config, Profile, Slice, SoapyGain, Source, load_config, open_source, validate_desktop,
    },
    decoder::Mode,
    slice::validate_channel,
    source::{Gain, IqSource},
};

#[cfg(feature = "soapy")]
pub use tdigi_core::source::soapy::Capabilities;
#[cfg(feature = "soapy")]
use tdigi_core::source::soapy::{self, DeviceDescriptor, SoapySource};
#[cfg(not(feature = "soapy"))]
#[derive(Clone, Serialize)]
pub enum Capabilities {}

#[cfg(feature = "soapy")]
pub const ENABLED: &[&str] = &["file", "rtlTcp", "soapy"];
#[cfg(not(feature = "soapy"))]
pub const ENABLED: &[&str] = &["file", "rtlTcp"];

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub enum GainSetting {
    Auto,
    DriverDefault,
    ManualDb(f64),
}

impl From<SoapyGain> for GainSetting {
    fn from(value: SoapyGain) -> Self {
        match value {
            SoapyGain::Auto => Self::Auto,
            SoapyGain::DriverDefault => Self::DriverDefault,
            SoapyGain::ManualDb(db) => Self::ManualDb(db),
        }
    }
}

impl From<GainSetting> for SoapyGain {
    fn from(value: GainSetting) -> Self {
        match value {
            GainSetting::Auto => Self::Auto,
            GainSetting::DriverDefault => Self::DriverDefault,
            GainSetting::ManualDb(db) => Self::ManualDb(db),
        }
    }
}

#[derive(Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum Selection {
    File {
        config_path: PathBuf,
    },
    RtlTcp {
        endpoint: String,
        profile: RtlProfile,
        converter_offset_hz: Option<i64>,
    },
    Soapy {
        id: String,
        channel: usize,
    },
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RtlProfile {
    Tuner,
    DirectQ,
    Converter,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Receiver {
    pub rate_hz: u32,
    pub center_hz: i64,
    pub offset_hz: i64,
    pub gain: Option<GainSetting>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Requested {
    pub source: &'static str,
    pub direct_sampling: bool,
    pub label: String,
    pub rate_hz: u32,
    pub center_hz: i64,
    pub offset_hz: i64,
    pub dial_hz: i64,
    pub gain: Option<GainSetting>,
    pub slices: Vec<RequestedSlice>,
    pub planned_slices: Vec<RequestedSlice>,
    pub station_call: Option<String>,
    pub decoder_fallback: Option<PathBuf>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RequestedSlice {
    pub name: String,
    pub mode: String,
    pub offset_hz: i64,
    pub dial_hz: i64,
    pub decoder: String,
    pub decoder_available: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScannedDevice {
    id: String,
    driver: String,
    serial: String,
    label: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Scan {
    pub soapy_available: bool,
    pub devices: Vec<ScannedDevice>,
}

#[derive(Clone, Default)]
pub struct Catalog {
    #[cfg(feature = "soapy")]
    generation: u64,
    #[cfg(feature = "soapy")]
    devices: Vec<DeviceDescriptor>,
}

impl Catalog {
    pub fn scan(&mut self, cancel: &Cancel) -> Result<Scan, CommandError> {
        #[cfg(feature = "soapy")]
        {
            self.generation += 1;
            self.devices.clear();
            self.devices = soapy::enumerate(cancel).map_err(probe_error)?;
            let devices = self
                .devices
                .iter()
                .enumerate()
                .map(|(i, d)| ScannedDevice {
                    id: format!("{}/{i}", self.generation),
                    driver: d.driver.clone(),
                    serial: d.serial.clone(),
                    label: d.receiver_label(),
                })
                .collect();
            Ok(Scan {
                soapy_available: true,
                devices,
            })
        }
        #[cfg(not(feature = "soapy"))]
        {
            let _ = cancel;
            Ok(Scan {
                soapy_available: false,
                devices: Vec::new(),
            })
        }
    }

    #[cfg(feature = "soapy")]
    fn device(&self, id: &str) -> Result<DeviceDescriptor, CommandError> {
        self.devices
            .iter()
            .enumerate()
            .find(|(i, _)| id == format!("{}/{i}", self.generation))
            .map(|(_, d)| d.clone())
            .ok_or_else(|| {
                CommandError::new(
                    "StaleDevice",
                    "Device selection expired. Scan again.",
                    Some("id"),
                )
            })
    }
}

fn config_error(error: impl ToString) -> CommandError {
    CommandError::new("Config", error, Some("receiver"))
}

#[cfg(feature = "soapy")]
fn probe_error(error: impl ToString) -> CommandError {
    CommandError::new("Probe", error, Some("source"))
}

#[cfg(not(feature = "soapy"))]
fn unavailable() -> CommandError {
    CommandError::new(
        "Unavailable",
        "This build has no native SoapySDR support. Select file or rtl_tcp.",
        Some("source"),
    )
}

fn receive_slices(rate_hz: u32, center_hz: i64, offset_hz: i64) -> Vec<Slice> {
    let mut slices = vec![Slice {
        name: "ft8".into(),
        mode: Mode::Ft8,
        decoder: "jt9".into(),
        offset_hz,
    }];
    // Activate implemented band slices only when the actual IQ passband covers them.
    let Some(band) = center_hz.checked_add(offset_hz).and_then(|dial| {
        tdigi_core::bands::PRESETS
            .iter()
            .find(|band| band.ft8_hz == dial)
    }) else {
        return slices;
    };
    for preset in band.slices() {
        let mode = match preset.mode {
            "FT4" => Mode::Ft4,
            "CW" => Mode::Cw,
            _ => continue,
        };
        if let Some(offset_hz) = (band.center_hz + preset.offset_hz).checked_sub(center_hz)
            && validate_channel(rate_hz, offset_hz).is_ok()
        {
            slices.push(Slice {
                name: preset.name.into(),
                mode,
                decoder: preset.decoder.into(),
                offset_hz,
            });
        }
    }
    slices
}

fn receive_plan(source: Source, offset_hz: i64) -> Config {
    let (rate, center) = source.rate_and_center();
    Config::new(source, receive_slices(rate, center, offset_hz))
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum SliceLayout {
    BandPreset { meters: u16 },
    YamlImport,
    UserEdit,
}

fn same_slices(actual: &[Slice], expected: &[Slice]) -> bool {
    actual.len() == expected.len()
        && actual.iter().zip(expected).all(|(actual, expected)| {
            actual.name == expected.name
                && actual.mode == expected.mode
                && actual.decoder == expected.decoder
                && actual.offset_hz == expected.offset_hz
        })
}

// Before CW support the desktop picker generated exactly the FT8/FT4 plan.
fn previous_slices(rate: u32, center: i64, offset: i64) -> Vec<Slice> {
    let mut previous = receive_slices(rate, center, offset);
    previous.retain(|slice| slice.mode != Mode::Cw);
    previous
}

impl SliceLayout {
    fn infer(config: &Config, path: Option<&std::path::Path>) -> Self {
        if path.is_some() {
            return Self::YamlImport;
        }
        if !config.source.is_live() || config.slices.is_empty() {
            return Self::UserEdit;
        }
        let (rate, center) = config.source.rate_and_center();
        for band in tdigi_core::bands::PRESETS {
            let Some(offset) = band.ft8_hz.checked_sub(center) else {
                continue;
            };
            let expected = receive_slices(rate, center, offset);
            if same_slices(&config.slices, &expected)
                || same_slices(&config.slices, &previous_slices(rate, center, offset))
            {
                return Self::BandPreset {
                    meters: band.meters,
                };
            }
        }
        Self::UserEdit
    }

    fn migrate_to_v2(self, config: &mut Config) {
        if let Self::BandPreset { meters } = self
            && config.source.is_live()
            && let Some(band) = tdigi_core::bands::preset(meters)
        {
            let (rate, center) = config.source.rate_and_center();
            if let Some(offset) = band.ft8_hz.checked_sub(center)
                && same_slices(&config.slices, &previous_slices(rate, center, offset))
            {
                config.slices = receive_slices(rate, center, offset);
            }
        }
    }
}

#[derive(Clone)]
pub struct Applied {
    pub config: Config,
    slice_layout: SliceLayout,
    pub path: Option<PathBuf>,
    pub decoder_fallback: Option<PathBuf>,
    pub capabilities: Option<Capabilities>,
    #[cfg(feature = "soapy")]
    device: Option<DeviceDescriptor>,
}

#[derive(Serialize, Deserialize)]
struct SavedReceiver {
    #[serde(default)]
    version: u32,
    #[serde(default)]
    slice_layout: Option<SliceLayout>,
    config: Config,
    path: Option<PathBuf>,
    decoder_fallback: Option<PathBuf>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum PersistedReceiver {
    Current(SavedReceiver),
    Legacy(Config),
}

impl Applied {
    fn new(config: Config, path: Option<PathBuf>, slice_layout: SliceLayout) -> Self {
        Self {
            config,
            slice_layout,
            path,
            decoder_fallback: None,
            capabilities: None,
            #[cfg(feature = "soapy")]
            device: None,
        }
    }

    pub fn from_path(
        path: PathBuf,
        replay_only: bool,
        cancel: &Cancel,
    ) -> Result<Self, CommandError> {
        let path = std::path::absolute(path).map_err(config_error)?;
        let config =
            load_config(&path).map_err(|e| CommandError::new("Config", e, Some("configPath")))?;
        if replay_only && config.source.is_live() {
            return Err(CommandError::new(
                "Config",
                "Replay requires a file source",
                Some("configPath"),
            ));
        }
        Self::from_config(config, Some(path), SliceLayout::YamlImport, cancel)
    }

    fn from_config(
        config: Config,
        path: Option<PathBuf>,
        slice_layout: SliceLayout,
        cancel: &Cancel,
    ) -> Result<Self, CommandError> {
        let applied = if let Source::Soapy {
            driver,
            serial,
            channel,
            ..
        } = &config.source
        {
            #[cfg(feature = "soapy")]
            {
                let device = soapy::resolve(driver, serial, cancel).map_err(probe_error)?;
                let caps = soapy::probe(&device, *channel, cancel).map_err(probe_error)?;
                Self {
                    config,
                    slice_layout,
                    path,
                    decoder_fallback: None,
                    capabilities: Some(caps),
                    device: Some(device),
                }
            }
            #[cfg(not(feature = "soapy"))]
            {
                let _ = (driver, serial, channel, cancel);
                return Err(unavailable());
            }
        } else {
            Self::new(config, path, slice_layout)
        };
        applied.validate()?;
        Ok(applied)
    }

    pub fn restore(path: &std::path::Path, cancel: &Cancel) -> Result<Option<Self>, CommandError> {
        let file = match std::fs::File::open(path) {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(config_error(error)),
        };
        let saved: PersistedReceiver = serde_json::from_reader(file).map_err(config_error)?;
        let (mut config, path, decoder_fallback, slice_layout, version) = match saved {
            PersistedReceiver::Current(saved) => {
                let layout = match saved.version {
                    0 => SliceLayout::infer(&saved.config, saved.path.as_deref()),
                    1 | 2 => saved
                        .slice_layout
                        .ok_or_else(|| config_error("Missing saved slice layout"))?,
                    _ => return Err(config_error("Unsupported saved receiver version")),
                };
                (
                    saved.config,
                    saved.path,
                    saved.decoder_fallback,
                    layout,
                    saved.version,
                )
            }
            PersistedReceiver::Legacy(config) => {
                let layout = SliceLayout::infer(&config, None);
                (config, None, None, layout, 0)
            }
        };
        if version < 2 && path.is_none() {
            slice_layout.migrate_to_v2(&mut config);
        }
        let mut applied = Self::from_config(config, path, slice_layout, cancel)?;
        applied.decoder_fallback = decoder_fallback;
        Ok(Some(applied))
    }

    pub fn persist(&self, path: &std::path::Path) -> Result<(), CommandError> {
        use std::io::Write;
        let parent = path
            .parent()
            .ok_or_else(|| config_error("Invalid config path"))?;
        std::fs::create_dir_all(parent).map_err(config_error)?;
        let mut tmp = tempfile::NamedTempFile::new_in(parent).map_err(config_error)?;
        serde_json::to_writer(
            tmp.as_file_mut(),
            &SavedReceiver {
                version: 2,
                slice_layout: Some(self.slice_layout),
                config: self.config.clone(),
                path: self.path.clone(),
                decoder_fallback: self.decoder_fallback.clone(),
            },
        )
        .map_err(config_error)?;
        tmp.flush().map_err(config_error)?;
        tmp.as_file().sync_all().map_err(config_error)?;
        tmp.persist(path).map_err(config_error)?;
        Ok(())
    }

    pub fn auto_detect(cancel: &Cancel) -> Result<Option<Self>, CommandError> {
        #[cfg(feature = "soapy")]
        {
            let catalog = Catalog {
                generation: 1,
                devices: soapy::enumerate_driver("rtlsdr", cancel).map_err(probe_error)?,
            };
            let candidate = catalog
                .devices
                .iter()
                .position(|d| d.profile().hf_upconverter);
            if let Some(index) = candidate {
                let device = &catalog.devices[index];
                // Reuse the exact selector rules used when restoring the persisted plan.
                soapy::resolve(&device.driver, &device.serial, cancel).map_err(probe_error)?;
                return Self::select(
                    Selection::Soapy {
                        id: format!("{}/{index}", catalog.generation),
                        channel: 0,
                    },
                    &catalog,
                    cancel,
                )
                .map(Some);
            }
        }
        #[cfg(not(feature = "soapy"))]
        let _ = cancel;
        Ok(None)
    }

    pub fn select(
        selection: Selection,
        catalog: &Catalog,
        cancel: &Cancel,
    ) -> Result<Self, CommandError> {
        #[cfg(not(feature = "soapy"))]
        let _ = (catalog, cancel);
        let applied = match selection {
            Selection::File { config_path } => return Self::from_path(config_path, false, cancel),
            Selection::RtlTcp {
                endpoint,
                profile,
                converter_offset_hz,
            } => {
                let source = Source::RtlTcp {
                    endpoint,
                    rate: 2_048_000,
                    freq_hz: 14_050_000,
                    receiver_profile: match profile {
                        RtlProfile::Tuner => Profile::Tuner,
                        RtlProfile::DirectQ => Profile::DirectQ,
                        RtlProfile::Converter => Profile::Converter,
                    },
                    converter_offset_hz,
                    converter_offset_mhz: None,
                    invert: false,
                    bias_tee: false,
                    ppm: 0,
                    gain: "auto".into(),
                };
                let config = receive_plan(source, 24_000);
                let layout = SliceLayout::infer(&config, None);
                Self::new(config, None, layout)
            }
            Selection::Soapy { id, channel } => {
                #[cfg(feature = "soapy")]
                {
                    let device = catalog.device(&id)?;
                    let caps = soapy::probe(&device, channel, cancel).map_err(probe_error)?;
                    let (rate, freq_hz, gain) = native_defaults(&caps)?;
                    let config = receive_plan(
                        Source::Soapy {
                            driver: device.driver.clone(),
                            serial: device.serial.clone(),
                            channel,
                            rate,
                            freq_hz,
                            gain,
                        },
                        if rate >= 55_000 { 24_000 } else { 0 },
                    );
                    let slice_layout = SliceLayout::infer(&config, None);
                    Self {
                        config,
                        slice_layout,
                        path: None,
                        decoder_fallback: None,
                        device: Some(device),
                        capabilities: Some(caps),
                    }
                }
                #[cfg(not(feature = "soapy"))]
                {
                    let _ = (id, channel);
                    return Err(unavailable());
                }
            }
        };
        applied.validate()?;
        Ok(applied)
    }

    fn validate(&self) -> Result<(), CommandError> {
        if matches!(self.config.source, Source::RtlTcp { bias_tee: true, .. }) {
            return Err(CommandError::new(
                "Config",
                "Desktop receive requires bias_tee: false",
                Some("biasTee"),
            ));
        }
        validate_desktop(&self.config).map_err(config_error)?;
        #[cfg(feature = "soapy")]
        if let (
            Some(caps),
            Source::Soapy {
                rate,
                freq_hz,
                gain,
                ..
            },
        ) = (&self.capabilities, &self.config.source)
        {
            caps.validate(*rate, *freq_hz, *gain)
                .map_err(config_error)?;
        }
        Ok(())
    }

    pub fn updated(&self, receiver: Receiver) -> Result<Self, CommandError> {
        let mut updated = self.clone();
        let requested = self.requested();
        let layout_changed = receiver.rate_hz != requested.rate_hz
            || receiver.center_hz != requested.center_hz
            || receiver.offset_hz != requested.offset_hz;
        if layout_changed {
            updated.slice_layout = SliceLayout::UserEdit;
        }
        updated
            .config
            .apply_receiver(
                receiver.rate_hz,
                receiver.center_hz,
                receiver.offset_hz,
                receiver.gain.map(Into::into),
            )
            .map_err(config_error)?;
        updated.validate()?;
        Ok(updated)
    }

    pub fn updated_band(&self, band: tdigi_core::bands::BandPreset) -> Result<Self, CommandError> {
        let rate = tdigi_core::bands::PRESET_RATE;
        #[cfg(feature = "soapy")]
        let rate = if self.capabilities.as_ref().is_some_and(|caps| {
            !caps
                .rates
                .iter()
                .any(|range| range.contains(f64::from(rate)))
        }) {
            self.config.source.rate_and_center().0
        } else {
            rate
        };
        self.updated_band_at_rate(band, rate)
    }

    pub fn updated_band_at_rate(
        &self,
        band: tdigi_core::bands::BandPreset,
        rate: u32,
    ) -> Result<Self, CommandError> {
        let mut updated = self.clone();
        if !updated.config.source.is_live() {
            return Err(config_error("Band presets require a live source"));
        }
        // Only activate decoders implemented by this build. The preset retains
        // the other mode dials for future decoder integrations.
        updated.slice_layout = SliceLayout::BandPreset {
            meters: band.meters,
        };
        updated.config.slices = receive_slices(rate, band.center_hz, band.ft8_hz - band.center_hz);
        updated
            .config
            .apply_receiver(rate, band.center_hz, band.ft8_hz - band.center_hz, None)
            .map_err(config_error)?;
        updated.validate()?;
        Ok(updated)
    }

    pub fn requested(&self) -> Requested {
        let (source, label, rate_hz, center_hz, gain) = match &self.config.source {
            Source::File {
                path,
                rate,
                freq_hz,
                ..
            } => ("file", path.display().to_string(), *rate, *freq_hz, None),
            Source::RtlTcp {
                endpoint,
                rate,
                freq_hz,
                ..
            } => {
                let rtl = self
                    .config
                    .source
                    .rtl_config()
                    .expect("validated rtl_tcp settings");
                (
                    "rtlTcp",
                    endpoint.clone(),
                    *rate,
                    *freq_hz,
                    Some(match rtl.gain {
                        Gain::Auto => GainSetting::Auto,
                        Gain::Manual(g) => GainSetting::ManualDb(f64::from(g) / 10.0),
                    }),
                )
            }
            Source::Soapy {
                driver,
                serial,
                channel,
                rate,
                freq_hz,
                gain,
            } => (
                "soapy",
                {
                    #[cfg(feature = "soapy")]
                    let driver = self
                        .device
                        .as_ref()
                        .filter(|d| d.driver == "rtlsdr")
                        .map(DeviceDescriptor::receiver_label)
                        .unwrap_or_else(|| driver.clone());
                    format!("{driver} {serial} · RX {channel}")
                },
                *rate,
                *freq_hz,
                Some((*gain).into()),
            ),
        };
        let offset_hz = self.config.slices[0].offset_hz;
        let dial_hz = center_hz + offset_hz;
        let slices: Vec<_> = self
            .config
            .slices
            .iter()
            .map(|slice| RequestedSlice {
                name: slice.name.clone(),
                mode: slice.mode.to_string(),
                offset_hz: slice.offset_hz,
                dial_hz: center_hz + slice.offset_hz,
                decoder: slice.decoder.clone(),
                decoder_available: false,
            })
            .collect();
        let planned_slices = if self.config.source.is_live() {
            tdigi_core::bands::PRESETS
                .iter()
                .find(|band| band.ft8_hz == dial_hz)
                .map(|band| {
                    band.slices()
                        .filter(|slice| {
                            !slices
                                .iter()
                                .any(|configured| configured.mode == slice.mode)
                        })
                        .map(|slice| {
                            let dial_hz = band.center_hz + slice.offset_hz;
                            RequestedSlice {
                                name: slice.name.into(),
                                mode: slice.mode.into(),
                                offset_hz: dial_hz - center_hz,
                                dial_hz,
                                decoder: slice.decoder.into(),
                                decoder_available: false,
                            }
                        })
                        .collect()
                })
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        Requested {
            direct_sampling: matches!(
                self.config.source,
                Source::RtlTcp {
                    receiver_profile: Profile::DirectQ,
                    ..
                }
            ),
            source,
            label,
            rate_hz,
            center_hz,
            offset_hz,
            dial_hz,
            gain,
            slices,
            planned_slices,
            station_call: self.config.station_call().map(str::to_owned),
            decoder_fallback: self.decoder_fallback.clone(),
        }
    }

    pub fn open(&self, cancel: &Cancel) -> tdigi_core::Result<Box<dyn IqSource>> {
        #[cfg(feature = "soapy")]
        if let (
            Some(device),
            Source::Soapy {
                channel,
                rate,
                freq_hz,
                gain,
                ..
            },
        ) = (&self.device, &self.config.source)
        {
            return Ok(Box::new(SoapySource::open(
                device, *channel, *rate, *freq_hz, *gain, cancel,
            )?));
        }
        open_source(self.config.source.clone(), cancel)
    }
}

#[cfg(feature = "soapy")]
fn native_defaults(caps: &Capabilities) -> Result<(u32, i64, SoapyGain), CommandError> {
    // Rates on the DSP grid are exact integer multiples of 50 Hz. Some
    // modules advertise a list of discrete rates, others a continuous range.
    let gain = if caps.auto_gain {
        SoapyGain::Auto
    } else {
        SoapyGain::DriverDefault
    };
    let rate = std::iter::once(2_048_000)
        .chain((12_000..=3_200_000).step_by(50))
        .find(|rate| caps.rates.iter().any(|r| r.contains(f64::from(*rate))))
        .ok_or_else(|| config_error("Device has no sample rate on the supported FT8 DSP grid"))?;
    let centers = [14_050_000, 7_050_000]
        .into_iter()
        .chain(caps.frequencies.iter().flat_map(|r| {
            let lower = r.minimum.max(1.0).ceil();
            // A stepped tuner starting at zero may have its first positive RF
            // setting many Hz above the first positive integer.
            let first_step = if r.step > 0.0 {
                r.minimum + ((lower - r.minimum) / r.step).ceil() * r.step
            } else {
                lower
            };
            [lower as i64, first_step.round() as i64]
        }));
    let center = centers
        .filter(|c| *c > 0)
        .find(|c| caps.frequencies.iter().any(|r| r.contains(*c as f64)))
        .ok_or_else(|| config_error("Device has no supported whole-Hz RF center"))?;
    Ok((rate, center, gain))
}

#[cfg(test)]
mod migration_tests {
    use super::*;

    #[test]
    fn exact_legacy_soapy_layout_migrates_once() {
        let mut config: Config = serde_json::from_value(serde_json::json!({
            "swl": true,
            "source": {"type": "soapy", "driver": "rtlsdr", "serial": "00000001",
                "channel": 0, "rate": 240000, "freq_hz": 7010000, "gain": "auto"},
            "slices": [
                {"name": "ft8", "mode": "FT8", "offset_hz": 64000, "decoder": "jt9"},
                {"name": "ft4", "mode": "FT4", "offset_hz": 37500, "decoder": "jt9"}
            ]
        }))
        .unwrap();
        let layout = SliceLayout::infer(&config, None);
        assert!(matches!(layout, SliceLayout::BandPreset { meters: 40 }));
        let source = serde_json::to_value(&config.source).unwrap();
        layout.migrate_to_v2(&mut config);
        assert_eq!(
            config
                .slices
                .iter()
                .map(|s| (s.name.as_str(), s.offset_hz))
                .collect::<Vec<_>>(),
            vec![("ft8", 64000), ("ft4", 37500), ("cw", 19300)]
        );
        assert_eq!(serde_json::to_value(&config.source).unwrap(), source);
        let migrated = serde_json::to_value(&config).unwrap();
        layout.migrate_to_v2(&mut config);
        assert_eq!(serde_json::to_value(&config).unwrap(), migrated);
    }
}
