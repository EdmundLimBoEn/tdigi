//! Host playback device discovery and PCM format selection. No streams are started here.
use crate::Result;
use cpal::{
    SampleFormat, SupportedStreamConfig, SupportedStreamConfigRange,
    traits::{DeviceTrait, HostTrait},
};

fn host() -> Result<cpal::Host> {
    // CPAL's default_host panics if the backend fails to initialize.
    // TDIGI enables just one backend on each supported platform.
    match cpal::ALL_HOSTS {
        [id] => Ok(cpal::host_from_id(*id)?),
        _ => Ok(cpal::default_host()),
    }
}

pub fn pcm_supported(config: &SupportedStreamConfig) -> bool {
    matches!(config.channels(), 1 | 2)
        && (16_000..=192_000).contains(&config.sample_rate())
        && !matches!(
            config.sample_format(),
            SampleFormat::DsdU8 | SampleFormat::DsdU16 | SampleFormat::DsdU32
        )
}

pub fn select_config(
    default: SupportedStreamConfig,
    ranges: impl IntoIterator<Item = SupportedStreamConfigRange>,
) -> Result<SupportedStreamConfig> {
    let ranges: Vec<_> = ranges.into_iter().collect();
    let choose = |rate| {
        ranges
            .iter()
            .filter(|range| range.min_sample_rate() <= rate && range.max_sample_rate() >= rate)
            .map(|range| range.with_sample_rate(rate))
            .filter(pcm_supported)
            .max_by_key(|c| (c.sample_format() == SampleFormat::F32, c.channels() == 2))
    };
    choose(48_000)
        .or_else(|| pcm_supported(&default).then_some(default))
        .or_else(|| choose(default.sample_rate()))
        .ok_or_else(|| "No supported mono or stereo PCM audio output configuration".into())
}

pub fn devices() -> Result<Vec<(String, String)>> {
    Ok(host()?
        .output_devices()?
        .filter_map(|device| {
            Some((
                device.id().ok()?.to_string(),
                device.description().ok()?.name().to_owned(),
            ))
        })
        .collect())
}

fn device(id: &str) -> Result<Option<cpal::Device>> {
    let host = host()?;
    if id == "default" {
        return Ok(host.default_output_device());
    }
    let Ok(mut id) = id.parse::<cpal::DeviceId>() else {
        return Ok(None);
    };
    // A hint may have separate input and output entries with the same ID.
    // CPAL resolves a positional ALSA alias to the first one, in either direction.
    let devices: Vec<_> = host
        .devices()?
        .filter_map(|device| Some((device.id().ok()?, device)))
        .collect();

    // Only hw and plughw have a known CARD,DEV order. Custom plugins may reverse it.
    // Unlike CPAL, ALSA can default to a nonzero device and read a padded number as octal.
    if !devices.iter().any(|(key, _)| *key == id)
        && id
            .id()
            .split_once(':')
            .filter(|(pcm, _)| matches!(*pcm, "hw" | "plughw"))
            .and_then(|(_, args)| args.split_once(','))
            .is_some_and(|(card, device)| {
                !card.is_empty()
                    && card == card.trim()
                    && !card.contains('=')
                    && device.parse::<u32>().is_ok_and(|n| n.to_string() == device)
            })
        && let Some(alias) = host.device_by_id(&id)
    {
        id = alias.id()?;
    }
    Ok(devices
        .into_iter()
        .find_map(|(key, device)| (key == id && device.supports_output()).then_some(device)))
}

pub struct PlaybackDevice {
    pub device: cpal::Device,
    pub default: SupportedStreamConfig,
    pub preferred: SupportedStreamConfig,
}

/// Resolve once so a fallback format cannot change the selected device.
pub fn resolve(id: &str) -> Result<PlaybackDevice> {
    let device = device(id)?.ok_or("No audio output device")?;
    let default = device.default_output_config()?;
    let ranges = device.supported_output_configs().ok().into_iter().flatten();
    let preferred = select_config(default, ranges)?;
    Ok(PlaybackDevice {
        device,
        default,
        preferred,
    })
}
