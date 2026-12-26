use std::io::{self, Write};
use tdigi_core::{
    Result,
    bands::{self, BandPreset},
    config::{Config, Source},
    decoder::Mode,
    settings::{ReceivePlan, Settings, WorkingFrequency},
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

pub(super) fn select(
    mut settings: Settings,
    band: BandPreset,
    disabled: &[super::ModeArg],
) -> Result<Config> {
    let mut source = settings.source.take().ok_or("expected a receive source")?;
    let enabled =
        |mode| settings.decode.visible(mode) && !disabled.iter().any(|flag| flag.matches(mode));
    // Filter this session's rows before Kiwi chooses a focus or a wideband
    // source checks whether the selected dials fit its sampling rate.
    let kiwi = matches!(source, Source::WebSdr { .. });
    let rows_for = |focus| {
        let include = |mode| Some(mode) == focus || enabled(mode);
        let region = settings.station.iaru_region;
        let mut rows = settings.effective_rows(region, band.meters);
        // Unlike FT8 and FT4, Kiwi can include a fallback JS8 dial even when
        // the profile has no row for it. An explicit disabled row suppresses it.
        if kiwi
            && !include(Mode::Js8)
            && let Some(dial_hz) = band.js8_hz
            && !rows.iter().any(|r| r.mode == Mode::Js8)
        {
            rows.push(WorkingFrequency {
                region,
                meters: band.meters,
                mode: Mode::Js8,
                dial_hz,
                enabled: false,
            });
        }
        for row in &mut rows {
            row.enabled &= include(row.mode);
        }
        rows
    };
    match &mut source {
        Source::File { .. } => return Err("Band presets require a live source".into()),
        Source::Ic7760 { .. } => {
            return Err(
                "Band presets need a tunable IQ source. Tune audio receivers on the radio.".into(),
            );
        }
        Source::RtlTcp { freq_hz, .. }
        | Source::Soapy { freq_hz, .. }
        | Source::Driver { freq_hz, .. } => *freq_hz = band.center_hz,
        Source::WebSdr {
            rate,
            freq_hz,
            extra_slices,
            ..
        } => {
            let generated = matches!(settings.receive_plan, Some(ReceivePlan::Kiwi { .. }));
            // A disabled JS8 focus is a tuning reference only. Do not require
            // a decoder to reserve its passband.
            let js8 = !enabled(Mode::Js8) || tdigi_core::js8::available();
            let mut receiver = settings.clone();
            let mut tune = |focus, rate| {
                receiver.working_frequencies = rows_for(focus);
                receiver.kiwi_slices(band.meters, focus, rate, js8)
            };
            let (center, slices) = tune(None, *rate)?;
            *freq_hz = center;
            for mut extra in std::mem::take(extra_slices) {
                // Only explicit lists opt out as a unit. A preset can gain a
                // companion that did not fit on the previous band.
                if !generated && !extra.slices.iter().any(|slice| enabled(slice.mode)) {
                    continue;
                }
                let Some(focus) = extra.slices.first().map(|slice| slice.mode) else {
                    continue;
                };
                let (center, mut companions) = match tune(Some(focus), 12_000) {
                    Err(_) if !enabled(focus) => continue,
                    result => result?,
                };
                companions.retain(|slice| enabled(slice.mode));
                let Some(first) = companions.first() else {
                    continue;
                };
                if !generated && first.mode != focus {
                    // Explicit inputs promote their first remaining mode.
                    (extra.center_hz, extra.slices) = tune(Some(first.mode), 12_000)?;
                } else {
                    extra.center_hz = center;
                    extra.slices = companions;
                }
                extra_slices.push(extra);
            }
            // Validate these exact dials once. Rebuilding a preset from the
            // filtered list would treat its first companion as the focus.
            settings.source = Some(source);
            settings.receive_plan = Some(ReceivePlan::Explicit { slices });
            return settings.runtime();
        }
    }
    settings.working_frequencies = rows_for(None);
    settings.set_band(source, band.meters)?;
    settings.runtime()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ModeArg;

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
        let plan = select(settings, ten, &[ModeArg::Ft4]).unwrap();
        assert_eq!(plan.source.rate_and_center(), (240_000, 28_030_000));
        let dials = plan
            .slices
            .iter()
            .map(|slice| (slice.mode, slice.offset_hz))
            .collect::<Vec<_>>();
        assert_eq!(dials, [(Mode::Ft8, 44_000), (Mode::Cw, 24_300)]);
    }
}
