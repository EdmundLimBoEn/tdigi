use std::io::{self, Write};
use tdigi_core::{
    source::SourceInfo,
    spectrum::{BINS, bin_hz},
};

pub struct SpectrumSummary(Vec<Receiver>);

#[derive(Clone, Default)]
struct Receiver {
    rows: u64,
    peak: Option<Peak>,
}

#[derive(Clone, Copy)]
struct Peak {
    bin: usize,
    level: u8,
    center: i64,
    rate: u32,
}

impl SpectrumSummary {
    pub fn new(enabled: bool, receivers: usize) -> Self {
        Self(if enabled {
            vec![Receiver::default(); receivers]
        } else {
            Vec::new()
        })
    }

    pub fn observe(&mut self, id: usize, info: SourceInfo, bins: Option<&[u8; BINS]>) {
        let (Some(receiver), Some(bins)) = (self.0.get_mut(id), bins) else {
            return;
        };
        receiver.rows += 1;
        // max_by_key takes the last tie. Reverse to keep the lowest bin of the first winning row.
        if let Some((bin, &level)) = bins.iter().enumerate().rev().max_by_key(|&(_, v)| v)
            && receiver.peak.is_none_or(|peak| level > peak.level)
        {
            receiver.peak = Some(Peak {
                bin,
                level,
                center: info.rf_center_hz,
                rate: info.rate_hz,
            });
        }
    }

    pub fn report(&self, console: &crate::Console) {
        if !self.0.is_empty() {
            console.final_lines(|out| {
                let _ = self.write_to(out);
            });
        }
    }

    fn write_to(&self, mut out: impl Write) -> io::Result<()> {
        for (id, receiver) in self.0.iter().enumerate() {
            write!(out, "spectrum: receiver={} rows={} ", id + 1, receiver.rows)?;
            let Some(Peak {
                bin,
                level,
                center,
                rate,
            }) = receiver.peak
            else {
                writeln!(out, "(no complete IQ rows)")?;
                continue;
            };
            if level == 0 {
                write!(out, "level=0 (all bins at the display floor)")?;
            } else {
                write!(
                    out,
                    "bin={bin} level={level} rf_hz={}",
                    bin_hz(center, rate, bin)
                )?;
            }
            writeln!(out, " center_hz={center} rate_hz={rate}")?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn receivers_keep_the_first_strongest_row_across_gaps_and_rate_changes() {
        let first = SourceInfo {
            rf_center_hz: 14_074_000,
            rate_hz: 24_000,
            start_utc: time::OffsetDateTime::UNIX_EPOCH,
        };
        let second = SourceInfo {
            rf_center_hz: 7_074_000,
            rate_hz: 12_000,
            ..first
        };
        let mut summary = SpectrumSummary::new(true, 3);
        let mut bins = [0; BINS];
        bins[1025] = 200;
        bins[1026] = 200;
        summary.observe(1, first, Some(&bins));
        summary.observe(0, first, Some(&bins));
        summary.observe(1, second, None);
        bins[768] = 200;
        summary.observe(1, second, Some(&bins));
        bins[768] = 201;
        summary.observe(0, second, Some(&bins));

        let mut out = Vec::new();
        summary.write_to(&mut out).unwrap();
        assert_eq!(
            String::from_utf8(out).unwrap(),
            "spectrum: receiver=1 rows=2 bin=768 level=201 rf_hz=7072500 center_hz=7074000 rate_hz=12000\n\
             spectrum: receiver=2 rows=2 bin=1025 level=200 rf_hz=14074011.71875 center_hz=14074000 rate_hz=24000\n\
             spectrum: receiver=3 rows=0 (no complete IQ rows)\n"
        );
    }
}
