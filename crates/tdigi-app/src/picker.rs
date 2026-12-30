use crate::controller::CommandError;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
#[cfg(any(feature = "audio-output", test))]
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};
use tdigi_core::{
    Cancel,
    config::{
        Config, DriverSettings, Profile, Slice, SoapyGain, Source, open_source, validate_desktop,
    },
    decoder::Mode,
    settings::Settings,
    source::{Gain, IqSource},
};

#[cfg(feature = "soapy")]
pub use tdigi_core::source::soapy::Capabilities;
#[cfg(feature = "soapy")]
use tdigi_core::source::soapy::{self, DeviceDescriptor, SoapySource};
#[cfg(not(feature = "soapy"))]
#[derive(Clone, Serialize)]
pub enum Capabilities {}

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
    #[serde(rename = "ic7760-iq")]
    Ic7760Iq {},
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
    WebSdr {
        url: String,
        #[serde(default)]
        extra_slices: Vec<ExtraKiwiSelection>,
        #[serde(default)]
        allow_shared_receiver: bool,
        password: Option<String>,
        opted_in: bool,
    },
    Driver {
        driver: String,
        settings: serde_json::Value,
        rate_hz: u32,
        center_hz: i64,
    },
    UsbAudio {
        settings: tdigi_core::radio::registry::usb_audio::Settings,
        rate_hz: u32,
        center_hz: i64,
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
        #[serde(default)]
        radio_scope: bool,
    },
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ExtraKiwiSelection {
    pub url: String,
    pub mode: tdigi_core::decoder::Mode,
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
    pub live: bool,
    pub direct_sampling: bool,
    pub zero_offset_only: bool,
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
impl RequestedSlice {
    fn new(slice: &Slice, center_hz: i64) -> Self {
        Self {
            name: slice.name.clone(),
            mode: slice.mode.to_string(),
            offset_hz: slice.offset_hz,
            dial_hz: center_hz + slice.offset_hz,
            decoder: slice.decoder.clone(),
            decoder_available: false,
            inactive_reason: None,
            profile: slice.mode.profile(),
        }
    }
}

impl Requested {
    pub(crate) fn replace_kiwi_slices(&mut self, prefix: &str, center_hz: i64, slices: &[Slice]) {
        let Some(start) = self.slices.iter().position(|s| s.name.starts_with(prefix)) else {
            return;
        };
        let count = self.slices[start..]
            .iter()
            .take_while(|s| s.name.starts_with(prefix))
            .count();
        self.slices.splice(
            start..start + count,
            slices.iter().map(|s| RequestedSlice::new(s, center_hz)),
        );
    }

    pub fn follow_dial(&mut self, center: i64) {
        self.center_hz = center;
        self.dial_hz = center + self.offset_hz;
        self.planned_slices.clear();
        for slice in &mut self.slices {
            slice.dial_hz = center + slice.offset_hz;
        }
    }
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
    #[serde(skip_serializing_if = "Option::is_none")]
    pub inactive_reason: Option<tdigi_core::config::InactiveReason>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile: Option<&'static str>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScannedDevice {
    id: String,
    driver: String,
    serial: String,
    #[cfg(feature = "soapy")]
    model: soapy::ReceiverModel,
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
            if self.devices.is_empty() {
                // No devices because the setup is wrong, not because nothing is plugged in.
                if let Some(reason) = soapy::explain_empty_scan() {
                    return Err(probe_error(reason));
                }
            }
            let devices = self
                .devices
                .iter()
                .enumerate()
                .map(|(i, d)| ScannedDevice {
                    id: format!("{}/{i}", self.generation),
                    driver: d.driver.clone(),
                    serial: d.serial.clone(),
                    model: d.profile().model,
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

/// Plain-text SoapySDR report for the hidden --soapy-diagnostics flag.
/// The flag is true when the library loaded and every plugin was accepted.
pub fn soapy_report() -> (String, bool) {
    #[cfg(feature = "soapy")]
    {
        let report = soapy::diagnostics();
        (report.render(), report.healthy())
    }
    #[cfg(not(feature = "soapy"))]
    {
        ("This build has no native SoapySDR support.\n".into(), false)
    }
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

fn receive_plan(source: Source, offset_hz: i64) -> Config {
    Config::new(
        source,
        vec![Slice {
            name: "ft8".into(),
            mode: Mode::Ft8,
            decoder: "jt9".into(),
            offset_hz,
        }],
    )
}

#[derive(Clone)]
pub struct Applied {
    pub config: Config,
    pub path: Option<PathBuf>,
    pub imported_settings: Option<Settings>,
    pub decoder_fallback: Option<PathBuf>,
    pub capabilities: Option<Capabilities>,
    #[cfg(feature = "soapy")]
    device: Option<DeviceDescriptor>,
}

impl Applied {
    #[cfg(feature = "soapy")]
    pub fn soapy_model(&self) -> Option<soapy::ReceiverModel> {
        self.device.as_ref().map(|d| d.profile().model)
    }

    fn new(config: Config, path: Option<PathBuf>) -> Self {
        Self {
            config,
            path,
            imported_settings: None,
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
        let settings = Settings::load_cancellable(&path, false, cancel)
            .map_err(|e| CommandError::new("Config", e, Some("configPath")))?;
        let config = settings.runtime_cancellable(cancel).map_err(config_error)?;
        if replay_only && config.source.is_live() {
            return Err(CommandError::new(
                "Config",
                "Replay requires a file source",
                Some("configPath"),
            ));
        }
        let mut applied = Self::from_config(config, Some(path), cancel)?;
        applied.imported_settings = Some(settings);
        Ok(applied)
    }

    pub(crate) fn from_settings(
        settings: &Settings,
        cancel: &Cancel,
    ) -> Result<Self, CommandError> {
        let config = settings.runtime_cancellable(cancel).map_err(config_error)?;
        let mut applied = Self::from_config(config, settings.imported_config.clone(), cancel)?;
        applied.decoder_fallback = settings.decode.fallback_path.clone();
        Ok(applied)
    }

    pub(crate) fn from_config(
        config: Config,
        path: Option<PathBuf>,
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
                    path,
                    imported_settings: None,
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
            Self::new(config, path)
        };
        applied.validate()?;
        Ok(applied)
    }

    #[cfg(test)]
    pub fn restore(path: &std::path::Path, cancel: &Cancel) -> Result<Option<Self>, CommandError> {
        if !path.exists() {
            return Ok(None);
        }
        let settings = Settings::load_cancellable(path, true, cancel).map_err(config_error)?;
        Self::from_settings(&settings, cancel).map(Some)
    }

    #[cfg(all(test, feature = "soapy", any(target_os = "linux", target_os = "macos")))]
    pub fn persist(&self, path: &std::path::Path) -> Result<(), CommandError> {
        let mut file = tdigi_core::settings::SettingsFile::load(path).map_err(config_error)?;
        let mut settings = file.settings.clone();
        settings.replace_runtime(self.config.clone());
        settings.imported_config = self.path.clone();
        settings.decode.fallback_path = self.decoder_fallback.clone();
        file.save(settings).map_err(config_error)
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
                    true,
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
        js8_visible: bool,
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
                Self::new(receive_plan(source, 24_000), None)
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
                    Self {
                        config,
                        path: None,
                        imported_settings: None,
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
            Selection::WebSdr {
                url,
                extra_slices,
                allow_shared_receiver,
                password,
                opted_in,
            } => {
                if !opted_in {
                    return Err(CommandError::new(
                        "Config",
                        "Confirm permission to connect to this receiver.",
                        Some("optedIn"),
                    ));
                }
                let url = tdigi_core::source::kiwi::receiver_url(&url).map_err(config_error)?;
                // Even a single receiver can include JS8 on the selected band. Cache
                // qualification before the controller locks its settings to save it.
                let js8 = !js8_visible
                    || tdigi_core::js8::available_cancellable(cancel).map_err(config_error)?;
                let extra_slices = extra_slices
                    .into_iter()
                    .map(|extra| {
                        let (center_hz, slices) = Settings::default()
                            .kiwi_slices(20, Some(extra.mode), 12_000, js8)
                            .map_err(config_error)?;
                        Ok(tdigi_core::source::multi_kiwi::KiwiSliceConfig {
                            url: tdigi_core::source::kiwi::receiver_url(&extra.url)
                                .map_err(config_error)?,
                            center_hz,
                            slices,
                        })
                    })
                    .collect::<Result<Vec<_>, CommandError>>()?;
                let source = Source::WebSdr {
                    extra_slices,
                    allow_shared_receiver,
                    url,
                    password: password
                        .filter(|password| !password.trim().is_empty())
                        .map(Into::into),
                    callsign: String::new(),
                    rate: 12_000,
                    freq_hz: 14_074_000,
                    low_cut_hz: -5_000,
                    high_cut_hz: 5_000,
                    opted_in: true,
                };
                Self::new(receive_plan(source, 0), None)
            }
            Selection::UsbAudio {
                settings,
                rate_hz,
                center_hz,
            } => Self::new(receive_plan(settings.source(rate_hz, center_hz), 0), None),
            Selection::Driver {
                driver,
                settings,
                rate_hz,
                center_hz,
            } => {
                let manifest = tdigi_core::radio::registry::driver_manifest(&driver)
                    .filter(|manifest| manifest.enabled && manifest.visible)
                    .ok_or_else(|| config_error("Driver unavailable. Select another source."))?;
                if !manifest.generic_settings {
                    return Err(config_error(
                        "Invalid driver settings. Check the receiver configuration.",
                    ));
                }
                let source = Source::Driver {
                    driver,
                    rate: rate_hz,
                    freq_hz: center_hz,
                    settings: DriverSettings(settings),
                };
                Self::new(receive_plan(source, 0), None)
            }
            Selection::Ic7760Iq {} => Self::new(
                receive_plan(tdigi_core::radio::registry::ic7760_iq::source(), 0),
                None,
            ),
            Selection::Ic7760 {
                port,
                virtual_port,
                baud,
                address,
                ptt_method,
                audio_device,
                audio_channel,
                receiver,
                radio_scope,
            } => {
                #[cfg(feature = "audio-output")]
                {
                    use tdigi_core::radio::{
                        audio_input,
                        ic7760::{Ic7760, SerialTransport},
                        interfaces::ReceiverId,
                    };

                    if port.is_empty()
                        || baud == 0
                        || !tdigi_core::radio::ic7760::valid_address(address)
                        || !matches!(virtual_port.as_str(), "a" | "b")
                        || !matches!(ptt_method.as_str(), "cat" | "rts" | "dtr")
                        || !matches!(receiver.as_str(), "main" | "sub")
                    {
                        return Err(config_error(
                            "Invalid radio settings. Check the port, address and baud rate.",
                        ));
                    }
                    let device = audio_device.clone();
                    let path = port.clone();
                    let selected = ReceiverId(receiver.clone());
                    let (rate, freq_hz) = probe_ic7760(
                        &AUDIO_PROBE_BUSY,
                        cancel,
                        probe_deadline(),
                        audio_channel,
                        move || audio_input::input_info(&device),
                        move || {
                            if radio_scope {
                                SerialTransport::open_scope(&path, baud)
                            } else {
                                SerialTransport::open(&path, baud)
                            }
                        },
                        move |serial| Ic7760::new(serial, address).frequency(&selected),
                    )?;
                    let source = Source::Ic7760 {
                        port,
                        virtual_port,
                        baud,
                        address,
                        ptt_method,
                        audio_device,
                        audio_channel,
                        receiver,
                        rate,
                        freq_hz,
                        secondary: None,
                        radio_scope,
                    };
                    Self::new(receive_plan(source, 0), None)
                }
                #[cfg(not(feature = "audio-output"))]
                {
                    let _ = (
                        port,
                        virtual_port,
                        baud,
                        address,
                        ptt_method,
                        audio_device,
                        audio_channel,
                        receiver,
                        radio_scope,
                    );
                    return Err(config_error(
                        "Audio input unavailable. Use a build with audio support.",
                    ));
                }
            }
        };
        applied.validate()?;
        Ok(applied)
    }

    pub(crate) fn validate(&self) -> Result<(), CommandError> {
        if matches!(self.config.source, Source::RtlTcp { bias_tee: true, .. }) {
            return Err(CommandError::new(
                "Config",
                "Desktop receive requires bias_tee: false",
                Some("biasTee"),
            ));
        }
        validate_desktop(&self.config).map_err(config_error)?;
        if matches!(self.config.source, Source::WebSdr { .. }) {
            // The saved source passed validation. Only My Call can differ at connection time.
            self.connection_source().kiwi_config().map_err(|_| {
                CommandError::new(
                    "Config",
                    "KiwiSDR accepts up to 16 characters in My Call (A–Z, 0–9 and /).",
                    Some("call"),
                )
            })?;
        }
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

    pub fn with_settings(&self, settings: &Settings) -> Result<Self, CommandError> {
        let mut next = self.clone();
        next.config = settings.runtime().map_err(config_error)?;
        next.path = settings.imported_config.clone();
        next.decoder_fallback = settings.decode.fallback_path.clone();
        next.validate()?;
        Ok(next)
    }

    pub fn idle_band_rate(&self) -> u32 {
        if let Source::WebSdr { rate, .. } | Source::Driver { rate, .. } = self.config.source {
            return rate;
        }
        let rate = tdigi_core::bands::PRESET_RATE;
        #[cfg(feature = "soapy")]
        if self.capabilities.as_ref().is_some_and(|caps| {
            !caps
                .rates
                .iter()
                .any(|range| range.contains(f64::from(rate)))
        }) {
            return self.config.source.rate_and_center().0;
        }
        rate
    }

    pub fn updated(&self, receiver: Receiver) -> Result<Self, CommandError> {
        let mut updated = self.clone();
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

    pub fn source_at(
        &self,
        rate_hz: u32,
        center_hz: i64,
        offset_hz: i64,
        gain: Option<GainSetting>,
    ) -> Result<Source, CommandError> {
        // Validate the source independently from the previous plan; the new plan
        // is resolved and validated as a whole before it reaches the receiver.
        let mut config = receive_plan(self.config.source.clone(), offset_hz);
        config
            .apply_receiver(rate_hz, center_hz, offset_hz, gain.map(Into::into))
            .map_err(config_error)?;
        Ok(config.source)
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
            Source::WebSdr {
                url, rate, freq_hz, ..
            } => ("webSdr", url.clone(), *rate, *freq_hz, None),
            Source::Driver {
                driver,
                rate,
                freq_hz,
                settings,
            } if driver == "usbAudio" => (
                if tdigi_core::radio::registry::usb_audio::is_af(&self.config.source) {
                    "usbAudio"
                } else {
                    "usbIq"
                },
                format!(
                    "{}{} · {}",
                    tdigi_core::radio::registry::usb_audio::native_model(&self.config.source)
                        .map(|m| format!("{} · ", m.label()))
                        .unwrap_or_default(),
                    settings.0["device"].as_str().unwrap_or("default"),
                    settings.0["channel"].as_str().unwrap_or("mono")
                ),
                *rate,
                *freq_hz,
                None,
            ),
            Source::Driver {
                driver,
                rate,
                freq_hz,
                ..
            } if driver == "ic7760-iq" => (
                "ic7760-iq",
                tdigi_core::radio::registry::ic7760_iq::LABEL.into(),
                *rate,
                *freq_hz,
                None,
            ),
            Source::Driver {
                driver,
                rate,
                freq_hz,
                ..
            } if driver == "openhpsdr" => ("openhpsdr", "OpenHPSDR".into(), *rate, *freq_hz, None),
            Source::Driver {
                driver,
                rate,
                freq_hz,
                ..
            } => (
                "driver",
                if driver == "smartsdr" {
                    tdigi_core::radio::smartsdr::MANIFEST.label.into()
                } else {
                    driver.clone()
                },
                *rate,
                *freq_hz,
                None,
            ),
            Source::Ic7760 {
                port,
                rate,
                freq_hz,
                radio_scope,
                ..
            } => (
                "ic7760",
                if *radio_scope {
                    format!("Icom IC-7760 radio scope · USB audio · {port}")
                } else {
                    format!("Icom IC-7760 {port}")
                },
                *rate,
                *freq_hz,
                None,
            ),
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
            .map(|slice| RequestedSlice::new(slice, center_hz))
            .collect();
        let mut slices = slices;
        if let Source::WebSdr { extra_slices, .. } = &self.config.source
            && !extra_slices.is_empty()
        {
            for slice in &mut slices {
                slice.name = format!("kiwi1-{}", slice.name);
            }
            for (id, extra) in extra_slices.iter().enumerate() {
                slices.extend(extra.slices.iter().map(|slice| {
                    let mut requested = RequestedSlice::new(slice, extra.center_hz);
                    requested.name = format!("kiwi{}-{}", id + 2, slice.name);
                    requested
                }));
            }
        }
        let zero_offset_only = self.config.source.requires_zero_offset();
        let planned_slices = self
            .config
            .inactive_slices
            .iter()
            .map(|(slice, reason)| {
                let mut planned = RequestedSlice::new(slice, center_hz);
                planned.inactive_reason = Some(*reason);
                planned
            })
            .collect();
        Requested {
            zero_offset_only,
            live: self.config.source.is_live(),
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

    pub(crate) fn connection_source(&self) -> Source {
        let mut source = self.config.source.clone();
        if let Source::WebSdr { callsign, .. } = &mut source
            && let Some(call) = self.config.station_call().filter(|call| !call.is_empty())
        {
            call.clone_into(callsign);
        }
        source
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
        open_source(self.connection_source(), cancel)
    }
}

#[cfg(feature = "audio-output")]
static AUDIO_PROBE_BUSY: AtomicBool = AtomicBool::new(false);

#[cfg(feature = "audio-output")]
fn probe_deadline() -> impl Fn() -> Duration + Copy {
    let deadline = Instant::now() + Duration::from_secs(5);
    move || deadline.saturating_duration_since(Instant::now())
}

#[cfg(feature = "audio-output")]
pub fn list_audio_inputs() -> Result<Vec<(String, String)>, CommandError> {
    scan_audio_inputs(
        &AUDIO_PROBE_BUSY,
        probe_deadline(),
        tdigi_core::radio::audio_input::devices,
    )
}

#[cfg(any(feature = "audio-output", test))]
fn scan_audio_inputs(
    busy: &'static AtomicBool,
    time_left: impl Fn() -> Duration + Send + Copy + 'static,
    devices: impl FnOnce() -> Vec<(String, String)> + Send + 'static,
) -> Result<Vec<(String, String)>, CommandError> {
    run_audio_probe(
        busy,
        &Cancel::new(),
        time_left,
        "Audio input scan timed out. Check your audio devices and try again.",
        "Could not list audio inputs. Try again.",
        move |_| Ok(devices()),
    )
}

#[cfg(any(feature = "audio-output", test))]
fn probe_ic7760<Port>(
    busy: &'static AtomicBool,
    cancel: &Cancel,
    time_left: impl Fn() -> Duration + Send + Copy + 'static,
    channel: usize,
    input_info: impl FnOnce() -> tdigi_core::Result<(u32, usize)> + Send + 'static,
    open: impl FnOnce() -> tdigi_core::Result<Port> + Send + 'static,
    frequency: impl FnOnce(Port) -> tdigi_core::Result<u64> + Send + 'static,
) -> Result<(u32, i64), CommandError> {
    const CONTROL_ERROR: &str = "Radio control failed. Check the CI-V port and address.";
    run_audio_probe(
        busy,
        cancel,
        time_left,
        "IC-7760 check timed out. Check the audio input and CI-V port.",
        "Could not check the IC-7760. Try again.",
        move |check| {
            let (rate, channels) = input_info().map_err(config_error)?;
            if channel >= channels {
                return Err(config_error(
                    "Invalid audio channel. Choose a channel on this input.",
                ));
            }
            check()?;
            let port = open().map_err(|_| config_error(CONTROL_ERROR))?;
            check()?;
            let dial = frequency(port).map_err(|_| config_error(CONTROL_ERROR))?;
            Ok((rate, i64::try_from(dial).map_err(config_error)?))
        },
    )
}

#[cfg(any(feature = "audio-output", test))]
fn run_audio_probe<T: Send + 'static>(
    busy: &'static AtomicBool,
    cancel: &Cancel,
    time_left: impl Fn() -> Duration + Send + Copy + 'static,
    timeout: &'static str,
    worker_error: &'static str,
    probe: impl FnOnce(&dyn Fn() -> Result<(), CommandError>) -> Result<T, CommandError>
    + Send
    + 'static,
) -> Result<T, CommandError> {
    // Close can be waiting for the configuration guard before it can cancel us.
    let remaining = move |cancel: &Cancel| {
        if cancel.is_cancelled() {
            return Err(config_error(tdigi_core::Cancelled));
        }
        let left = time_left();
        if left.is_zero() {
            return Err(config_error(timeout));
        }
        Ok(left)
    };

    // Only the worker can release the slot. A native call can outlive the picker.
    struct Active(&'static AtomicBool);
    impl Drop for Active {
        fn drop(&mut self) {
            self.0.store(false, Ordering::Release);
        }
    }
    remaining(cancel)?;
    if busy.swap(true, Ordering::AcqRel) {
        return Err(config_error(
            "An audio input scan or IC-7760 check is still running. Try again shortly.",
        ));
    }
    let active = Active(busy);
    let worker_cancel = cancel.clone();
    let run = move || {
        let _active = active;
        let check = || remaining(&worker_cancel).map(|_| ());
        check()?;
        probe(&check)
    };
    let (tx, rx) = mpsc::sync_channel(1);
    thread::Builder::new()
        .name("ic7760-probe".into())
        .spawn(move || {
            let _ = tx.send(run());
        })
        .map_err(|_| config_error(worker_error))?;
    loop {
        let wait = remaining(cancel)?.min(Duration::from_millis(50));
        match rx.recv_timeout(wait) {
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            result => {
                remaining(cancel)?;
                return result.map_err(|_| config_error(worker_error))?;
            }
        }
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
mod ic7760_tests {
    use super::*;

    const WATCHDOG: Duration = Duration::from_secs(10);
    const BUSY_MESSAGE: &str =
        "An audio input scan or IC-7760 check is still running. Try again shortly.";

    fn time_left(expired: &AtomicBool) -> Duration {
        if expired.load(Ordering::Acquire) {
            Duration::ZERO
        } else {
            WATCHDOG
        }
    }

    fn wait_for_release(busy: &AtomicBool) {
        let deadline = Instant::now() + WATCHDOG;
        while busy.load(Ordering::Acquire) {
            assert!(Instant::now() < deadline);
            thread::yield_now();
        }
    }

    fn assert_scan_blocked(busy: &'static AtomicBool) {
        let scan = scan_audio_inputs(busy, || WATCHDOG, || panic!("second scan started"));
        assert_eq!(scan.unwrap_err().message, BUSY_MESSAGE);
    }

    #[test]
    fn stalled_scan_rejects_scans_and_selection_until_the_late_catalog_is_discarded() {
        static BUSY: AtomicBool = AtomicBool::new(false);
        static EXPIRED: AtomicBool = AtomicBool::new(false);
        let (resume, gate) = mpsc::channel();
        let result = scan_audio_inputs(
            &BUSY,
            || time_left(&EXPIRED),
            move || {
                EXPIRED.store(true, Ordering::Release);
                gate.recv_timeout(WATCHDOG).unwrap();
                vec![("old".into(), "Old input".into())]
            },
        );
        assert_eq!(
            result.unwrap_err().message,
            "Audio input scan timed out. Check your audio devices and try again."
        );
        for _ in 0..3 {
            assert_scan_blocked(&BUSY);
        }
        let selection = probe_ic7760(
            &BUSY,
            &Cancel::new(),
            || WATCHDOG,
            0,
            || panic!("selection probed an input during enumeration"),
            || Ok(()),
            |()| Ok(14_074_000),
        );
        assert_eq!(selection.unwrap_err().message, BUSY_MESSAGE);
        resume.send(()).unwrap();
        wait_for_release(&BUSY);
        let fresh = || vec![("new".to_owned(), "New input".to_owned())];
        assert_eq!(
            scan_audio_inputs(&BUSY, || WATCHDOG, fresh).unwrap(),
            fresh()
        );
    }

    #[test]
    fn scan_rechecks_the_deadline_before_returning_a_successful_catalog() {
        static BUSY: AtomicBool = AtomicBool::new(false);
        static EXPIRED: AtomicBool = AtomicBool::new(false);
        let result = scan_audio_inputs(
            &BUSY,
            || time_left(&EXPIRED),
            || {
                EXPIRED.store(true, Ordering::Release);
                vec![("old".into(), "Old input".into())]
            },
        );
        assert_eq!(
            result.unwrap_err().message,
            "Audio input scan timed out. Check your audio devices and try again."
        );
    }

    #[test]
    fn probe_preserves_input_and_radio_errors() {
        static BUSY: AtomicBool = AtomicBool::new(false);
        let probe = |input, port, dial| {
            probe_ic7760(
                &BUSY,
                &Cancel::new(),
                || WATCHDOG,
                1,
                move || input,
                move || port,
                move |()| dial,
            )
            .unwrap_err()
        };
        let missing = probe(Err("missing input".into()), Ok(()), Ok(1));
        assert_eq!(missing.code, "Config");
        assert_eq!(missing.field, Some("receiver"));
        assert_eq!(missing.message, "missing input");
        assert_eq!(
            probe(Ok((48_000, 1)), Err("open".into()), Ok(1)).message,
            "Invalid audio channel. Choose a channel on this input."
        );
        for error in [
            probe(Ok((48_000, 2)), Err("open".into()), Ok(1)),
            probe(Ok((48_000, 2)), Ok(()), Err("read".into())),
        ] {
            assert_eq!(
                error.message,
                "Radio control failed. Check the CI-V port and address."
            );
        }
    }

    #[test]
    fn stalled_input_times_out_without_opening_serial_and_retry_recovers() {
        static BUSY: AtomicBool = AtomicBool::new(false);
        let (resume, gate) = mpsc::channel();
        let (events, trace) = mpsc::channel();
        static EXPIRED: AtomicBool = AtomicBool::new(false);
        let input = events.clone();
        let result = probe_ic7760(
            &BUSY,
            &Cancel::new(),
            || time_left(&EXPIRED),
            0,
            move || {
                input.send("input")?;
                EXPIRED.store(true, Ordering::Release);
                gate.recv_timeout(WATCHDOG)?;
                Ok((48_000, 2))
            },
            move || {
                events.send("open")?;
                Ok(())
            },
            |()| Ok(14_074_000),
        );
        assert_eq!(trace.try_recv(), Ok("input"));
        assert_eq!(
            result.unwrap_err().message,
            "IC-7760 check timed out. Check the audio input and CI-V port."
        );
        let retry = || {
            probe_ic7760(
                &BUSY,
                &Cancel::new(),
                || WATCHDOG,
                1,
                || Ok((96_000, 2)),
                || Ok(()),
                |()| Ok(7_074_000),
            )
        };
        for _ in 0..3 {
            assert_eq!(retry().unwrap_err().message, BUSY_MESSAGE);
        }
        assert_scan_blocked(&BUSY);
        resume.send(()).unwrap();
        assert_eq!(
            trace.recv_timeout(WATCHDOG),
            Err(mpsc::RecvTimeoutError::Disconnected)
        );
        wait_for_release(&BUSY);
        assert_eq!(retry().unwrap(), (96_000, 7_074_000));
    }

    #[test]
    fn cancel_during_open_drops_the_late_port_without_reading() {
        static BUSY: AtomicBool = AtomicBool::new(false);
        let cancel = Cancel::new();
        let close = cancel.clone();
        let (resume, gate) = mpsc::channel();
        let (port, reads) = mpsc::channel();
        let result = probe_ic7760(
            &BUSY,
            &cancel,
            || WATCHDOG,
            0,
            || Ok((48_000, 1)),
            move || {
                close.cancel();
                gate.recv_timeout(WATCHDOG)?;
                Ok(port)
            },
            |port| {
                port.send(())?;
                Ok(14_074_000)
            },
        );
        assert_eq!(
            result.unwrap_err().message,
            tdigi_core::Cancelled.to_string()
        );
        resume.send(()).unwrap();
        assert_eq!(
            reads.recv_timeout(WATCHDOG),
            Err(mpsc::RecvTimeoutError::Disconnected)
        );
    }

    #[test]
    fn cancellation_wins_over_a_successful_dial_read() {
        static BUSY: AtomicBool = AtomicBool::new(false);
        let cancel = Cancel::new();
        let close = cancel.clone();
        let result = probe_ic7760(
            &BUSY,
            &cancel,
            || WATCHDOG,
            0,
            || Ok((48_000, 1)),
            || Ok(()),
            move |()| {
                close.cancel();
                Ok(14_074_000)
            },
        );
        assert_eq!(
            result.unwrap_err().message,
            tdigi_core::Cancelled.to_string()
        );
    }
}
