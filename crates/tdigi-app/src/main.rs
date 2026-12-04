#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod controller;
mod discovery;

use clap::Parser;
use controller::{CommandError, Controller, Snapshot};
use serde::{Deserialize, Serialize};
use std::{
    path::PathBuf,
    sync::Mutex,
    thread,
    time::{Duration, Instant},
};
use tauri::{AppHandle, Emitter, Manager, State, WindowEvent};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

#[derive(Parser)]
#[command(version, about = "TDIGI — receive-only FT8 desktop")]
struct Args {
    #[arg(long)]
    replay: Option<PathBuf>,
    #[arg(long, hide = true)]
    smoke_report: Option<PathBuf>,
    #[arg(long, hide = true, requires_all = ["smoke_report", "replay"])]
    smoke_close_ready: Option<PathBuf>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Heartbeat {
    sequence: u64,
    utc: String,
    phase: controller::Phase,
}

struct Smoke {
    report: Mutex<Option<PathBuf>>,
    replay: bool,
    close_ready: Option<PathBuf>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Observation {
    heartbeats: Vec<u64>,
    phase: String,
    banner: String,
    error: Option<String>,
}

#[tauri::command]
fn get_state(controller: State<'_, Controller>) -> Snapshot {
    controller.snapshot()
}

fn resource_dir(app: &AppHandle) -> Result<PathBuf, CommandError> {
    app.path()
        .resource_dir()
        .map_err(|e| CommandError::new("Resource", e, None))
}

#[tauri::command]
fn view_ready(app: AppHandle, controller: State<'_, Controller>) -> Result<Snapshot, CommandError> {
    if let Some(path) = controller.take_replay() {
        return controller.start(path, None, resource_dir(&app)?, true);
    }
    Ok(controller.snapshot())
}

#[tauri::command]
fn start(
    app: AppHandle,
    controller: State<'_, Controller>,
    config_path: PathBuf,
    fallback: Option<PathBuf>,
) -> Result<Snapshot, CommandError> {
    controller.start(config_path, fallback, resource_dir(&app)?, false)
}

#[tauri::command]
fn stop(controller: State<'_, Controller>, session_id: u64) -> Snapshot {
    controller.stop(session_id)
}

#[tauri::command]
fn smoke_enabled(smoke: State<'_, Smoke>) -> (bool, bool, bool) {
    (
        smoke.report.lock().unwrap().is_some(),
        smoke.replay,
        smoke.close_ready.is_some(),
    )
}

#[tauri::command]
fn smoke_observed(
    app: AppHandle,
    controller: State<'_, Controller>,
    smoke: State<'_, Smoke>,
    observation: Observation,
) -> Result<bool, CommandError> {
    let mut path = smoke.report.lock().unwrap();
    let report = path
        .as_ref()
        .ok_or_else(|| CommandError::new("Disabled", "Smoke mode not enabled", None))?;
    let snapshot = controller.snapshot();
    let close_active = smoke.close_ready.is_some();
    if let Some(ready) = &smoke.close_ready
        && (snapshot.phase != controller::Phase::Running || !ready.is_file())
    {
        return Ok(false);
    }
    if observation.heartbeats.len() != 2
        || observation.heartbeats[0] >= observation.heartbeats[1]
        || observation.banner.len() > 100
        || observation.phase.len() > 20
        || observation
            .error
            .as_ref()
            .is_some_and(|message| message.len() > 8192)
        || (smoke.replay && !close_active && (snapshot.phase.active() || snapshot.session_id == 0))
    {
        return Err(CommandError::new(
            "Observation",
            "Incomplete webview observation",
            None,
        ));
    }
    let data = serde_json::json!({
        "heartbeats": observation.heartbeats,
        "phase": observation.phase,
        "banner": observation.banner,
        "error": observation.error,
        "records": snapshot.records,
        "state": snapshot,
    });
    let tmp = report.with_extension("partial");
    std::fs::write(
        &tmp,
        serde_json::to_vec(&data).expect("serializable report"),
    )
    .and_then(|_| std::fs::rename(&tmp, report))
    .map_err(|e| CommandError::new("Report", e, None))?;
    *path = None;
    drop(path);
    if close_active {
        app.get_webview_window("main")
            .ok_or_else(|| CommandError::new("Window", "Main window missing", None))?
            .close()
            .map_err(|e| CommandError::new("Window", e, None))?;
    } else {
        controller.close();
        app.exit(0);
    }
    Ok(true)
}

fn publish(app: AppHandle, controller: Controller) {
    thread::spawn(move || {
        let mut last_state = None;
        let mut heartbeat_sequence = 0;
        let mut next_heartbeat = Instant::now();
        loop {
            let snapshot = controller.snapshot();
            if last_state != Some(snapshot.sequence) {
                let previous = last_state.unwrap_or(0);
                for record in &snapshot.records {
                    if record.sequence > previous {
                        let _ = app.emit_to("main", "tdigi-decode", record);
                    }
                }
                if let Some(error) = &snapshot.last_error {
                    let _ = app.emit_to(
                        "main",
                        "tdigi-error",
                        serde_json::json!({
                            "sessionId": snapshot.session_id,
                            "sequence": snapshot.sequence,
                            "stage": error.stage(),
                            "code": error.code,
                            "message": error.message,
                            "field": error.field,
                            "recoverable": true,
                        }),
                    );
                }
                let _ = app.emit_to("main", "tdigi-status", &snapshot);
                last_state = Some(snapshot.sequence);
            }
            if Instant::now() >= next_heartbeat {
                heartbeat_sequence += 1;
                let heartbeat = Heartbeat {
                    sequence: heartbeat_sequence,
                    utc: OffsetDateTime::now_utc()
                        .format(&Rfc3339)
                        .expect("UTC timestamp"),
                    phase: snapshot.phase,
                };
                let _ = app.emit_to("main", "tdigi-heartbeat", &heartbeat);
                next_heartbeat += Duration::from_secs(1);
            }
            thread::sleep(Duration::from_millis(100));
        }
    });
}

fn main() {
    let args = Args::parse();
    let smoke = Smoke {
        replay: args.replay.is_some(),
        report: Mutex::new(args.smoke_report),
        close_ready: args.smoke_close_ready,
    };
    tauri::Builder::default()
        .manage(Controller::new(args.replay))
        .manage(smoke)
        .setup(|app| {
            publish(
                app.handle().clone(),
                app.state::<Controller>().inner().clone(),
            );
            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let app = window.app_handle().clone();
                let controller = app.state::<Controller>().inner().clone();
                controller.close();
                thread::spawn(move || {
                    while controller.snapshot().phase.active() {
                        thread::sleep(Duration::from_millis(50));
                    }
                    app.exit(0);
                });
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_state,
            view_ready,
            start,
            stop,
            smoke_enabled,
            smoke_observed
        ])
        .run(tauri::generate_context!())
        .expect("TDIGI desktop runtime");
}
