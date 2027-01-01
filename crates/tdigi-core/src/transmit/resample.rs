//! Prepare a complete transmit waveform at an audio device's sample rate.
use crate::Result;
use rubato::{FftFixedInOut, Resampler};

const INPUT_RATE: usize = 12_000;
const MAX_INPUT_FRAMES: usize = 60 * INPUT_RATE;

pub fn for_device(samples: &[f32], device_rate: u32) -> Result<Vec<f32>> {
    if samples.is_empty()
        || samples.len() > MAX_INPUT_FRAMES
        || !(12_000..=192_000).contains(&device_rate)
        || samples
            .iter()
            .any(|sample| !sample.is_finite() || sample.abs() > 1.0)
    {
        return Err("invalid transmit audio for resampling".into());
    }
    if device_rate as usize == INPUT_RATE {
        return Ok(samples.to_vec());
    }
    let output_rate = device_rate as usize;
    let frames = ((samples.len() as u64 * output_rate as u64 + INPUT_RATE as u64 / 2)
        / INPUT_RATE as u64) as usize;
    let mut converter = FftFixedInOut::<f32>::new(INPUT_RATE, output_rate, INPUT_RATE / 50, 1)?;
    let delay = converter.output_delay();
    let mut input = converter.input_buffer_allocate(true);
    let mut output = converter.output_buffer_allocate(true);
    let mut processed = Vec::with_capacity(frames + delay + converter.output_frames_max());
    let mut offset = 0;
    while processed.len() < frames + delay {
        let count = (samples.len() - offset).min(input[0].len());
        input[0][..count].copy_from_slice(&samples[offset..offset + count]);
        input[0][count..].fill(0.0);
        offset += count;
        let (_, written) = converter.process_into_buffer(&input, &mut output, None)?;
        processed.extend_from_slice(&output[0][..written]);
    }
    let result = processed[delay..delay + frames].to_vec();
    if result
        .iter()
        .any(|sample| !sample.is_finite() || sample.abs() > 1.0)
    {
        return Err("resampled transmit audio exceeds the output range".into());
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::TAU;

    #[test]
    fn preserves_tone_and_duration_at_common_usb_rates() {
        let samples: Vec<f32> = (0..12_000)
            .map(|i| 0.5 * (TAU * 1_500.0 * i as f32 / 12_000.0).sin())
            .collect();
        for rate in [44_100, 48_000, 96_000] {
            let result = for_device(&samples, rate).unwrap();
            assert_eq!(result.len(), rate as usize);
            let start = rate as usize / 10;
            let end = rate as usize * 9 / 10;
            let correlation = result[start..end]
                .iter()
                .enumerate()
                .map(|(index, sample)| {
                    let phase = TAU * 1_500.0 * (start + index) as f32 / rate as f32;
                    sample * phase.sin()
                })
                .sum::<f32>()
                * 2.0
                / (end - start) as f32;
            assert!((correlation - 0.5).abs() < 0.01, "{rate}: {correlation}");
        }
    }

    #[test]
    fn rejects_invalid_audio() {
        assert!(for_device(&[], 48_000).is_err());
        assert!(for_device(&[0.1], 0).is_err());
        assert!(for_device(&[f32::NAN], 48_000).is_err());
        assert!(for_device(&[1.1], 48_000).is_err());
        assert!(for_device(&vec![0.0; MAX_INPUT_FRAMES + 1], 48_000).is_err());
    }

    #[test]
    fn native_rate_preserves_samples_exactly() {
        let samples = [0.0, 0.5, -0.5, 1.0];
        assert_eq!(for_device(&samples, 12_000).unwrap(), samples);
    }

    #[test]
    #[ignore = "requires TDIGI_TEST_TX_JT9 pointing to the rebuilt bundled jt9"]
    fn resampled_ft8_and_ft4_still_decode() {
        use crate::{
            Cancel,
            decoder::{Jt9Backend, Mode},
            slot::Slot,
            transmit::{StandardMessage, WaveEncoder},
        };
        use std::path::Path;
        use time::macros::datetime;

        let executable = std::env::var_os("TDIGI_TEST_TX_JT9").unwrap();
        let path = Path::new(&executable);
        let encoder = WaveEncoder::new(path).unwrap();
        let cancel = Cancel::new();
        let message = StandardMessage::parse("CQ K0EDL OJ11").unwrap();
        for mode in [Mode::Ft8, Mode::Ft4] {
            let input = encoder
                .encode(mode, &message, 1500.0, 0.5, &cancel)
                .unwrap();
            let output = for_device(&input, 48_000).unwrap();
            let mut pcm = vec![0_i16; mode.frames_per_slot()];
            for (destination, sample) in pcm[6000..].iter_mut().zip(output.iter().step_by(4)) {
                *destination = (*sample * 32767.0).round() as i16;
            }
            let mut decoder =
                Jt9Backend::with_mode(path, "loopback".into(), 14_074_000, mode).unwrap();
            let rows = decoder
                .decode_slot(
                    Slot {
                        utc: datetime!(2026-12-05 00:00 UTC),
                        pcm,
                        clipped: 0,
                    },
                    &cancel,
                )
                .unwrap();
            assert!(
                rows.iter().any(|row| row.message == message.as_str()),
                "{rows:?}"
            );
        }
    }
}
