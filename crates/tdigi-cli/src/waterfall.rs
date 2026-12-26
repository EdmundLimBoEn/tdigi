use super::FormatArg;
use clap::Args;
use std::{
    io::{self, BufWriter, Write},
    path::PathBuf,
};
use tdigi_core::{
    Cancel, Cancelled, Result,
    source::{FileFormat, FileSource, IqSource, SourceInfo},
    spectrum::{BINS, Spectrum},
};
use tempfile::NamedTempFile;
use time::OffsetDateTime;

#[derive(Args)]
pub(super) struct Waterfall {
    /// Local recording of interleaved I/Q pairs
    #[arg(long, value_name = "FILE")]
    iq: PathBuf,
    /// Little-endian sample format
    #[arg(long, value_enum)]
    format: FormatArg,
    /// IQ sample rate in Hz
    #[arg(long, value_name = "HZ")]
    rate: u32,
    /// Recorded RF center in Hz
    #[arg(long, value_name = "HZ")]
    center: i64,
    /// New binary PGM file in an existing directory
    #[arg(long, value_name = "FILE")]
    output: PathBuf,
}

fn image_height(samples: u64, stride: u64) -> Result<u64> {
    let remaining = samples
        .checked_sub(BINS as u64)
        .ok_or("waterfall needs at least 2048 IQ pairs")?;
    let height = 1 + remaining / stride;
    if height > i32::MAX as u64 {
        return Err("waterfall exceeds 2147483647 rows".into());
    }
    Ok(height)
}

impl Waterfall {
    pub(super) fn export(&self, cancel: &Cancel) -> Result<()> {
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
        let half = i64::from(self.rate / 2);
        // Supported rates are even, so bin_hz needs at most 10 fractional bits.
        if self.center <= half || self.center > (1_i64 << 43) - half {
            return Err("waterfall RF span must stay above 0 Hz and at or below 2^43 Hz".into());
        }
        let samples = source.sample_count();
        let mut spectrum = Spectrum::new(self.rate);
        let stride = spectrum.stride_samples() as u64;
        let height = image_height(samples, stride)?;
        match self.output.symlink_metadata() {
            Ok(_) => return Err("waterfall output already exists".into()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
        let parent = self
            .output
            .parent()
            .filter(|path| !path.as_os_str().is_empty())
            .unwrap_or_else(|| std::path::Path::new("."));
        let mut image = BufWriter::new(NamedTempFile::new_in(parent)?);
        writeln!(image, "P5\n{BINS} {height}\n255")?;
        let mut remaining = samples;
        let mut rows = 0;
        while let Some(block) = source.read_block(cancel)? {
            remaining = remaining
                .checked_sub(block.samples.len() as u64)
                .ok_or("IQ file length changed")?;
            const LIMIT: f32 = (1_u64 << 40) as f32;
            if block
                .samples
                .iter()
                .any(|s| s.re.abs() > LIMIT || s.im.abs() > LIMIT)
            {
                return Err("IQ component magnitude exceeds 2^40".into());
            }
            let mut result = Ok(());
            spectrum.push(&block.samples, |row| {
                if result.is_ok() {
                    result = image.write_all(&row);
                    rows += 1;
                }
            });
            result?;
        }
        if cancel.is_cancelled() {
            return Err(Cancelled.into());
        }
        if remaining != 0 {
            return Err("IQ file length changed".into());
        }
        if rows != height {
            return Err("unexpected waterfall row count".into());
        }
        let temp = image.into_inner()?;
        temp.as_file().sync_all()?;
        source.check_length()?;
        if cancel.is_cancelled() {
            return Err(Cancelled.into());
        }
        temp.persist_noclobber(&self.output)?;
        let _ = writeln!(
            io::stderr(),
            "waterfall: {BINS}x{rows} center_hz={} rate_hz={} stride_samples={stride}",
            self.center,
            self.rate
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn last_allowed_height_is_exact() {
        let max = i32::MAX as u64;
        let first_too_long = max * 400_000 + 2048;
        assert_eq!(image_height(first_too_long - 1, 400_000).unwrap(), max);
        assert!(image_height(first_too_long, 400_000).is_err());
    }

    #[test]
    fn cancellation_discards_the_temporary_image() {
        let dir = tempfile::tempdir().unwrap();
        let args = Waterfall {
            iq: dir.path().join("recording"),
            format: FormatArg::S16le,
            rate: 12000,
            center: 14050000,
            output: dir.path().join("image.pgm"),
        };
        fs::write(&args.iq, [0; 8192]).unwrap();
        let cancel = Cancel::new();
        cancel.cancel();
        assert!(args.export(&cancel).unwrap_err().is::<Cancelled>());
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }
}
