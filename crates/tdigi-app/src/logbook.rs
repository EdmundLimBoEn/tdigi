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
            Ok(json!({"path":path}))
        }
        Request::Export => {
            let path = download_path(false)?;
            let substitutions = log.export(&path)?;
            Ok(json!({"path":path,"substitutions":substitutions}))
        }
    }
}

#[tauri::command]
pub async fn local_log(request: Request) -> Result<Value, String> {
    tauri::async_runtime::spawn_blocking(move || run(request).map_err(|e| e.to_string()))
        .await
        .map_err(|_| "QSO log unavailable.".to_string())?
}
