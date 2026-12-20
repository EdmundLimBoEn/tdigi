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

/// Query the configuration that desktop playback would try first.
pub fn preferred_config(id: &str) -> Result<SupportedStreamConfig> {
    let host = host()?;
    let device = if id == "default" {
        host.default_output_device()
    } else {
        // CPAL's ALSA lookup can append DEV=0 to an ID returned by enumeration.
        // Match the listed ID before querying the direction of the selected device.
        host.devices()?.find(|device| {
            device.id().is_ok_and(|found| found.to_string() == id) && device.supports_output()
        })
    }
    .ok_or("No audio output device")?;
    let default = device.default_output_config()?;
    let ranges = device.supported_output_configs().ok().into_iter().flatten();
    select_config(default, ranges)
}
