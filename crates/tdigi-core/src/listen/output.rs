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
    let Ok(id) = id.parse::<cpal::DeviceId>() else {
        return Ok(None);
    };
    let mut exact = host
        .devices()?
        .filter(|device| device.id().ok().as_ref() == Some(&id))
        .peekable();
    if exact.peek().is_some() {
        return Ok(exact.find(DeviceTrait::supports_output));
    }

    // Keep positional ALSA aliases such as hw:USB,0. CPAL also adds DEV=0 to
    // named IDs, which can turn a missing output into a different device.
    if id
        .id()
        .split_once(':')
        .is_some_and(|(_, args)| !args.is_empty() && !args.contains('='))
    {
        return Ok(host.device_by_id(&id).filter(DeviceTrait::supports_output));
    }
    Ok(None)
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
