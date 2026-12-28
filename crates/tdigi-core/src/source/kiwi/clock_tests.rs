use super::{Clock, Complex32};
use std::f64::consts::TAU;

fn phasor(hz: f64, rate: f64, index: usize) -> Complex32 {
    let phase = TAU * hz * index as f64 / rate;
    Complex32::new(phase.cos() as f32, phase.sin() as f32)
}

fn convert_tone(input: f64, hz: f64) -> Vec<Complex32> {
    let mut clock = Clock::new(12_000);
    clock.set_input(input).unwrap();
    let samples: Vec<_> = (0..input.ceil() as usize)
        .map(|i| phasor(hz, input, i))
        .collect();
    samples.chunks(37).flat_map(|s| clock.push(s)).collect()
}

#[test]
fn one_carrier_stays_at_its_original_frequency_and_phase() {
    for (input, hz) in [
        (12_300.0, -2850.0),
        (11_700.0, 1950.0),
        (12_001.188, -5000.0),
        (10_800.0, 5000.0),
        (24_000.0, -5400.0),
    ] {
        let samples = convert_tone(input, hz);
        // Removing the ideal carrier leaves DC. The residual measures *all*
        // images, including those too close to resolve with a short FFT.
        let mut error = 0.0_f64;
        for (i, sample) in samples[240..11_760].iter().enumerate() {
            let ideal = phasor(hz, 12_000.0, i + 240);
            error += f64::from((*sample - ideal).norm_sqr());
        }
        let rms = (error / 11_520.0).sqrt();
        assert!(rms < 0.0001, "{input} Hz clock, {hz} Hz carrier, RMS {rms}");
    }
}

#[test]
fn downsampling_does_not_fold_a_carrier_back_into_the_band() {
    for hz in [6600.0, -7000.0] {
        let samples = convert_tone(24_000.0, hz);
        assert!(samples[240..11_760].iter().all(|s| s.norm() < 0.0001));
    }
}

#[test]
fn rate_changes_and_small_frames_keep_the_same_sample_times() {
    let mut clock = Clock::new(12_000);
    let mut reference = Vec::new();
    let mut actual = Vec::new();
    let mut cursor = 0.0;
    let mut base = 0;
    for (input, count) in [
        (12_300.0, 410),
        (12_000.0, 1),
        (24_000.0, 63),
        (10_800.0, 239),
        (12_001.188, 600),
        (12_000.0, 257),
    ] {
        clock.set_input(input).unwrap();
        let ramp: Vec<_> = (base..base + count)
            .map(|i| {
                let x = i as f32 / 2048.0;
                Complex32::new(x, 0.5 - x)
            })
            .collect();
        base += count;
        while cursor <= (base - 1) as f64 {
            reference.push(cursor as f32 / 2048.0);
            cursor += input / 12_000.0;
        }
        for sample in ramp {
            actual.extend(clock.push(&[sample]));
            assert!(clock.resampler.pending() <= 192);
        }
    }
    actual.extend(clock.resampler.finish());
    assert_eq!(actual.len(), reference.len());
    for (sample, expected) in actual.into_iter().zip(reference) {
        assert!(
            (sample.re - expected).abs() < 0.000005,
            "{sample} expected {expected}"
        );
        assert!((sample.im - (0.5 - expected)).abs() < 0.000005);
    }
}

#[test]
fn the_clock_reaches_the_last_captured_instant_before_a_gap() {
    // 487 groups of 41 input intervals each span exactly 40 output
    // intervals. The second case spans one second at both rates.
    for (input, last_wire, last_output) in
        [(12_300.0, 487 * 41, 487 * 40), (12_001.0, 12_001, 12_000)]
    {
        for chunk in [37, 512] {
            for short in [false, true] {
                let mut clock = Clock::new(12_000);
                clock.set_input(input).unwrap();
                let count = last_wire + usize::from(!short);
                let mut wire = vec![Complex32::default(); count];
                let marker = Complex32::new(0.25, -0.75);
                wire[count - 1] = marker;
                let mut samples = Vec::new();
                for frame in wire.chunks(chunk) {
                    samples.extend(clock.push(frame));
                }
                samples.extend(clock.resampler.finish());
                assert_eq!(samples.len(), last_output + usize::from(!short));
                if !short {
                    assert_eq!(samples.last(), Some(&marker));
                }
                assert!(clock.resampler.finish().is_empty());
            }
        }
    }
}

#[test]
fn nominal_rate_preserves_every_bit_and_does_not_wait_for_more_iq() {
    let mut clock = Clock::new(12_000);
    for count in [1, 4096, 2, 37, 1] {
        let wire: Vec<_> = (0..count)
            .map(|i| Complex32::new(i as f32 / 4096.0, -0.0))
            .collect();
        let result = clock.push(&wire);
        assert_eq!(result.len(), count);
        for (sample, original) in result.iter().zip(wire) {
            assert_eq!(sample.re.to_bits(), original.re.to_bits());
            assert_eq!(sample.im.to_bits(), original.im.to_bits());
        }
    }
    assert!(clock.resampler.finish().is_empty());
}
