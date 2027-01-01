use super::Scan;
use crate::Result;
use std::{
    fs,
    path::{Path, PathBuf},
};
use time::{UtcOffset, format_description::well_known::Rfc3339};

pub fn directory() -> Result<PathBuf> {
    Ok(crate::recording::default_root()?.join("SSTV"))
}

pub fn save(scan: &Scan, dir: &Path) -> Result<PathBuf> {
    let pixels = scan.complete.as_ref().ok_or("Incomplete SSTV image")?;
    let (w, h) = scan.format.dimensions();
    let stamp = scan.start.to_offset(UtcOffset::UTC).format(&Rfc3339)?;
    fs::create_dir_all(dir)?;
    let mut file = tempfile::NamedTempFile::new_in(dir)?;
    {
        let mut encoder = png::Encoder::new(&mut file, w as u32, h as u32);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        for (key, value) in [
            ("UTC", stamp.clone()),
            ("FrequencyHz", scan.dial_hz.to_string()),
            ("Mode", scan.format.label().into()),
            ("SNRdB", scan.snr_db.to_string()),
        ] {
            encoder.add_text_chunk(key.into(), value)?;
        }
        let mut writer = encoder.write_header()?;
        writer.write_image_data(pixels)?;
        writer.finish()?;
    }
    let stem = format!(
        "SSTV_{}_{}_{}",
        stamp.replace(':', "-"),
        scan.dial_hz,
        scan.format.label().replace(' ', "")
    );
    for i in 0..10000 {
        let path = dir.join(format!("{stem}_{i:04}.png"));
        match file.persist_noclobber(&path) {
            Ok(_) => return Ok(path),
            Err(e) if e.error.kind() == std::io::ErrorKind::AlreadyExists => file = e.file,
            Err(e) => return Err(e.into()),
        }
    }
    Err("Too many SSTV copies".into())
}
