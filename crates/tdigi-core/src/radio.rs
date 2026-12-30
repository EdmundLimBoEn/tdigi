//! Receive-only RF centre capabilities and pure passband placement.
use crate::{Result, source::SourceInfo};
use serde::Serialize;

pub mod audio;
#[cfg(feature = "audio-input")]
pub mod audio_input;
pub mod flrig;
pub mod g90;
pub mod ic705;
pub mod ic7760;
pub mod icom;
pub mod interfaces;
pub mod loopback;
pub mod multichannel;
pub mod native;
pub mod registry;
pub mod rigctld;
pub mod serial;
pub mod smartsdr;
pub mod tci;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum CentreProvenance {
    Verified,
    Requested,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TuningRange {
    pub minimum_hz: i64,
    pub maximum_hz: i64,
    /// Zero means continuous integer-Hz tuning.
    pub step_hz: i64,
}

impl TuningRange {
    pub fn contains(&self, hz: i64) -> bool {
        self.minimum_hz > 0
            && self.minimum_hz <= hz
            && hz <= self.maximum_hz
            && self.step_hz >= 0
            && (self.step_hz == 0 || (hz - self.minimum_hz) % self.step_hz == 0)
    }

    fn neighbours(&self, hz: i64) -> [i64; 2] {
        if self.step_hz <= 1 {
            return [hz, hz];
        }
        let step = i128::from(self.step_hz);
        let origin = i128::from(self.minimum_hz);
        let below = origin + (i128::from(hz) - origin).div_euclid(step) * step;
        let clamp = |v: i128| v.clamp(i128::from(i64::MIN), i128::from(i64::MAX)) as i64;
        [clamp(below), clamp(below + step)]
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", content = "ranges", rename_all = "camelCase")]
pub enum TuningCapability {
    Fixed,
    RequestedOnly(Vec<TuningRange>),
    Verified(Vec<TuningRange>),
}

impl TuningCapability {
    pub fn ranges(&self) -> &[TuningRange] {
        match self {
            Self::Fixed => &[],
            Self::RequestedOnly(ranges) | Self::Verified(ranges) => ranges,
        }
    }

    pub fn can_tune(&self, hz: i64) -> bool {
        self.ranges().iter().any(|range| range.contains(hz))
    }
}

/// A successful retune begins a fresh segment at index zero. A requested
/// centre does not authorize frequency-labelled decoding.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RetuneOutcome {
    pub info: SourceInfo,
    pub provenance: CentreProvenance,
    pub discarded_samples: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RfFootprint {
    /// Absolute RF, including transition band.
    pub low_hz: i64,
    pub high_hz: i64,
}

/// Conservative usable interval for sources without measured RF bandwidth.
pub fn usable_half_width(rate_hz: u32) -> i64 {
    (i64::from(rate_hz) * 45 / 100).min(900_000)
}

pub(crate) fn valid_rf_edges(low_hz: i64, high_hz: i64) -> bool {
    low_hz > 0 && low_hz <= high_hz
}

fn centre_interval(half_width: i64, f: RfFootprint) -> Option<(i64, i64)> {
    if half_width <= 0 || !valid_rf_edges(f.low_hz, f.high_hz) {
        return None;
    }
    let low = f.high_hz.checked_sub(half_width)?.max(1);
    let high = f.low_hz.saturating_add(half_width);
    (low <= high).then_some((low, high))
}

pub fn slice_usable(center_hz: i64, half_width: i64, footprint: RfFootprint) -> bool {
    centre_interval(half_width, footprint)
        .is_some_and(|(low, high)| (low..=high).contains(&center_hz))
}

/// Keep the current centre if the VFO fits. Otherwise preserve as many slices
/// as possible, then prefer DC clearance and margin to the tuning limits.
pub fn plan_center(
    cap: &TuningCapability,
    current_hz: i64,
    half_width: i64,
    vfo: RfFootprint,
    slices: &[RfFootprint],
) -> Result<i64> {
    let (min, max) =
        centre_interval(half_width, vfo).ok_or("VFO passband outside usable RF span")?;
    if (min..=max).contains(&current_hz) {
        return Ok(current_hz);
    }
    if matches!(cap, TuningCapability::Fixed) {
        return Err("fixed source: frequency outside usable RF span".into());
    }

    const DC_CLEARANCE_HZ: i64 = 5_000;
    let dial_midpoint = vfo.low_hz + (vfo.high_hz - vfo.low_hz) / 2;
    let narrow = vfo.high_hz - vfo.low_hz < 20_000;
    let preferred = if narrow {
        dial_midpoint.saturating_sub(10_000)
    } else {
        dial_midpoint
    };
    let intervals: Vec<_> = slices
        .iter()
        .filter_map(|slice| centre_interval(half_width, *slice))
        .collect();
    let mut best = None;
    for range in cap.ranges() {
        let low = min.max(range.minimum_hz);
        let high = max.min(range.maximum_hz);
        if low > high {
            continue;
        }
        // Within each slice overlap and DC-safe region, headroom peaks at
        // the range midpoint or a boundary. Try both middle Hz for odd spans
        // and the tuner steps on either side of every candidate.
        let radius = (high - low) / 2;
        let mut points = vec![low, high, low + radius, high - radius];
        if narrow {
            points.extend([
                dial_midpoint
                    .saturating_sub(DC_CLEARANCE_HZ)
                    .clamp(low, high),
                dial_midpoint
                    .saturating_add(DC_CLEARANCE_HZ)
                    .clamp(low, high),
            ]);
        }
        for &(a, b) in &intervals {
            points.extend([a.clamp(low, high), b.clamp(low, high)]);
        }
        points.sort_unstable();
        points.dedup();
        for hz in points.into_iter().flat_map(|p| range.neighbours(p)) {
            if !(low..=high).contains(&hz) || !range.contains(hz) {
                continue;
            }
            let preserved = intervals
                .iter()
                .filter(|&&(a, b)| (a..=b).contains(&hz))
                .count();
            // Do not accidentally favour DC for a narrow listening channel.
            let dc_safe = !narrow || hz.abs_diff(dial_midpoint) >= DC_CLEARANCE_HZ as u64;
            let headroom = (hz - low).min(high - hz);
            let score = (
                preserved,
                dc_safe,
                headroom,
                std::cmp::Reverse(hz.abs_diff(preferred)),
                std::cmp::Reverse(hz),
            );
            if best.as_ref().is_none_or(|(prev, _)| score > *prev) {
                best = Some((score, hz));
            }
        }
    }
    best.map(|(_, hz)| hz)
        .ok_or_else(|| "no supported RX centre fits VFO passband".into())
}

/// Receiver-scoped control interface. Its implementation delegates to the
/// capture-owned source; there is no second device handle or transmitter.
pub trait RadioControl {
    fn rx_state(&self) -> (SourceInfo, TuningCapability, CentreProvenance);
    fn set_rx_center(&mut self, hz: i64, cancel: &crate::Cancel) -> Result<RetuneOutcome>;
}

impl<T: crate::source::IqSource + ?Sized> RadioControl for T {
    fn rx_state(&self) -> (SourceInfo, TuningCapability, CentreProvenance) {
        (
            self.info(),
            self.tuning_capability(),
            self.centre_provenance(),
        )
    }

    fn set_rx_center(&mut self, hz: i64, cancel: &crate::Cancel) -> Result<RetuneOutcome> {
        crate::source::IqSource::set_rx_center(self, hz, cancel)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn span(low_hz: i64, high_hz: i64) -> RfFootprint {
        RfFootprint { low_hz, high_hz }
    }

    #[test]
    fn retains_current_centre_and_rejects_fixed_off_edge() {
        let cap = TuningCapability::Fixed;
        assert_eq!(
            plan_center(&cap, 14_050_000, 108_000, span(14_074_100, 14_077_300), &[]).unwrap(),
            14_050_000
        );
        assert!(plan_center(&cap, 14_050_000, 108_000, span(14_170_100, 14_173_300), &[]).is_err());
    }

    #[test]
    fn chooses_legal_stepped_centre_preserving_maximum_slices() {
        let cap = TuningCapability::Verified(vec![TuningRange {
            minimum_hz: 13_000_000,
            maximum_hz: 15_000_000,
            step_hz: 5_000,
        }]);
        let vfo = span(14_170_100, 14_173_300);
        let slices = [
            span(14_074_000, 14_077_300),
            span(14_080_000, 14_083_300),
            span(13_950_000, 13_953_300),
        ];
        let centre = plan_center(&cap, 14_050_000, 108_000, vfo, &slices).unwrap();
        assert!(cap.can_tune(centre));
        assert!(slice_usable(centre, 108_000, vfo));
        assert!(slice_usable(centre, 108_000, slices[0]));
        assert!(slice_usable(centre, 108_000, slices[1]));
        assert!(!slice_usable(centre, 108_000, slices[2]));
        let farther = span(14_500_000, 14_503_300);
        let centre = plan_center(&cap, centre, 108_000, farther, &slices).unwrap();
        assert!(slice_usable(centre, 108_000, farther));
        assert!(!slices.iter().any(|s| slice_usable(centre, 108_000, *s)));
    }

    #[test]
    fn maximizes_headroom_at_the_narrow_channel_dc_boundary() {
        let cap = TuningCapability::Verified(vec![TuningRange {
            minimum_hz: 13_000_000,
            maximum_hz: 15_000_000,
            step_hz: 0,
        }]);
        let usb = span(14_170_200, 14_172_800);
        // Both 5 kHz offsets leave 4.5 kHz of margin. Prefer the lower centre.
        let hz = plan_center(&cap, 14_050_000, usable_half_width(24_000), usb, &[]).unwrap();
        assert_eq!(hz, 14_166_500);
    }

    #[test]
    fn keeps_both_slices_on_the_last_step_outside_dc() {
        let cap = TuningCapability::Verified(vec![TuningRange {
            minimum_hz: 14_159_500,
            maximum_hz: 14_174_300,
            step_hz: 600,
        }]);
        let am = span(14_164_200, 14_175_800);
        let slices = [span(14_074_100, 14_077_300), span(14_263_100, 14_266_300)];
        let hz = plan_center(&cap, 14_050_000, usable_half_width(240_000), am, &slices).unwrap();
        assert_eq!(hz, 14_164_900);
    }

    #[test]
    fn wide_channel_uses_the_closer_of_two_equal_margin_centres() {
        let cap = TuningCapability::RequestedOnly(vec![TuningRange {
            minimum_hz: 100_080_001,
            maximum_hz: 100_108_000,
            step_hz: 0,
        }]);
        let wfm = span(99_993_000, 100_207_000);
        let hz = plan_center(&cap, 99_900_000, usable_half_width(320_000), wfm, &[]).unwrap();
        assert_eq!(hz, 100_094_001);
    }

    #[test]
    fn sparse_range_planner_matches_exhaustive_slice_overlap_oracle() {
        let cap = TuningCapability::Verified(vec![
            TuningRange {
                minimum_hz: 10_003,
                maximum_hz: 12_059,
                step_hz: 37,
            },
            TuningRange {
                minimum_hz: 12_140,
                maximum_hz: 13_500,
                step_hz: 83,
            },
        ]);
        let mut seed = 42u64;
        let mut draw = || {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            10_000 + (seed >> 32) as i64 % 3500
        };
        for _ in 0..100 {
            let dial = draw();
            let vfo = span(dial, dial + 50);
            let slices = (0..7)
                .map(|_| {
                    let d = draw();
                    span(d, d + 45)
                })
                .collect::<Vec<_>>();
            let score = |candidate| {
                slices
                    .iter()
                    .filter(|s| slice_usable(candidate, 300, **s))
                    .count()
            };
            let expected = (10_000..=13_500)
                .filter(|candidate| cap.can_tune(*candidate) && slice_usable(*candidate, 300, vfo))
                .map(score)
                .max();
            match expected {
                Some(maximum) => {
                    let actual = plan_center(&cap, 9500, 300, vfo, &slices).unwrap();
                    assert!(cap.can_tune(actual));
                    assert!(slice_usable(actual, 300, vfo));
                    assert_eq!(score(actual), maximum);
                }
                None => assert!(plan_center(&cap, 9500, 300, vfo, &slices).is_err()),
            }
        }
    }

    #[test]
    fn boundaries_and_impossible_requests() {
        let cap = TuningCapability::Verified(vec![TuningRange {
            minimum_hz: 100_000,
            maximum_hz: 110_000,
            step_hz: 5_000,
        }]);
        assert!(plan_center(&cap, 100_000, 1000, span(100_000, 102_001), &[]).is_err());
        assert!(plan_center(&cap, 100_000, 1000, span(102_000, 103_000), &[]).is_err());
        assert!(plan_center(&cap, 100_000, 1000, span(500_000, 500_001), &[]).is_err());
        assert!(!slice_usable(100_000, 1000, span(i64::MAX - 1, i64::MAX)));
        let last = span(i64::MAX - 3_500, i64::MAX);
        let first_usable = i64::MAX - 108_000;
        assert!(!slice_usable(first_usable - 1, 108_000, last));
        assert!(slice_usable(first_usable, 108_000, last));
        assert_eq!(
            plan_center(&TuningCapability::Fixed, i64::MAX, 108_000, last, &[]).unwrap(),
            i64::MAX
        );
        assert_eq!(usable_half_width(240_000), 108_000);
        assert_eq!(usable_half_width(2_048_000), 900_000);
        assert!(slice_usable(
            14_050_000,
            108_000,
            span(13_942_000, 14_158_000)
        ));
        assert!(!slice_usable(
            14_050_000,
            108_000,
            span(13_941_999, 14_158_000)
        ));
    }
}
