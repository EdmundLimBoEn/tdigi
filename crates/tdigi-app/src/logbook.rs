use serde::Deserialize;
use serde_json::{Value, json};
use tdigi_core::logbook::{Fields, Logbook, download_path};

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "lowercase")]
pub enum Request {
    List {
        query: String,
        offset: usize,
    },
    Import {
        input: String,
        check: bool,
    },
    Edit {
        id: i64,
        revision: i64,
        patch: Fields,
    },
    Delete {
        id: i64,
        revision: i64,
    },
    Export,
    Backup,
}

fn run(request: Request) -> tdigi_core::Result<Value> {
    let mut log = Logbook::open()?;
    match request {
        Request::List { query, offset } => Ok(json!(log.search(&query, offset, 51)?)),
        Request::Import { input, check } => Ok(json!(log.import(&input, check)?)),
        Request::Edit {
            id,
            revision,
            patch,
        } => {
            log.change(id, revision, Some(patch))?;
            Ok(Value::Null)
        }
        Request::Delete { id, revision } => {
            log.change(id, revision, None)?;
            Ok(Value::Null)
        }
        Request::Backup => {
            let path = download_path(true)?;
            log.backup(&path)?;
            Ok(json!({"path":path.to_string_lossy()}))
        }
        Request::Export => {
            let path = download_path(false)?;
            let substitutions = log.export(&path)?;
            Ok(json!({"path":path.to_string_lossy(),"substitutions":substitutions}))
        }
    }
}

#[tauri::command]
pub async fn local_log(request: Request) -> Result<Value, String> {
    tauri::async_runtime::spawn_blocking(move || run(request).map_err(|e| e.to_string()))
        .await
        .map_err(|_| "QSO log unavailable.".to_string())?
}

#[cfg(all(test, target_os = "linux"))]
#[test]
fn export_and_backup_report_non_utf8_downloads_after_writing_both_files() {
    use std::{ffi::OsString, os::unix::ffi::OsStringExt, process::Command};
    if std::env::var_os("TDIGI_TEST_LOG_DOWNLOADS").is_some() {
        let export = run(Request::Export).unwrap();
        let backup = run(Request::Backup).unwrap();
        assert!(export["path"].as_str().unwrap().ends_with(".adi"));
        assert!(backup["path"].as_str().unwrap().ends_with(".sqlite3"));
        return;
    }
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().join(OsString::from_vec(vec![b'x', 0xff]));
    std::fs::create_dir(&home).unwrap();
    let status = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "logbook::export_and_backup_report_non_utf8_downloads_after_writing_both_files",
        ])
        .env("TDIGI_TEST_LOG_DOWNLOADS", "1")
        .env("HOME", &home)
        .env("XDG_DATA_HOME", temp.path())
        .env("XDG_CONFIG_HOME", temp.path())
        .status()
        .unwrap();
    assert!(status.success());
    let paths = std::fs::read_dir(home.join("Downloads"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect::<Vec<_>>();
    assert_eq!(paths.len(), 2);
    assert!(
        paths
            .iter()
            .any(|p| std::fs::read(p).unwrap().starts_with(b"SQLite format 3"))
    );
    assert!(
        paths
            .iter()
            .any(|p| std::fs::read_to_string(p).is_ok_and(|s| s.to_lowercase().contains("<eoh>")))
    );
}
