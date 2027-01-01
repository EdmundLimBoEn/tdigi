use super::{CommandError, Controller, Status, no_selection, settings_error};
use std::{
    fs,
    path::{Path, PathBuf},
};
use tdigi_core::{
    config::Slice,
    decoder::Mode,
    sstv::{self, Scan},
};
use time::format_description::well_known::Rfc3339;

#[derive(Default)]
pub(super) struct Preview {
    id: u64,
    pixels: Vec<u8>,
    scan: Option<Scan>,
    saved: Option<String>,
    error: Option<String>,
}

impl Controller {
    pub(super) fn receive_sstv(&self, mut scan: Scan) {
        // Encode and persist off the capture thread and outside the controller lock.
        let saved = scan
            .complete
            .as_ref()
            .map(|_| sstv::directory().and_then(|dir| sstv::save(&scan, &dir)));
        let mut inner = self.0.lock().unwrap();
        let view = &mut inner.sstv;
        if view.scan.as_ref().is_none_or(|old| {
            old.start != scan.start
                || old.slice != scan.slice
                || old.dial_hz != scan.dial_hz
                || old.format != scan.format
        }) {
            view.id += 1;
            view.pixels.clear();
            view.saved = None;
            view.error = None;
        }
        if let Some(rgb) = scan.complete.take() {
            view.pixels = rgb;
            if let Some(result) = saved {
                match result {
                    Ok(path) => {
                        view.saved = path.file_name().map(|n| n.to_string_lossy().into_owned())
                    }
                    Err(e) => view.error = Some(e.to_string()),
                }
            }
        } else {
            let start = scan.first_row * scan.format.dimensions().0 * 3;
            view.pixels.resize(start, 0);
            view.pixels.append(&mut scan.rows);
        }
        view.scan = Some(scan);
    }
}

#[tauri::command]
pub fn configure_sstv(
    controller: tauri::State<'_, Controller>,
    expected_revision: u64,
    dial_hz: Option<i64>,
    decoder: String,
    solo: bool,
) -> Result<Status, CommandError> {
    let mut inner = controller.0.lock().unwrap();
    inner.idle(Some(expected_revision))?;
    let mut plan = inner.applied.clone().ok_or_else(no_selection)?;
    let (rate, center) = plan.config.source.rate_and_center();
    let existing = plan
        .config
        .slices
        .iter()
        .find(|s| s.mode == Mode::Sstv)
        .cloned();
    if let Some(dial) = dial_hz {
        if !sstv::PRESETS.contains(&dial)
            && !existing
                .as_ref()
                .is_some_and(|s| center + s.offset_hz == dial)
        {
            return Err(settings_error("Select an SSTV frequency."));
        }
        let mut offset = dial - center;
        if solo {
            if plan.config.source.is_live() {
                plan.config.source = plan.source_at(rate, dial, 0, None)?;
                offset = 0;
            }
            plan.config.slices.clear();
            plan.config.inactive_slices.clear();
        }
        let slice = Slice {
            name: existing.map_or_else(|| "sstv".into(), |s| s.name),
            mode: Mode::Sstv,
            offset_hz: offset,
            decoder,
        };
        if let Some(old) = plan.config.slices.iter_mut().find(|s| s.mode == Mode::Sstv) {
            *old = slice;
        } else {
            plan.config.slices.push(slice);
        }
    } else {
        plan.config.slices.retain(|s| s.mode != Mode::Sstv);
    }
    plan.validate()?;
    inner.apply(plan);
    Ok(inner.state.status.clone())
}

#[derive(serde::Serialize)]
pub struct Strip {
    id: u64,
    width: usize,
    height: usize,
    row: usize,
    count: usize,
    dial: i64,
    mode: &'static str,
    utc: String,
    snr: i32,
    saved: Option<String>,
    error: Option<String>,
    rgb: Vec<u8>,
}

#[tauri::command]
pub fn sstv_preview(
    controller: tauri::State<'_, Controller>,
    id: u64,
    row: usize,
) -> Result<Option<Strip>, String> {
    let inner = controller.0.lock().unwrap();
    let view = &inner.sstv;
    let Some(scan) = &view.scan else {
        return Ok(None);
    };
    let (width, height) = scan.format.dimensions();
    let count = view.pixels.len() / (width * 3);
    if view.id == id && row == count {
        return Ok(None);
    }
    let first = if view.id == id && row < count && count < height {
        row
    } else {
        0
    };
    let stamp = scan.start.format(&Rfc3339).map_err(|e| e.to_string())?;
    Ok(Some(Strip {
        id: view.id,
        width,
        height,
        row: first,
        count,
        dial: scan.dial_hz,
        mode: scan.format.label(),
        utc: stamp,
        snr: scan.snr_db,
        saved: view.saved.clone(),
        error: view.error.clone(),
        rgb: view.pixels[first * width * 3..].to_vec(),
    }))
}

fn image_name(name: &str) -> bool {
    let Some(stem) = name
        .strip_prefix("SSTV_")
        .and_then(|v| v.strip_suffix(".png"))
    else {
        return false;
    };
    let mut fields = stem.split('_');
    let (Some(time), Some(hz), Some(mode), Some(serial), None) = (
        fields.next(),
        fields.next(),
        fields.next(),
        fields.next(),
        fields.next(),
    ) else {
        return false;
    };
    (20..=30).contains(&time.len())
        && time.ends_with('Z')
        && time
            .bytes()
            .all(|b| b.is_ascii_digit() || b"-TZ.".contains(&b))
        && hz.parse::<u64>().is_ok()
        && sstv::Format::parse(mode).is_some()
        && serial.len() == 4
        && serial.bytes().all(|b| b.is_ascii_digit())
}

fn picture(root: &Path, name: &str) -> Result<PathBuf, String> {
    let path = root.join(name);
    if !image_name(name)
        || !path
            .symlink_metadata()
            .is_ok_and(|m| m.is_file() && m.len() < 2_000_000)
    {
        return Err("SSTV picture unavailable".into());
    }
    Ok(path)
}

#[tauri::command]
pub fn sstv_gallery() -> Result<Vec<String>, String> {
    let dir = sstv::directory().map_err(|e| e.to_string())?;
    let entries = match fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e.to_string()),
    };
    let mut files: Vec<_> = entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            picture(&dir, &name).ok().map(|_| name)
        })
        .collect();
    files.sort_unstable_by(|a, b| b.cmp(a));
    Ok(files)
}

#[tauri::command]
pub fn sstv_open(name: String) -> Result<tauri::ipc::Response, String> {
    let dir = sstv::directory().map_err(|e| e.to_string())?;
    let path = picture(&dir, &name)?;
    let bytes = tdigi_core::regular_file::read(&path).map_err(|e| e.to_string())?;
    Ok(tauri::ipc::Response::new(bytes))
}

#[tauri::command]
pub fn sstv_delete(name: String) -> Result<(), String> {
    let dir = sstv::directory().map_err(|e| e.to_string())?;
    fs::remove_file(picture(&dir, &name)?).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn gallery_accepts_only_local_pictures() {
        let dir = tempfile::tempdir().unwrap();
        let name = "SSTV_2026-01-02T05-00-00.345Z_14230000_Robot36_0000.png";
        let file = dir.path().join(name);
        fs::write(&file, b"image").unwrap();
        assert_eq!(picture(dir.path(), name).unwrap(), file);
        for bad in [
            "../SSTV_1.png",
            "SSTV_../file.png",
            "other.png",
            "SSTV_1.txt",
            "SSTV_1\\file.png",
        ] {
            assert!(!image_name(bad));
        }
        #[cfg(unix)]
        {
            let link = name.replace("0000.png", "0001.png");
            std::os::unix::fs::symlink(file, dir.path().join(&link)).unwrap();
            assert!(picture(dir.path(), &link).is_err());
        }
    }
}
