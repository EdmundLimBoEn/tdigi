use clap::Args;
use serde::Deserialize;
use std::{
    collections::VecDeque,
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
};
use tdigi_core::{
    Result,
    decoder::Mode,
    dx_info,
    dxcc::CountryFile,
    reporter::parse_message,
    settings::TransmitParity,
    transmit::{
        Parity, StandardMessage,
        periods::{Sample, TxPeriods, summarize},
    },
};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

#[derive(Args)]
pub struct Periods {
    /// TDIGI receive output captured with --jsonl.
    #[arg(long)]
    input: PathBuf,
    #[arg(long, value_parser = ["ft8", "ft4", "js8"])]
    mode: String,
    /// Filter the rows. Both summaries always cover the selected mode.
    #[arg(long, default_value="all", value_parser=["all","even","odd"])]
    period: String,
    /// Only include decodes on this dial frequency.
    #[arg(long)]
    dial_hz: Option<i64>,
    /// Your Maidenhead locator, used for distances.
    #[arg(long, default_value = "")]
    grid: String,
}

#[derive(Deserialize)]
struct Row {
    kind: String,
    mode: String,
    profile: Option<String>,
    dx: Option<Dx>,
    utc: String,
    dial_hz: i64,
    provenance: String,
    message: String,
    low_confidence: Option<bool>,
    rf_epoch: Option<u64>,
}

#[derive(Deserialize)]
struct Dx {
    prefix: String,
    distance_km: Option<u32>,
    approx: bool,
}

fn read(path: &Path) -> Result<VecDeque<Row>> {
    let mut rows = VecDeque::new();
    const MAX_LINE: u64 = 64 * 1024;
    let mut reader = BufReader::new(tdigi_core::regular_file::reader(path)?);
    let mut line = Vec::new();
    loop {
        line.clear();
        let size = reader
            .by_ref()
            .take(MAX_LINE + 1)
            .read_until(b'\n', &mut line)?;
        if size == 0 {
            break;
        }
        if size as u64 > MAX_LINE {
            return Err("A decode record exceeds 64 KiB.".into());
        }
        let row = serde_json::from_slice(&line)?;
        if rows.len() == 500 {
            rows.pop_front();
        }
        rows.push_back(row);
    }
    Ok(rows)
}

impl Periods {
    pub fn run(&self) -> Result<()> {
        if !self.grid.is_empty() && dx_info::grid_position(&self.grid).is_none() {
            return Err("Enter a valid Maidenhead grid.".into());
        }
        let modes: &[Mode] = match self.mode.as_str() {
            "ft4" => &[Mode::Ft4],
            "ft8" => &[Mode::Ft8],
            _ => &[Mode::Js8, Mode::Js8Fast, Mode::Js8Turbo, Mode::Js8Slow],
        };
        let countries = CountryFile::bundled();
        let mut samples = Vec::new();
        let mut rows = Vec::new();
        for row in read(&self.input)? {
            if row.kind != "digital"
                || row.mode != modes[0].to_string()
                || self.dial_hz.is_some_and(|dial| dial != row.dial_hz)
            {
                continue;
            }
            let mode = *modes
                .iter()
                .find(|mode| mode.profile() == row.profile.as_deref())
                .ok_or("Missing or unsupported decode profile.")?;
            let utc = OffsetDateTime::parse(&row.utc, &Rfc3339)?;
            let period = Parity::observed(mode, utc).unwrap();
            // JS8 text is arbitrary. Only trust structured DX data for it.
            let dx = if mode.is_jt9() {
                parse_message(&row.message)
                    .and_then(|p| {
                        dx_info::for_call(&countries, &p.sender, p.grid.as_deref(), &self.grid)
                    })
                    .map(|info| Dx {
                        prefix: info.prefix,
                        distance_km: info.distance_km,
                        approx: info.approximate,
                    })
            } else {
                row.dx
            };
            samples.push(Sample {
                period,
                distance_km: dx.as_ref().and_then(|info| info.distance_km),
                approximate: dx.as_ref().is_some_and(|info| info.approx),
                prefix: dx.map(|info| info.prefix),
            });
            if matches!(
                (self.period.as_str(), period),
                ("all", _) | ("even", Parity::Even) | ("odd", Parity::Odd)
            ) {
                rows.push(serde_json::json!({"utc":row.utc,"period":period,"marker":if period==Parity::Even {"E"} else {"O"},
                    "mode": row.mode,"profile": row.profile, "dial_hz":row.dial_hz, "message":row.message}));
            }
        }
        let stats = summarize(samples);
        writeln!(
            std::io::stdout().lock(),
            "{}",
            serde_json::json!({"even":stats.even,"odd":stats.odd,"rows":rows})
        )?;
        Ok(())
    }
}

#[derive(Args, Default)]
pub struct Selection {
    /// Current receiver's live --jsonl file. Required for directed messages.
    #[arg(long)]
    observations: Option<PathBuf>,
    /// Override the quieter transmit period for CQ only.
    #[arg(long, value_parser = ["even", "odd"])]
    cq_period: Option<String>,
}

impl Selection {
    pub fn select(
        &self,
        mode: Mode,
        dial: u64,
        message: &StandardMessage,
        tie: TransmitParity,
    ) -> Result<Parity> {
        let mut periods = TxPeriods::default();
        if let Some(path) = &self.observations {
            let rows = read(path)?;
            let epoch = rows.back().and_then(|r| r.rf_epoch);
            for row in rows {
                if row.kind != "digital"
                    || row.mode != mode.to_string()
                    || row.dial_hz != i64::try_from(dial)?
                    || row.rf_epoch != epoch
                    || row.provenance != "live"
                    || row.low_confidence != Some(false)
                {
                    continue;
                }
                let utc = OffsetDateTime::parse(&row.utc, &Rfc3339)?;
                let parsed = parse_message(&row.message);
                periods.observe(mode, utc, parsed.as_ref().map(|p| p.sender.as_str()));
            }
        }
        let choice = self.cq_period.as_ref().map(|p| {
            if p == "even" {
                Parity::Even
            } else {
                Parity::Odd
            }
        });
        Ok(periods.select(message, choice, tie)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tdigi_core::transmit::{next_slot, text};
    use time::macros::datetime;

    #[test]
    fn jsonl_reply_uses_only_current_live_sender_and_dial() {
        let mut file = tempfile::NamedTempFile::new().unwrap();
        let mut selection = Selection {
            observations: Some(file.path().to_owned()),
            ..Default::default()
        };
        let msg = StandardMessage::parse("K1ABC K0EDL OJ11").unwrap();
        let dial = 14_080_000;
        let start = datetime!(2027-01-01 00:00 UTC);
        let select =
            |options: &Selection| options.select(Mode::Ft4, dial, &msg, TransmitParity::Odd);
        for (utc, mode, hz, source, weak, message) in [
            ("00", "FT4", dial, "live", false, "CQ K1ABC FN42"),
            ("07.5", "FT4", dial, "replay", false, "CQ K1ABC FN42"),
            ("07.5", "FT4", dial, "live", true, "CQ K1ABC FN42"),
            ("07.5", "FT4", dial + 500, "live", false, "CQ K1ABC FN42"),
            ("07.5", "FT8", dial, "live", false, "CQ K1ABC FN42"),
            ("07.5", "FT4", dial, "live", false, "K1ABC W9XYZ R-09"),
            ("07.5", "FT4", dial, "live", false, "K0EDL K1ABC -09"),
        ] {
            writeln!(
                file,
                "{}",
                serde_json::json!({"kind":"digital", "mode":mode, "dial_hz":hz,
                "utc":format!("2027-01-01T00:00:{utc}Z"), "message":message,
                "provenance":source, "low_confidence":weak, "rf_epoch":1})
            )
            .unwrap();
            let slot = next_slot(
                Mode::Ft4,
                select(&selection).unwrap(),
                start + time::Duration::seconds(1),
            )
            .unwrap();
            assert_eq!(
                (slot - start).whole_milliseconds(),
                if message == "K0EDL K1ABC -09" {
                    15_000
                } else {
                    7_500
                }
            );
        }
        selection.cq_period = Some("odd".into());
        assert_eq!(select(&selection).unwrap_err().to_string(), text::CQ_ONLY);
        selection.cq_period = None;
        writeln!(
            file,
            "{}",
            serde_json::json!({"kind":"digital", "mode":"FT4", "dial_hz":dial,
            "utc":"2027-01-01T00:00:15Z", "message":"CQ W9XYZ EN50",
            "provenance":"live", "low_confidence":false, "rf_epoch":2})
        )
        .unwrap();
        assert_eq!(
            select(&selection).unwrap_err().to_string(),
            text::NO_OBSERVATION
        );
    }
}
