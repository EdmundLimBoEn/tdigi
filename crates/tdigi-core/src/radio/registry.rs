//! Built-in receive drivers and their advertised capabilities.
use crate::{
    Cancel, Result,
    config::{Format, Source},
    source::{FileFormat, FileSource, IqSource, RtlSource, SourceInfo},
};
use serde::Serialize;
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

const INVALID_DRIVER: &str = "Invalid driver settings. Check the receiver configuration.";

pub mod ic7760_iq;
mod loopback;
pub mod openhpsdr;
mod tci;
pub mod usb_audio;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum SampleRates {
    NotApplicable,
    /// Supported rates are determined by probing the particular device.
    DeviceDependent,
    /// The driver accepts rates on the core DSP grid, subject to device limits.
    DspGrid,
    RtlTcp,
    Fixed(u32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum VendorDriver {
    No,
    DeviceDependent,
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Manifest {
    pub id: &'static str,
    pub label: &'static str,
    pub enabled: bool,
    pub visible: bool,
    pub live: bool,
    pub generic_settings: bool,
    pub rx_iq: bool,
    pub rx_audio: bool,
    pub cat: bool,
    pub ptt_kinds: &'static [&'static str],
    pub tx_audio: bool,
    pub tx_iq: bool,
    pub sample_rates: SampleRates,
    pub vendor_driver: VendorDriver,
}

struct Driver {
    manifest: Manifest,
    open: fn(Source, &Cancel) -> Result<Box<dyn IqSource>>,
    validate: Option<fn(&Source) -> Result<()>>,
}

const fn receive_manifest(
    id: &'static str,
    label: &'static str,
    enabled: bool,
    live: bool,
    sample_rates: SampleRates,
    vendor_driver: VendorDriver,
) -> Manifest {
    Manifest {
        id,
        label,
        enabled,
        visible: true,
        live,
        generic_settings: false,
        rx_iq: true,
        rx_audio: false,
        cat: false,
        ptt_kinds: &[],
        tx_audio: false,
        tx_iq: false,
        sample_rates,
        vendor_driver,
    }
}

const DRIVERS: &[Driver] = &[
    Driver {
        manifest: receive_manifest(
            "file",
            "File / receive YAML",
            true,
            false,
            SampleRates::DspGrid,
            VendorDriver::No,
        ),
        open: open_file,
        validate: None,
    },
    Driver {
        manifest: receive_manifest(
            "rtlTcp",
            "rtl_tcp server",
            true,
            true,
            SampleRates::RtlTcp,
            VendorDriver::No,
        ),
        open: open_rtl,
        validate: None,
    },
    Driver {
        manifest: receive_manifest(
            "soapy",
            "Local SDR (SoapySDR)",
            cfg!(feature = "soapy"),
            true,
            SampleRates::DeviceDependent,
            VendorDriver::DeviceDependent,
        ),
        open: open_soapy,
        validate: None,
    },
    Driver {
        manifest: receive_manifest(
            "webSdr",
            "KiwiSDR / Web-888",
            true,
            true,
            SampleRates::DeviceDependent,
            VendorDriver::No,
        ),
        open: open_web_sdr,
        validate: None,
    },
    ic7760_iq::DRIVER,
    loopback::DRIVER,
    openhpsdr::DRIVER,
    usb_audio::DRIVER,
    tci::DRIVER,
    Driver {
        manifest: super::smartsdr::MANIFEST,
        open: super::smartsdr::open,
        validate: Some(super::smartsdr::validate),
    },
    Driver {
        manifest: Manifest {
            id: "ic7760",
            label: "Icom IC-7760",
            enabled: cfg!(feature = "audio-input"),
            visible: true,
            live: true,
            generic_settings: false,
            rx_iq: false,
            rx_audio: true,
            cat: true,
            ptt_kinds: &["cat", "rts", "dtr"],
            tx_audio: false,
            tx_iq: false,
            sample_rates: SampleRates::DeviceDependent,
            vendor_driver: VendorDriver::DeviceDependent,
        },
        open: open_ic7760,
        validate: None,
    },
];

pub fn manifests() -> impl Iterator<Item = &'static Manifest> {
    DRIVERS.iter().map(|driver| &driver.manifest)
}

/// Control adapters do not supply IQ and are listed separately from sources.
pub fn control_manifests() -> impl Iterator<Item = &'static Manifest> {
    [
        &super::rigctld::MANIFEST,
        &super::flrig::MANIFEST,
        &super::ic705::MANIFEST,
        &super::g90::MANIFEST,
    ]
    .into_iter()
}

pub fn enabled_source_types() -> Vec<&'static str> {
    manifests()
        .filter(|manifest| manifest.enabled && manifest.visible)
        .map(|manifest| manifest.id)
        .collect()
}

pub fn open(source: Source, cancel: &Cancel) -> Result<Box<dyn IqSource>> {
    if matches!(&source, Source::Driver { .. }) {
        validate_driver(&source)?;
    }
    let id = match &source {
        Source::File { .. } => "file",
        Source::RtlTcp { .. } => "rtlTcp",
        Source::Soapy { .. } => "soapy",
        Source::WebSdr { .. } => "webSdr",
        Source::Driver { driver, .. } => driver,
        Source::Ic7760 { .. } => "ic7760",
    };
    let driver = DRIVERS
        .iter()
        .find(|driver| driver.manifest.id == id)
        .ok_or("unknown receive driver")?;
    let expected = match &source {
        Source::Driver { rate, freq_hz, .. } => Some((*rate, *freq_hz, driver.manifest.live)),
        _ => None,
    };
    let opened = (driver.open)(source, cancel)?;
    if let Some((rate, center, live)) = expected {
        let info = opened.info();
        if info.rate_hz != rate
            || (!opened.tracks_dial() && info.rf_center_hz != center)
            || opened.is_live() != live
        {
            return Err("Receiver settings differ from the request. Check rate and center.".into());
        }
    }
    Ok(opened)
}

pub fn driver_manifest(id: &str) -> Option<&'static Manifest> {
    DRIVERS
        .iter()
        .find(|driver| driver.manifest.id == id && driver.validate.is_some())
        .map(|driver| &driver.manifest)
}

pub fn validate_driver(source: &Source) -> Result<()> {
    let Source::Driver {
        driver: id,
        settings,
        ..
    } = source
    else {
        return Err(INVALID_DRIVER.into());
    };
    if serde_json::to_vec(&settings.0)
        .map_err(|_| INVALID_DRIVER)?
        .len()
        > 16_384
    {
        return Err(INVALID_DRIVER.into());
    }
    let driver = DRIVERS
        .iter()
        .find(|driver| {
            driver.manifest.id == id && driver.validate.is_some() && driver.manifest.enabled
        })
        .ok_or("Driver unavailable. Select another source.")?;
    (driver
        .validate
        .ok_or("Driver unavailable. Select another source.")?)(source)
}

// The single-source entry point cannot deliver the second receiver,
// even when the audio device has enough channels for Dual Watch.
pub(crate) fn validate_single_ic7760(source: &Source) -> Result<()> {
    if matches!(
        source,
        Source::Ic7760 {
            secondary: Some(_),
            ..
        }
    ) {
        return Err("IC-7760 Dual Watch is unavailable here. Select Main or Sub.".into());
    }
    Ok(())
}

#[cfg(feature = "audio-input")]
fn open_ic7760(source: Source, cancel: &Cancel) -> Result<Box<dyn IqSource>> {
    if cancel.is_cancelled() {
        return Err(crate::Cancelled.into());
    }
    validate_single_ic7760(&source)?;
    let mut channels = open_ic7760_channels(source, cancel)?;
    Ok(channels.remove(0).1)
}

#[cfg(feature = "audio-input")]
pub fn open_ic7760_channels(
    source: Source,
    cancel: &Cancel,
) -> Result<Vec<(crate::radio::interfaces::ReceiverId, Box<dyn IqSource>)>> {
    use crate::radio::{audio_input, ic7760, interfaces::AudioSource};

    if cancel.is_cancelled() {
        return Err(crate::Cancelled.into());
    }
    let Source::Ic7760 {
        port,
        baud,
        address,
        ptt_method,
        audio_device,
        audio_channel,
        receiver,
        rate,
        freq_hz,
        secondary,
        radio_scope,
        ..
    } = source
    else {
        return Err("Invalid radio settings. Check the port, address and baud rate.".into());
    };
    let mut mappings = vec![(
        crate::radio::interfaces::ReceiverId(receiver),
        audio_channel,
        freq_hz,
    )];
    if radio_scope && secondary.is_some() {
        return Err("IC-7760 Dual Watch is unavailable here. Select Main or Sub.".into());
    }
    if let Some(other) = secondary {
        mappings.push((
            crate::radio::interfaces::ReceiverId(other.receiver),
            other.audio_channel,
            other.freq_hz,
        ));
    }
    if port.is_empty() || baud == 0 || !super::ic7760::valid_address(address) {
        return Err("Invalid radio settings. Check the port, address and baud rate.".into());
    }
    if audio_device.is_empty()
        || mappings
            .iter()
            .any(|(receiver, _, hz)| !matches!(receiver.0.as_str(), "main" | "sub") || *hz <= 0)
        || (mappings.len() == 2
            && (mappings[0].0 == mappings[1].0 || mappings[0].1 == mappings[1].1))
    {
        return Err("Invalid input channels. Choose separate channels for each receiver.".into());
    }
    // Wait for any cancelled input startup before verifying the radio dial.
    let input = audio_input::PendingInput::reserve(audio_device, cancel)
        .map_err(audio_input::capture_error)?;
    let radio = ic7760::open_audio_radio(port, baud, address, &mut mappings, radio_scope, cancel)?;
    let radio = ic7760::SharedRadio::new(radio);
    let mut scope = if radio_scope {
        Some(ic7760::scope::AudioScope {
            stream: ic7760::scope::ScopeStream::start(radio.clone(), &mappings[0].0)?,
            display: Default::default(),
            cancel: cancel.clone(),
        })
    } else {
        None
    };
    let channels = mappings.iter().map(|(_, channel, _)| *channel).collect();
    let audio = input
        .open(channels, None)
        .map_err(audio_input::capture_error)?;
    let mut result = Vec::with_capacity(mappings.len());
    for ((receiver, _, freq_hz), audio) in mappings.into_iter().zip(audio) {
        let started_utc = audio.started_utc();
        if audio.rate_hz() != rate {
            return Err("Audio rate changed. Select the input again.".into());
        }
        let audio = crate::radio::audio::AudioDecodeSource::new(
            Box::new(audio),
            freq_hz,
            started_utc,
            crate::radio::CentreProvenance::Verified,
            true,
        )?;
        let mut source = ic7760::RadioAudioSource::new(
            audio,
            radio.clone(),
            receiver.clone(),
            freq_hz as u64,
            match ptt_method.as_str() {
                "cat" => crate::radio::interfaces::PttKind::Cat,
                "rts" => crate::radio::interfaces::PttKind::SerialRts,
                "dtr" => crate::radio::interfaces::PttKind::SerialDtr,
                _ => {
                    return Err(
                        "Invalid radio settings. Check the port, address and baud rate.".into(),
                    );
                }
            },
        );
        source.scope = scope.take();
        result.push((receiver, Box::new(source) as Box<dyn IqSource>));
    }
    Ok(result)
}

#[cfg(not(feature = "audio-input"))]
fn open_ic7760(_: Source, _: &Cancel) -> Result<Box<dyn IqSource>> {
    Err("Audio input unavailable. Use a build with audio support.".into())
}

fn open_file(source: Source, _: &Cancel) -> Result<Box<dyn IqSource>> {
    let Source::File {
        path,
        format,
        rate,
        freq_hz,
        start_utc,
    } = source
    else {
        return Err("expected file source".into());
    };
    Ok(Box::new(FileSource::open(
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
    )?))
}

fn open_rtl(source: Source, cancel: &Cancel) -> Result<Box<dyn IqSource>> {
    Ok(Box::new(RtlSource::connect(source.rtl_config()?, cancel)?))
}

#[cfg(feature = "soapy")]
fn open_soapy(source: Source, cancel: &Cancel) -> Result<Box<dyn IqSource>> {
    let Source::Soapy {
        driver,
        serial,
        channel,
        rate,
        freq_hz,
        gain,
    } = source
    else {
        return Err("expected Soapy source".into());
    };
    let device = crate::source::soapy::resolve(&driver, &serial, cancel)?;
    Ok(Box::new(crate::source::soapy::SoapySource::open(
        &device, channel, rate, freq_hz, gain, cancel,
    )?))
}

#[cfg(not(feature = "soapy"))]
fn open_soapy(_: Source, _: &Cancel) -> Result<Box<dyn IqSource>> {
    Err(crate::config::NO_SOAPY.into())
}

fn open_web_sdr(source: Source, cancel: &Cancel) -> Result<Box<dyn IqSource>> {
    if matches!(&source, Source::WebSdr { extra_slices, .. } if !extra_slices.is_empty()) {
        return Err("Use the multi-slice session for this receiver plan.".into());
    }
    Ok(Box::new(crate::source::kiwi::KiwiIqSource::connect(
        source.kiwi_config()?,
        cancel,
    )?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[cfg(feature = "audio-input")]
    #[test]
    fn audio_startup_cancelled_before_serial_open() {
        let source = Source::Ic7760 {
            port: "missing-serial-port".into(),
            virtual_port: "a".into(),
            baud: 19_200,
            address: crate::radio::ic7760::ADDRESS,
            ptt_method: "cat".into(),
            audio_device: "missing-device".into(),
            audio_channel: 0,
            receiver: "main".into(),
            rate: 48_000,
            freq_hz: 14_074_000,
            secondary: None,
            radio_scope: false,
        };
        let cancel = Cancel::new();
        cancel.cancel();
        for error in [
            crate::config::open_source(source.clone(), &cancel)
                .err()
                .unwrap(),
            open_ic7760_channels(source, &cancel).err().unwrap(),
        ] {
            assert!(error.is::<crate::Cancelled>(), "{error}");
        }
    }

    #[test]
    fn registry_opens_file_and_preserves_samples_and_metadata() {
        let mut file = tempfile::NamedTempFile::new().unwrap();
        file.write_all(&[0, 64, 0, 192]).unwrap();
        let source = Source::File {
            path: file.path().to_owned(),
            format: Format::S16le,
            rate: 48_000,
            freq_hz: 14_074_000,
            start_utc: "2026-12-04T12:00:00Z".into(),
        };
        let mut source = open(source, &Cancel::new()).unwrap();
        assert_eq!(source.info().rate_hz, 48_000);
        assert_eq!(source.info().rf_center_hz, 14_074_000);
        let block = source.read_block(&Cancel::new()).unwrap().unwrap();
        assert_eq!(block.first_index, 0);
        assert_eq!(block.samples, [num_complex::Complex32::new(0.5, -0.5)]);
        assert!(source.read_block(&Cancel::new()).unwrap().is_none());
    }

    #[test]
    fn manifests_are_unique_and_report_compiled_availability() {
        let entries: Vec<_> = manifests().collect();
        let ids: std::collections::HashSet<_> = entries.iter().map(|m| m.id).collect();
        assert_eq!(ids.len(), entries.len());
        let soapy = entries.iter().find(|m| m.id == "soapy").unwrap();
        assert_eq!(soapy.enabled, cfg!(feature = "soapy"));
        assert_eq!(enabled_source_types().contains(&"soapy"), soapy.enabled);
        assert!(
            entries
                .iter()
                .filter(|m| !matches!(
                    m.id,
                    "ic7760" | "usbAudio" | "tci" | "smartsdr" | "openhpsdr"
                ))
                .all(|m| m.rx_iq && !m.tx_iq && !m.tx_audio && !m.cat && m.ptt_kinds.is_empty())
        );
    }

    #[test]
    fn generic_driver_loads_from_config_and_opens_registered_receiver() {
        let yaml = r#"
swl: true
source:
  type: driver
  driver: loopback
  rate: 48000
  freq_hz: 14074000
  settings:
    samples: 3
    i: 0.25
    q: -0.5
    start_utc: "2026-12-04T12:00:00Z"
slices:
  - name: ft8
    mode: FT8
    offset_hz: 0
    decoder: jt9
"#;
        let config = crate::config::parse_config(yaml).unwrap();
        crate::config::validate(&config, false).unwrap();
        assert_eq!(
            enabled_source_types().contains(&"loopback"),
            cfg!(feature = "radio-template")
        );
        let serialized = serde_json::to_string(&config.source).unwrap();
        let restored: Source = serde_json::from_str(&serialized).unwrap();
        let mut receiver = open(restored, &Cancel::new()).unwrap();
        let block = receiver.read_block(&Cancel::new()).unwrap().unwrap();
        assert_eq!(
            block.samples,
            vec![num_complex::Complex32::new(0.25, -0.5); 3]
        );
        assert!(receiver.read_block(&Cancel::new()).unwrap().is_none());
    }

    #[test]
    fn generic_driver_rejects_unregistered_spoofed_and_unbounded_settings() {
        use crate::config::DriverSettings;
        let source = |driver: &str, settings| Source::Driver {
            driver: driver.into(),
            rate: 48_000,
            freq_hz: 14_074_000,
            settings: DriverSettings(settings),
        };
        let valid = serde_json::json!({"samples": 3, "i": 0.25, "q": -0.5, "start_utc": "2026-12-04T12:00:00Z"});
        for name in ["", "file", "soapy", "unknown", "loopback\0"] {
            assert!(
                validate_driver(&source(name, valid.clone())).is_err(),
                "{name:?}"
            );
        }
        for samples in [1_000_001_u64, u32::MAX as u64, u64::MAX] {
            let mut settings = valid.clone();
            settings["samples"] = samples.into();
            assert!(validate_driver(&source("loopback", settings)).is_err());
        }
        let mut settings = valid;
        settings["password"] = "must-not-appear".into();
        let candidate = source("loopback", settings);
        assert!(!format!("{candidate:?}").contains("must-not-appear"));
        let error = validate_driver(&candidate).unwrap_err().to_string();
        assert_eq!(
            error,
            "Invalid driver settings. Check the receiver configuration."
        );
        for malformed in [
            serde_json::Value::Null,
            serde_json::json!([]),
            serde_json::json!({"samples": -1, "i": 0, "q": 0, "start_utc": "bad"}),
            serde_json::json!({"samples": 0, "i": 0, "q": 0, "start_utc": "x".repeat(20_000)}),
        ] {
            assert!(validate_driver(&source("loopback", malformed)).is_err());
        }
    }
}
