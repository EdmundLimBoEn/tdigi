use std::io::{self, Write};
pub(super) use tdigi_core::settings::BAND_AUDIO_INPUT as AUDIO_INPUT;
use tdigi_core::{
    Result,
    bands::{self, BandPreset},
    settings::Settings,
};

pub(super) fn preset(value: &str) -> std::result::Result<BandPreset, &'static str> {
    value
        .parse()
        .ok()
        .and_then(bands::preset)
        .ok_or("Unknown band preset")
}

pub(super) fn list() -> Result<()> {
    let settings = Settings::default();
    let mut output = io::stdout().lock();
    writeln!(output, "meters\tcenter_hz\tmode\tdial_hz")?;
    for band in bands::PRESETS {
        for row in settings.effective_rows(settings.station.iaru_region, band.meters) {
            writeln!(
                output,
                "{}\t{}\t{}\t{}",
                band.meters, band.center_hz, row.mode, row.dial_hz
            )?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ModeArg;
    use tdigi_core::{
        config::{Config, Source},
        decoder::Mode,
        settings::{ReceivePlan, WorkingFrequency},
    };

    fn select(settings: Settings, band: BandPreset, disabled: &[ModeArg]) -> Result<Config> {
        settings.runtime_on_band(band, &tdigi_core::Cancel::new(), |mode| {
            disabled
                .iter()
                .any(|flag| flag.matches(mode))
                .then_some(false)
        })
    }

    #[test]
    fn ic7760_audio_cannot_tune_a_band_preset() {
        let settings = Settings::parse(
            r#"version: 1
swl: true
source:
  type: ic7760
  port: fixture
  virtual_port: a
  baud: 19200
  address: 178
  ptt_method: cat
  audio_device: fixture
  audio_channel: 0
  receiver: main
  rate: 48000
  freq_hz: 14074000
receive_plan: {kind: explicit, slices: [{name: ft8, mode: FT8, offset_hz: 0, decoder: jt9}]}
"#,
        )
        .unwrap();
        let error = select(settings, preset("40").unwrap(), &[]).unwrap_err();
        assert_eq!(error.to_string(), AUDIO_INPUT);
    }

    #[test]
    fn band_selection_can_gain_a_dial_at_the_connected_kiwi_rate() {
        use tdigi_core::{
            Cancel,
            radio::{CentreProvenance, RetuneOutcome},
            source::{IqBlock, IqSource, SourceInfo},
        };
        struct Receiver(SourceInfo);
        impl IqSource for Receiver {
            fn info(&self) -> SourceInfo {
                self.0
            }
            fn read_block(&mut self, _: &Cancel) -> Result<Option<IqBlock>> {
                Ok(None)
            }
            fn set_rx_center(&mut self, hz: i64, _: &Cancel) -> Result<RetuneOutcome> {
                self.0.rf_center_hz = hz;
                Ok(RetuneOutcome {
                    info: self.0,
                    provenance: CentreProvenance::Requested,
                    discarded_samples: 0,
                })
            }
        }
        let settings = Settings::parse(
            r#"version: 1
swl: true
source: {type: web_sdr, url: "ws://localhost:8073", rate: 12000, freq_hz: 14074000, opted_in: true}
receive_plan: {kind: explicit, slices: [{name: ft8, mode: FT8, offset_hz: 0, decoder: jt9}]}
working_frequencies: [{region: 3, meters: 30, mode: FT4, dial_hz: 10146000, enabled: true}]
"#,
        )
        .unwrap();
        let mut config = select(settings, preset("30").unwrap(), &[ModeArg::Js8call]).unwrap();
        assert_eq!(config.slices.len(), 1);
        let mut receiver = Receiver(SourceInfo {
            rate_hz: 24_000,
            rf_center_hz: config.source.rate_and_center().1,
            start_utc: time::OffsetDateTime::UNIX_EPOCH,
        });
        let jt9 = std::env::current_exe().unwrap();
        config
            .apply_kiwi_rate(&mut receiver, &jt9, &Cancel::new())
            .unwrap();
        let dials: Vec<_> = config
            .slices
            .iter()
            .map(|s| (s.mode, receiver.info().rf_center_hz + s.offset_hz))
            .collect();
        assert_eq!(dials, [(Mode::Ft8, 10_136_000), (Mode::Ft4, 10_146_000)]);
    }

    #[test]
    fn kiwi_fits_the_enabled_dial_instead_of_an_invisible_one() {
        let settings = Settings::parse(
            r#"version: 1
swl: true
source: {type: web_sdr, url: "ws://localhost:8073", rate: 12000, freq_hz: 14074000, opted_in: true}
receive_plan: {kind: explicit, slices: [{name: ft8, mode: FT8, offset_hz: 0, decoder: jt9}]}
"#,
        )
        .unwrap();
        let mut hidden = settings.clone();
        hidden.decode.hidden_modes = vec![Mode::Ft8, Mode::Js8];
        for (settings, flags) in [
            (settings, &[ModeArg::Ft8, ModeArg::Js8call][..]),
            (hidden, &[]),
        ] {
            let plan = select(settings, preset("40").unwrap(), flags).unwrap();
            assert_eq!(plan.source.rate_and_center(), (12_000, 7_049_000));
            assert_eq!(plan.slices.len(), 1);
            assert_eq!(plan.slices[0].mode, Mode::Ft4);
            assert_eq!(plan.slices[0].offset_hz, -1_500);
        }
    }

    #[test]
    fn disabled_kiwi_extras_do_not_block_the_primary_receiver() {
        let settings = Settings::parse(
            r#"version: 1
swl: true
source:
  type: web_sdr
  url: "ws://localhost:8073"
  rate: 12000
  freq_hz: 14074000
  opted_in: true
  extra_slices:
    - url: "ws://127.0.0.1:8074"
      center_hz: 14080000
      slices: [{name: ft4, mode: FT4, decoder: jt9, offset_hz: 0}]
receive_plan: {kind: explicit, slices: [{name: ft8, mode: FT8, offset_hz: 0, decoder: jt9}]}
"#,
        )
        .unwrap();
        let mut hidden = settings.clone();
        hidden.decode.hidden_modes = vec![Mode::Ft4, Mode::Js8];
        for (settings, flags) in [
            (settings, &[ModeArg::Ft4, ModeArg::Js8call][..]),
            (hidden, &[]),
        ] {
            let plan = select(settings, preset("40").unwrap(), flags).unwrap();
            assert_eq!(plan.source.rate_and_center(), (12_000, 7_075_500));
            assert_eq!(plan.slices.len(), 1);
            assert_eq!(plan.slices[0].mode, Mode::Ft8);
            assert_eq!(
                plan.source.rate_and_center().1 + plan.slices[0].offset_hz,
                7_074_000
            );
            let Source::WebSdr { extra_slices, .. } = plan.source else {
                panic!("expected KiwiSDR");
            };
            assert!(extra_slices.is_empty());
        }
    }

    #[test]
    fn generated_companions_depend_on_the_requested_band() {
        let profile = r#"version: 1
swl: true
decode: {hidden_modes: [JS8Call]}
source:
  type: web_sdr
  url: "ws://localhost:8073"
  rate: 12000
  freq_hz: 7075500
  opted_in: true
  extra_slices:
    - url: "ws://127.0.0.1:8074"
      center_hz: 7049000
      slices: [{name: ft4, mode: FT4, decoder: jt9, offset_hz: -1500}]
receive_plan: {kind: kiwi, meters: 40, focus: FT8}
"#;
        let overlap = format!(
            "{profile}working_frequencies: [{{region: 3, meters: 40, mode: FT4, dial_hz: 7076000, enabled: true}}]\n"
        );
        for yaml in [profile, &overlap] {
            let settings = Settings::parse(yaml).unwrap();
            let target = select(settings, preset("20").unwrap(), &[ModeArg::Ft4]).unwrap();
            let Source::WebSdr { extra_slices, .. } = target.source else {
                panic!("expected KiwiSDR");
            };
            assert_eq!(extra_slices.len(), 1);
            let extra = &extra_slices[0];
            assert_eq!(extra.url, "ws://127.0.0.1:8074");
            assert_eq!(extra.slices.len(), 1);
            assert_eq!(extra.slices[0].mode, Mode::Ft8);
            assert_eq!(extra.center_hz, 14_078_500);
            assert_eq!(extra.slices[0].offset_hz, -4_500);
        }

        // An explicit FT4-only receiver has no automatic companions.
        let explicit = profile.replace(
            "kind: kiwi, meters: 40, focus: FT8",
            "kind: explicit, slices: [{name: ft8, mode: FT8, decoder: jt9, offset_hz: -1500}]",
        );
        let settings = Settings::parse(&explicit).unwrap();
        let plan = select(settings, preset("20").unwrap(), &[ModeArg::Ft4]).unwrap();
        assert!(
            matches!(plan.source, Source::WebSdr { extra_slices, .. } if extra_slices.is_empty())
        );
    }

    #[test]
    fn disabled_kiwi_focus_only_yields_to_a_companion_on_the_requested_band() {
        let profile = r#"version: 1
swl: true
decode: {hidden_modes: [JS8Call]}
source:
  type: web_sdr
  url: "ws://localhost:8073"
  rate: 12000
  freq_hz: 14078500
  opted_in: true
  extra_slices:
    - url: "ws://127.0.0.1:8074"
      center_hz: 14078500
      slices:
        - {name: ft4, mode: FT4, decoder: jt9, offset_hz: 1500}
        - {name: ft8, mode: FT8, decoder: jt9, offset_hz: -4500}
receive_plan: {kind: kiwi, meters: 20, focus: FT8}
"#;
        let explicit = profile.replace(
            "kind: kiwi, meters: 20, focus: FT8",
            "kind: explicit, slices: [{name: ft8, mode: FT8, decoder: jt9, offset_hz: -4500}]",
        );
        let hidden = explicit.replace("[JS8Call]", "[FT4, JS8Call]");
        let disable_ft4 = &[ModeArg::Ft4][..];
        for (yaml, flags, generated) in [
            (profile, disable_ft4, true),
            (explicit.as_str(), disable_ft4, false),
            (hidden.as_str(), &[], false),
        ] {
            let settings = Settings::parse(yaml).unwrap();
            for (meters, dial, custom, overlap) in [
                (20, 14_074_000, None, true),
                (40, 7_074_000, None, false),
                (160, 1_840_000, None, false),
                (40, 7_074_000, Some(true), true),
                (40, 7_074_000, Some(false), false),
            ] {
                let mut settings = settings.clone();
                if let Some(enabled) = custom {
                    settings.working_frequencies.push(WorkingFrequency {
                        region: settings.station.iaru_region,
                        meters,
                        mode: Mode::Ft4,
                        dial_hz: 7_076_000,
                        enabled,
                    });
                }
                let plan = select(settings, bands::preset(meters).unwrap(), flags).unwrap();
                assert_eq!(plan.source.rate_and_center(), (12_000, dial + 1500));
                assert_eq!(plan.slices.len(), 1);
                assert_eq!(plan.slices[0].mode, Mode::Ft8);
                assert_eq!(plan.slices[0].offset_hz, -1500);
                let Source::WebSdr { extra_slices, .. } = plan.source else {
                    panic!("expected KiwiSDR");
                };
                assert_eq!(
                    extra_slices.len(),
                    usize::from(overlap),
                    "{meters}m {custom:?}"
                );
                if let Some(extra) = extra_slices.first() {
                    let center = if !generated {
                        dial + 1500 // Explicit list promoted its active companion.
                    } else if meters == 20 {
                        14_078_500
                    } else {
                        7_076_500
                    };
                    assert_eq!(extra.center_hz, center);
                    assert_eq!(extra.slices.len(), 1);
                    assert_eq!(extra.slices[0].mode, Mode::Ft8);
                    assert_eq!(extra.slices[0].offset_hz, dial - center);
                }
            }
        }
    }

    #[test]
    fn disabled_js8_still_constrains_a_generated_secondary_passband() {
        let mut settings = Settings::parse(
            r#"version: 1
swl: true
source:
  type: web_sdr
  url: "ws://localhost:8073"
  rate: 12000
  freq_hz: 14078500
  opted_in: true
  extra_slices:
    - url: "ws://127.0.0.1:8074"
      center_hz: 14078500
      slices: [{name: js8, mode: JS8Call, decoder: js8call, offset_hz: -500}]
receive_plan: {kind: explicit, slices: [{name: ft8, mode: FT8, decoder: jt9, offset_hz: -4500}]}
"#,
        )
        .unwrap();
        // Model a loaded preset without depending on installed JS8 helpers.
        settings.receive_plan = Some(ReceivePlan::Kiwi {
            meters: 20,
            focus: Some(Mode::Ft8),
        });
        let band = preset("80").unwrap();
        let disabled = &[ModeArg::Js8call];
        let target = select(settings.clone(), band, disabled).unwrap();
        assert_eq!(target.source.rate_and_center(), (12_000, 3_572_000));
        let Source::WebSdr { extra_slices, .. } = target.source else {
            panic!("expected KiwiSDR");
        };
        let [extra] = extra_slices.as_slice() else {
            panic!("expected one secondary");
        };
        assert_eq!(extra.center_hz, 3_576_500);
        assert_eq!(extra.slices.len(), 1);
        assert_eq!(extra.slices[0].mode, Mode::Ft8);
        assert_eq!(extra.slices[0].offset_hz, -3_500);

        // FT4 alone does not fit alongside JS8 at this rate.
        let no_fit = select(settings.clone(), band, &[ModeArg::Js8call, ModeArg::Ft8]).unwrap();
        assert!(
            matches!(no_fit.source, Source::WebSdr { extra_slices, .. } if extra_slices.is_empty())
        );
        settings.working_frequencies.push(WorkingFrequency {
            region: settings.station.iaru_region,
            meters: 80,
            mode: Mode::Js8,
            dial_hz: 3_578_000,
            enabled: false,
        });
        let no_dial = select(settings, band, disabled).unwrap();
        assert!(
            matches!(no_dial.source, Source::WebSdr { extra_slices, .. } if extra_slices.is_empty())
        );
    }

    #[test]
    fn disabled_ft8_cannot_displace_a_visible_ft4_companion() {
        let settings = Settings::parse(
            r#"version: 1
swl: true
source:
  type: web_sdr
  url: "ws://localhost:8073"
  rate: 12000
  freq_hz: 14078500
  opted_in: true
  extra_slices:
    - url: "ws://127.0.0.1:8074"
      center_hz: 14078500
      slices:
        - {name: js8, mode: JS8Call, decoder: js8call, offset_hz: -500}
        - {name: ft4, mode: FT4, decoder: jt9, offset_hz: 1500}
working_frequencies: [{region: 3, meters: 40, mode: FT4, dial_hz: 7083000, enabled: true}]
receive_plan: {kind: explicit, slices: [{name: ft4, mode: FT4, decoder: jt9, offset_hz: 1500}]}
"#,
        )
        .unwrap();
        let plan = select(
            settings,
            preset("40").unwrap(),
            &[ModeArg::Ft8, ModeArg::Js8call],
        )
        .unwrap();
        let Source::WebSdr { extra_slices, .. } = plan.source else {
            panic!("expected KiwiSDR");
        };
        assert_eq!(extra_slices.len(), 1);
        let extra = &extra_slices[0];
        assert_eq!(extra.slices.len(), 1);
        assert_eq!(extra.slices[0].mode, Mode::Ft4);
        assert_eq!(extra.center_hz + extra.slices[0].offset_hz, 7_083_000);
    }

    #[test]
    fn disabled_modes_do_not_need_to_fit_the_receiver_bandwidth() {
        let yaml = include_str!("../../../examples/m1-rtl-tcp.yaml").replace("2048000", "240000");
        let settings = Settings::parse(&yaml).unwrap();
        let ten = preset("10").unwrap();
        assert!(select(settings.clone(), ten, &[]).is_err());
        let plan = select(settings, ten, &[ModeArg::Ft4, ModeArg::Js8call]).unwrap();
        assert_eq!(plan.source.rate_and_center(), (240_000, 28_030_000));
        let dials = plan
            .slices
            .iter()
            .map(|slice| (slice.mode, slice.offset_hz))
            .collect::<Vec<_>>();
        assert_eq!(
            dials,
            [
                (Mode::Ft8, 44_000),
                (Mode::Cw, 24_300),
                (Mode::Rtty, 55_000),
                (Mode::Psk31, 90_000),
                (Mode::Olivia, 92_000)
            ]
        );
    }
}
