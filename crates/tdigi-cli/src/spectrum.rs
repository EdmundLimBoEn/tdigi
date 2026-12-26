use super::FormatArg;
use clap::Args;
use std::{
    io::{self, Write},
    path::PathBuf,
};
use tdigi_core::{
    Cancel, Result,
    source::{FileFormat, FileSource, IqSource, SourceInfo},
    spectrum::{ScopeView, SpectrumMapping, ZoomSpectrum},
};
use time::OffsetDateTime;

// The finest supported FFT grid can use 18 fractional bits. Reserve those
// bits in the f64 mapping, including at the upper band edge.
const MAX_RF_HZ: i64 = 1 << 35;
// Even finite float components can overflow the FFT power calculation.
const MAX_IQ: f32 = (1_u64 << 40) as f32;
const LENGTH_CHANGED: &str = "IQ recording length changed during spectrum analysis";

#[derive(Args)]
pub struct Options {
    /// Raw interleaved IQ recording
    #[arg(long, value_name = "FILE")]
    iq: PathBuf,
    #[arg(long, value_enum)]
    format: FormatArg,
    /// IQ sample rate
    #[arg(long, value_name = "HZ")]
    rate: u32,
    /// Recorded RF center frequency
    #[arg(long, value_name = "HZ")]
    center: i64,
    /// Absolute RF center of the view
    #[arg(long, value_name = "HZ")]
    view_center: i64,
    /// View width from 1000 Hz through the IQ sample rate
    #[arg(long, value_name = "HZ")]
    span: u32,
}

impl Options {
    fn view(&self) -> Result<ScopeView> {
        if self.center > MAX_RF_HZ - i64::from(self.rate / 2) {
            return Err("recorded RF band exceeds the spectrum precision limit".into());
        }
        let view = ScopeView {
            center_hz: self.view_center as f64,
            span_hz: f64::from(self.span),
            revision: 0,
        };
        if view.center_hz <= view.span_hz / 2.0 {
            return Err("spectrum view must stay above 0 Hz".into());
        }
        if view != view.clamped(self.center, self.rate) {
            return Err("spectrum view must fit the recording and span at least 1000 Hz".into());
        }
        Ok(view)
    }

    pub fn run(&self) -> Result<()> {
        // This command has no child processes or output files to clean up.
        // Keep the OS interrupt handler so Ctrl-C also works on a full pipe.
        let cancel = Cancel::new();
        let format = match self.format {
            FormatArg::Cf32le => FileFormat::Cf32le,
            FormatArg::S16le => FileFormat::S16le,
        };
        let info = SourceInfo {
            rate_hz: self.rate,
            rf_center_hz: self.center,
            start_utc: OffsetDateTime::UNIX_EPOCH,
        };
        let mut source = FileSource::open(&self.iq, format, info)?;
        let mut remaining = source.sample_count();
        let mut zoom = ZoomSpectrum::new(self.center, self.rate, self.view()?);
        let mut peaks = Vec::new();
        let mut rows = 0_u64;
        while let Some(block) = source.read_block(&cancel)? {
            remaining = remaining
                .checked_sub(block.samples.len() as u64)
                .ok_or(LENGTH_CHANGED)?;
            if format == FileFormat::Cf32le
                && block
                    .samples
                    .iter()
                    .any(|z| z.re.abs() > MAX_IQ || z.im.abs() > MAX_IQ)
            {
                return Err("IQ sample is out of range".into());
            }
            zoom.push(&block.samples, |row| {
                if rows == 0 {
                    peaks = row;
                } else {
                    for (peak, level) in peaks.iter_mut().zip(row) {
                        *peak = (*peak).max(level);
                    }
                }
                rows += 1;
            });
        }
        if remaining != 0 {
            return Err(LENGTH_CHANGED.into());
        }
        if rows == 0 {
            return Err("spectrum: rows=0 (no complete IQ rows)".into());
        }

        let csv = spectrum_csv(zoom.mapping(), &peaks)?;
        writeln!(io::stderr().lock(), "spectrum: rows={rows}")?;
        let mut out = io::stdout().lock();
        out.write_all(&csv)?;
        out.flush()?;
        Ok(())
    }
}

fn spectrum_csv(mapping: SpectrumMapping, peaks: &[u8]) -> Result<Vec<u8>> {
    let mut csv = b"frequency_hz,level\n".to_vec();
    let visible = mapping.view_low_hz..mapping.view_high_hz;
    for (index, level) in peaks.iter().enumerate() {
        let hz = mapping.first_bin_hz + index as f64 * mapping.bin_hz;
        if visible.contains(&hz) {
            writeln!(csv, "{hz},{level}")?;
        }
    }
    Ok(csv)
}
