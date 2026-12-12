//! Receive presets for IARU Region 3. Sources and exceptions: docs/DECISIONS.md.
use serde::Serialize;

pub const PRESET_RATE: u32 = 2_048_000;
pub const CW_AUDIO_HZ: i64 = 700;

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BandPreset {
    pub meters: u16,
    pub low_hz: i64,
    pub high_hz: i64,
    pub center_hz: i64,
    pub ft8_hz: i64,
    pub ft4_hz: Option<i64>,
    pub js8_hz: Option<i64>,
    pub cw_hz: i64,
    pub cw_low_hz: i64,
    pub cw_high_hz: i64,
}

#[derive(Clone, Copy, Debug)]
pub struct PresetSlice {
    pub name: &'static str,
    pub mode: &'static str,
    pub offset_hz: i64,
    pub decoder: &'static str,
}

impl BandPreset {
    // Receive starting points (RTTY, Olivia, PSK31), not fixed channels.
    pub fn text_dials(self) -> (i64, i64, i64) {
        match self.meters {
            160 => (1_838_000, 1_835_000, 1_838_000),
            80 => (3_580_000, 3_583_000, 3_580_000),
            60 => (5_357_000, 5_357_000, 5_357_000),
            40 => (7_045_000, 7_072_000, 7_070_000),
            30 => (10_140_000, 10_142_000, 10_142_000),
            20 => (14_083_000, 14_107_000, 14_070_000),
            17 => (18_105_000, 18_102_000, 18_100_000),
            15 => (21_085_000, 21_072_000, 21_070_000),
            12 => (24_925_000, 24_922_000, 24_920_000),
            10 => (28_085_000, 28_122_000, 28_120_000),
            _ => (self.ft8_hz, self.ft8_hz, self.ft8_hz),
        }
    }

    pub fn slices(self) -> impl Iterator<Item = PresetSlice> {
        [
            ("ft8", "FT8", Some(self.ft8_hz), "jt9"),
            ("ft4", "FT4", self.ft4_hz, "jt9"),
            ("js8", "JS8Call", self.js8_hz, "js8call"),
            ("cw", "CW", Some(self.cw_hz - CW_AUDIO_HZ), "cw"),
        ]
        .into_iter()
        .filter_map(move |(name, mode, dial, decoder)| {
            Some(PresetSlice {
                name,
                mode,
                offset_hz: dial? - self.center_hz,
                decoder,
            })
        })
    }
}

pub const PRESETS: &[BandPreset] = &[
    BandPreset {
        meters: 160,
        low_hz: 1_800_000,
        high_hz: 2_000_000,
        center_hz: 1_810_000,
        ft8_hz: 1_840_000,
        ft4_hz: None,
        js8_hz: Some(1_842_000),
        cw_hz: 1_836_000,
        cw_low_hz: 1_800_000,
        cw_high_hz: 1_840_000,
    },
    BandPreset {
        meters: 80,
        low_hz: 3_500_000,
        high_hz: 3_900_000,
        center_hz: 3_530_000,
        ft8_hz: 3_573_000,
        ft4_hz: Some(3_568_000),
        js8_hz: Some(3_578_000),
        cw_hz: 3_560_000,
        cw_low_hz: 3_500_000,
        cw_high_hz: 3_560_000,
    },
    BandPreset {
        meters: 60,
        low_hz: 5_351_500,
        high_hz: 5_366_500,
        center_hz: 5_340_000,
        ft8_hz: 5_357_000,
        ft4_hz: Some(5_357_000),
        js8_hz: None,
        cw_hz: 5_353_000,
        cw_low_hz: 5_351_500,
        cw_high_hz: 5_354_000,
    },
    BandPreset {
        meters: 40,
        low_hz: 7_000_000,
        high_hz: 7_200_000,
        center_hz: 7_010_000,
        ft8_hz: 7_074_000,
        ft4_hz: Some(7_047_500),
        js8_hz: Some(7_078_000),
        cw_hz: 7_030_000,
        cw_low_hz: 7_000_000,
        cw_high_hz: 7_040_000,
    },
    BandPreset {
        meters: 30,
        low_hz: 10_100_000,
        high_hz: 10_150_000,
        center_hz: 10_100_000,
        ft8_hz: 10_136_000,
        ft4_hz: Some(10_140_000),
        js8_hz: Some(10_130_000),
        cw_hz: 10_116_000,
        cw_low_hz: 10_110_000,
        cw_high_hz: 10_130_000,
    },
    BandPreset {
        meters: 20,
        low_hz: 14_000_000,
        high_hz: 14_350_000,
        center_hz: 14_050_000,
        ft8_hz: 14_074_000,
        ft4_hz: Some(14_080_000),
        js8_hz: Some(14_078_000),
        cw_hz: 14_060_000,
        cw_low_hz: 14_000_000,
        cw_high_hz: 14_070_000,
    },
    BandPreset {
        meters: 17,
        low_hz: 18_068_000,
        high_hz: 18_168_000,
        center_hz: 18_068_000,
        ft8_hz: 18_100_000,
        ft4_hz: Some(18_104_000),
        js8_hz: Some(18_104_000),
        cw_hz: 18_086_000,
        cw_low_hz: 18_068_000,
        cw_high_hz: 18_095_000,
    },
    BandPreset {
        meters: 15,
        low_hz: 21_000_000,
        high_hz: 21_450_000,
        center_hz: 21_030_000,
        ft8_hz: 21_074_000,
        ft4_hz: Some(21_140_000),
        js8_hz: Some(21_078_000),
        cw_hz: 21_060_000,
        cw_low_hz: 21_000_000,
        cw_high_hz: 21_070_000,
    },
    BandPreset {
        meters: 12,
        low_hz: 24_890_000,
        high_hz: 24_990_000,
        center_hz: 24_890_000,
        ft8_hz: 24_915_000,
        ft4_hz: Some(24_919_000),
        js8_hz: Some(24_922_000),
        cw_hz: 24_906_000,
        cw_low_hz: 24_890_000,
        cw_high_hz: 24_915_000,
    },
    BandPreset {
        meters: 10,
        low_hz: 28_000_000,
        high_hz: 29_700_000,
        center_hz: 28_030_000,
        ft8_hz: 28_074_000,
        ft4_hz: Some(28_180_000),
        js8_hz: Some(28_078_000),
        cw_hz: 28_055_000,
        cw_low_hz: 28_000_000,
        cw_high_hz: 28_070_000,
    },
];

pub fn preset(meters: u16) -> Option<BandPreset> {
    PRESETS.iter().copied().find(|band| band.meters == meters)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn valid(band: BandPreset) -> bool {
        band.cw_hz >= band.cw_low_hz
            && band.cw_hz <= band.cw_high_hz
            && band.slices().all(|slice| {
                let dial = band.center_hz + slice.offset_hz;
                (5_000..=900_000).contains(&slice.offset_hz.abs())
                    && (band.low_hz..=band.high_hz).contains(&dial)
            })
    }

    #[test]
    fn all_presets_have_usable_offsets_and_amateur_dials() {
        assert_eq!(PRESETS.len(), 10);
        for band in PRESETS {
            assert!(valid(*band), "{band:?}");
            let cw = band.slices().find(|slice| slice.mode == "CW").unwrap();
            assert_eq!(band.center_hz + cw.offset_hz + CW_AUDIO_HZ, band.cw_hz);
            assert!(!valid(BandPreset {
                center_hz: band.ft8_hz,
                ..*band
            }));
            assert!(!valid(BandPreset {
                center_hz: band.center_hz + 2_000_000,
                ..*band
            }));
        }
        assert!(preset(160).unwrap().ft4_hz.is_none());
        assert!(preset(60).unwrap().js8_hz.is_none());
        assert!(
            !PRESETS
                .iter()
                .any(|band| (band.low_hz..=band.high_hz).contains(&7_250_000))
        );
    }
}
