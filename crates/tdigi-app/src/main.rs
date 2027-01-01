#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(feature = "audio-output")]
mod audio;
mod awards;
mod controller;
mod discovery;
mod grind;
mod picker;
#[cfg(any(test, target_os = "linux"))]
mod pinch;
mod qrz_state;
mod spots;
#[cfg(all(test, unix))]
#[path = "../../test-support/script.rs"]
mod test_script;
#[cfg(feature = "audio-output")]
pub mod transmit_audio;
#[cfg(feature = "audio-output")]
pub mod transmit_session;

use clap::Parser;
use controller::{CommandError, Controller, Snapshot, Status};
use serde::{Deserialize, Serialize};
use std::{
    path::PathBuf,
    sync::Mutex,
    thread,
    time::{Duration, Instant},
};
use tauri::{AppHandle, Emitter, Manager, State, WindowEvent};
use tdigi_core::qrz;
use tdigi_core::wsjt_udp::broadcast as wsjtx_udp;
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

const QRZ_UNAVAILABLE: &str = "QRZ unavailable. Try again later.";

fn supervised_options(input: &str) -> Result<tdigi_core::grind::Options, String> {
    let options: tdigi_core::grind::Options =
        serde_json::from_str(input).map_err(|_| "Invalid Grind options.".to_string())?;
    options.validate(false).map_err(|e| e.to_string())?;
    Ok(options)
}

#[derive(Parser)]
#[command(version, about)]
struct Args {
    #[arg(long, hide = true, value_parser = supervised_options)]
    grind_panel: Option<tdigi_core::grind::Options>,
    #[arg(long)]
    replay: Option<PathBuf>,
    /// Print which SoapySDR library, plugins and receivers this app can see, then exit.
    #[arg(long, hide = true)]
    soapy_diagnostics: bool,
    #[arg(long, hide = true)]
    smoke_report: Option<PathBuf>,
    #[arg(long, hide = true, requires = "smoke_report")]
    smoke_compact: bool,
    #[arg(long, hide = true, requires_all = ["smoke_report", "replay"])]
    smoke_close_ready: Option<PathBuf>,
    #[arg(long, hide = true, requires_all = ["smoke_report", "replay"], conflicts_with = "smoke_close_ready")]
    smoke_capture_ready: Option<PathBuf>,
    #[arg(
        long,
        hide = true,
        requires = "smoke_report",
        conflicts_with = "replay"
    )]
    smoke_perf_endpoint: Option<String>,
    #[arg(long, hide = true, default_value_t = 5)]
    smoke_perf_seconds: u32,
    #[arg(long, hide = true, default_value_t = 240_000)]
    smoke_perf_rate: u32,
    #[arg(long, hide = true, requires = "smoke_report", conflicts_with_all = ["replay", "smoke_perf_endpoint", "smoke_band_dir", "smoke_settings_dir"])]
    smoke_kiwi_port: Option<u16>,
    #[arg(long, hide = true, requires = "smoke_perf_endpoint")]
    smoke_listen_dir: Option<PathBuf>,
    #[arg(long, hide = true, requires = "smoke_report", conflicts_with_all = ["replay", "smoke_perf_endpoint"])]
    smoke_band_dir: Option<PathBuf>,
    #[arg(long, hide = true)]
    smoke_settings_dir: Option<PathBuf>,
    #[arg(long, hide = true, requires = "smoke_settings_dir")]
    smoke_settings_endpoint: Option<std::net::SocketAddr>,
    #[arg(long, hide = true, requires = "smoke_settings_dir")]
    smoke_settings_source: Option<std::net::SocketAddr>,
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
    capture_ready: Option<PathBuf>,
    perf_endpoint: Option<String>,
    perf_seconds: u32,
    perf_rate: u32,
    kiwi_port: Option<u16>,
    listen_dir: Option<PathBuf>,
    band_dir: Option<PathBuf>,
    settings_dir: Option<PathBuf>,
    settings_source: Option<String>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Observation {
    heartbeats: Vec<u64>,
    phase: String,
    banner: String,
    error: Option<String>,
    rows: Vec<ObservedRow>,
    spectrum: ObservedSpectrum,
    flat_spectrum: Option<ObservedSpectrum>,
    regression: Option<ReplayRegression>,
    height_resize: Option<HeightResize>,
    performance: Option<Performance>,
    layout: serde_json::Value,
    compact_numeric: Option<serde_json::Value>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct ObservedRow {
    session_id: u64,
    cells: [String; 8],
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct ObservedSpectrum {
    sequence: Option<u64>,
    rows: u64,
    width: u32,
    height: u32,
    nonempty: bool,
    pixel_width: u32,
    pixel_height: u32,
    pixels: Vec<u8>,
    row_samples: Vec<Vec<u8>>,
    history_samples: Vec<Vec<u8>>,
    painted_rows: u32,
    delivered: u64,
    drawn: u64,
    axis: String,
    dial: String,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct HeightResize {
    shorter: ObservedSpectrum,
    restored: ObservedSpectrum,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct ReplayRegression {
    before: ObservedSpectrum,
    resized: ObservedSpectrum,
    after: ObservedSpectrum,
    tab_forward: bool,
    tab_backward: bool,
    hidden_tune_rejected: bool,
    status: String,
    source: String,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Performance {
    seconds: f64,
    produced: u64,
    delivered: u64,
    drawn: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    events: Option<serde_json::Value>,
}

#[tauri::command]
fn get_state(controller: State<'_, Controller>) -> Snapshot {
    controller.snapshot()
}

#[tauri::command]
fn tx_status(_app: AppHandle) -> serde_json::Value {
    #[cfg(feature = "audio-output")]
    if let Some(tx) = _app.try_state::<transmit_session::TxSession>() {
        return serde_json::to_value(tx.status()).expect("transmit status is serializable");
    }
    serde_json::json!({"active": false, "hotkeyReady": false, "watchdogArmed": false, "state": tdigi_core::transmit::text::HOTKEY_UNAVAILABLE})
}

#[tauri::command]
fn tx_stop(app: AppHandle) -> Result<serde_json::Value, String> {
    #[cfg(feature = "audio-output")]
    if let Some(tx) = app.try_state::<transmit_session::TxSession>() {
        tx.stop().map_err(str::to_owned)?;
    }
    Ok(tx_status(app))
}

#[tauri::command]
fn tx_arm(
    app: AppHandle,
    controller: State<'_, Controller>,
    expected_revision: u64,
    expected_session_id: u64,
    expected_epoch: String,
    mode: tdigi_core::decoder::Mode,
    licensed: bool,
) -> Result<serde_json::Value, String> {
    #[cfg(feature = "audio-output")]
    if let Some(tx) = app.try_state::<transmit_session::TxSession>() {
        let (_configuration, epoch) = tx.request_guard(&expected_epoch)?;
        let context = controller
            .transmit_context(expected_revision, expected_session_id, mode)
            .map_err(|error| error.message)?;
        tx.arm(&context, licensed, epoch)
            .map_err(|error| error.to_string())?;
        return Ok(serde_json::to_value(tx.status()).expect("transmit status is serializable"));
    }
    let _ = (
        app,
        controller,
        expected_revision,
        expected_session_id,
        expected_epoch,
        mode,
        licensed,
    );
    Err(tdigi_core::transmit::text::HOTKEY_UNAVAILABLE.into())
}

#[tauri::command]
fn remember_calls(controller: State<'_, Controller>, message: String) {
    let calls = controller.callsigns();
    tauri::async_runtime::spawn_blocking(move || calls.remember_message(&message));
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
fn tx_send(
    app: AppHandle,
    controller: State<'_, Controller>,
    expected_revision: u64,
    expected_session_id: u64,
    expected_epoch: String,
    expected_dial_hz: Option<u64>,
    mode: tdigi_core::decoder::Mode,
    message: String,
) -> Result<serde_json::Value, String> {
    #[cfg(feature = "audio-output")]
    if let Some(tx) = app.try_state::<transmit_session::TxSession>() {
        let (_configuration, epoch) = tx.request_guard(&expected_epoch)?;
        let context = controller
            .transmit_context(expected_revision, expected_session_id, mode)
            .map_err(|error| error.message.into())
            .and_then(|context| {
                if matches!(
                    context.settings.transmit.ptt,
                    Some(
                        tdigi_core::settings::TransmitPtt::Ic705
                            | tdigi_core::settings::TransmitPtt::XieguG90 { .. }
                    )
                ) && expected_dial_hz != Some(context.target.dial_hz)
                {
                    return Err(tdigi_core::transmit::text::BAND_UNAVAILABLE.into());
                }
                Ok(context)
            });
        tx.queue(context, &message, epoch).map_err(|error| {
            let text = error.to_string();
            if tdigi_core::transmit::text::is_transmit_message(&text) {
                text
            } else {
                tdigi_core::transmit::text::FAILED.into()
            }
        })?;
        return Ok(serde_json::to_value(tx.status()).expect("transmit status is serializable"));
    }
    let _ = (
        app,
        controller,
        expected_revision,
        expected_session_id,
        expected_epoch,
        expected_dial_hz,
        mode,
        message,
    );
    Err(tdigi_core::transmit::text::HOTKEY_UNAVAILABLE.into())
}

#[cfg(feature = "audio-output")]
fn stop_transmit(tx: &transmit_session::TxSession) -> Result<(), CommandError> {
    let status = tx.status();
    if status.active || status.armed {
        tx.stop()
            .map_err(|message| CommandError::new("Transmit", message, None))?;
    }
    Ok(())
}

#[cfg(feature = "audio-output")]
fn stop_receiver(
    tx: &transmit_session::TxSession,
    controller: &Controller,
    session_id: u64,
) -> Result<Status, CommandError> {
    let _configuration = tx.configuration_guard();
    let current = controller.status();
    if current.session_id != session_id {
        return Ok(current);
    }
    // Attempt release first, but even an unconfirmed output must not keep
    // receiving or admitting new reports after the operator pressed Stop.
    let release = stop_transmit(tx);
    let status = controller.stop(session_id);
    release.map(|()| status)
}

#[cfg(feature = "audio-output")]
fn receiver_start_guard(
    tx: &transmit_session::TxSession,
) -> Result<std::sync::MutexGuard<'_, ()>, CommandError> {
    use tdigi_core::transmit::text;
    let guard = tx.configuration_guard();
    let status = tx.status();
    if status.active {
        let message = if status.release_unconfirmed {
            status.state
        } else {
            text::BUSY
        };
        return Err(CommandError::new("Transmit", message, None));
    }
    Ok(guard)
}

fn with_tx_quiesced<T>(
    app: &AppHandle,
    operation: impl FnOnce() -> Result<T, CommandError>,
) -> Result<T, CommandError> {
    #[cfg(feature = "audio-output")]
    if let Some(tx) = app.try_state::<transmit_session::TxSession>() {
        let _configuration = tx.configuration_guard();
        stop_transmit(&tx)?;
        return operation();
    }
    let _ = app;
    operation()
}

#[tauri::command]
async fn qrz_status(
    app: AppHandle,
    service: State<'_, qrz_state::QrzService>,
) -> Result<qrz_state::Status, &'static str> {
    let service = service.inner().clone();
    tauri::async_runtime::spawn_blocking(move || service.status(&app))
        .await
        .map_err(|_| QRZ_UNAVAILABLE)?
}

#[tauri::command]
async fn save_qrz_key(
    app: AppHandle,
    service: State<'_, qrz_state::QrzService>,
    key: String,
) -> Result<qrz_state::Status, &'static str> {
    let service = service.inner().clone();
    let key = zeroize::Zeroizing::new(key);
    tauri::async_runtime::spawn_blocking(move || service.save(&app, key))
        .await
        .map_err(|_| QRZ_UNAVAILABLE)?
}

#[tauri::command]
async fn delete_qrz_key(
    app: AppHandle,
    service: State<'_, qrz_state::QrzService>,
) -> Result<qrz_state::Status, &'static str> {
    let service = service.inner().clone();
    tauri::async_runtime::spawn_blocking(move || service.delete(&app))
        .await
        .map_err(|_| QRZ_UNAVAILABLE)?
}

#[tauri::command]
async fn sync_qrz(
    app: AppHandle,
    service: State<'_, qrz_state::QrzService>,
) -> Result<qrz_state::Status, &'static str> {
    let service = service.inner().clone();
    tauri::async_runtime::spawn_blocking(move || service.sync(&app))
        .await
        .map_err(|_| QRZ_UNAVAILABLE)?
}

fn resource_dir(app: &AppHandle) -> Result<PathBuf, CommandError> {
    app.path()
        .resource_dir()
        .map_err(|e| CommandError::new("Resource", e, None))
}

#[tauri::command]
async fn view_ready(
    app: AppHandle,
    controller: State<'_, Controller>,
) -> Result<Status, CommandError> {
    #[cfg(feature = "audio-output")]
    if let Some(tx) = app.try_state::<transmit_session::TxSession>()
        && tx.status().active
    {
        return Ok(controller.status());
    }
    if let Some(path) = controller.take_replay() {
        return controller.start(path, None, resource_dir(&app)?, true);
    }
    let controller = controller.inner().clone();
    let resource = resource_dir(&app)?;
    tauri::async_runtime::spawn_blocking(move || controller.auto_start(resource))
        .await
        .map_err(|e| CommandError::new("Worker", e, None))?
}

#[tauri::command]
fn start(
    app: AppHandle,
    controller: State<'_, Controller>,
    expected_revision: u64,
    fallback: Option<PathBuf>,
) -> Result<Status, CommandError> {
    #[cfg(feature = "audio-output")]
    let tx = app.try_state::<transmit_session::TxSession>();
    #[cfg(feature = "audio-output")]
    let _configuration = tx.as_deref().map(receiver_start_guard).transpose()?;
    controller.start_selected(expected_revision, fallback, resource_dir(&app)?)
}

#[tauri::command]
fn radio_manifests() -> Vec<&'static tdigi_core::radio::registry::Manifest> {
    tdigi_core::radio::registry::manifests()
        .filter(|manifest| manifest.visible)
        .collect()
}

#[tauri::command]
async fn list_sources(controller: State<'_, Controller>) -> Result<picker::Scan, CommandError> {
    let controller = controller.inner().clone();
    tauri::async_runtime::spawn_blocking(move || controller.list_sources())
        .await
        .map_err(|e| CommandError::new("Worker", e, None))?
}

#[tauri::command]
fn list_serial_ports() -> Vec<String> {
    tdigi_core::radio::serial::ports().unwrap_or_default()
}

#[tauri::command]
async fn detect_de19(
    inputs: Vec<(String, String)>,
    outputs: Vec<(String, String)>,
) -> Option<serde_json::Value> {
    #[cfg(feature = "audio-output")]
    {
        tauri::async_runtime::spawn_blocking(move || {
            tdigi_core::radio::g90::de19::detect(&inputs, &outputs)
                .map(|pair| serde_json::json!(pair))
        })
        .await
        .ok()
        .flatten()
    }
    #[cfg(not(feature = "audio-output"))]
    {
        let _ = (inputs, outputs);
        None
    }
}

#[tauri::command]
async fn list_audio_inputs() -> Result<Vec<(String, String)>, CommandError> {
    #[cfg(feature = "audio-output")]
    {
        tauri::async_runtime::spawn_blocking(picker::list_audio_inputs)
            .await
            .map_err(|e| CommandError::new("Worker", e, None))?
    }
    #[cfg(not(feature = "audio-output"))]
    Ok(Vec::new())
}

#[tauri::command]
async fn select_source(
    app: AppHandle,
    controller: State<'_, Controller>,
    expected_revision: u64,
    selection: picker::Selection,
) -> Result<Status, CommandError> {
    let controller = controller.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        // The reservation blocks transmit and receive starts while the picker
        // runs. Release the TX guard so window close can cancel a slow probe.
        let probe = with_tx_quiesced(&app, || controller.reserve_selection(expected_revision))?;
        probe.select(selection)
    })
    .await
    .map_err(|e| CommandError::new("Worker", e, None))?
}

#[tauri::command]
async fn tci_cat(
    app: AppHandle,
    controller: State<'_, Controller>,
    session_id: u64,
    frequency: Option<u64>,
    modulation: Option<String>,
) -> Result<(u64, String), CommandError> {
    let controller = controller.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        #[cfg(feature = "audio-output")]
        let tx = app.try_state::<transmit_session::TxSession>();
        #[cfg(feature = "audio-output")]
        let _guard = tx.as_deref().map(receiver_start_guard).transpose()?;
        #[cfg(feature = "audio-output")]
        if tx.as_ref().is_some_and(|session| session.status().armed) {
            return Err(CommandError::new(
                "Transmit",
                tdigi_core::transmit::text::BUSY,
                None,
            ));
        }
        #[cfg(not(feature = "audio-output"))]
        let _ = app;
        controller.tci_cat(session_id, frequency, modulation)
    })
    .await
    .map_err(|e| CommandError::new("Worker", e, None))?
}

#[tauri::command]
fn set_receiver(
    app: AppHandle,
    controller: State<'_, Controller>,
    expected_revision: u64,
    receiver: picker::Receiver,
    fallback: Option<PathBuf>,
) -> Result<Status, CommandError> {
    with_tx_quiesced(&app, || {
        controller.set_receiver_with_fallback(expected_revision, receiver, fallback)
    })
}

#[tauri::command]
async fn get_settings(
    controller: State<'_, Controller>,
) -> Result<controller::SettingsView, CommandError> {
    let controller = controller.inner().clone();
    tauri::async_runtime::spawn_blocking(move || controller.settings_view())
        .await
        .map_err(|e| CommandError::new("Worker", e, None))
}

#[tauri::command]
async fn apply_settings(
    app: AppHandle,
    controller: State<'_, Controller>,
    expected_revision: u64,
    settings: tdigi_core::settings::Settings,
) -> Result<controller::SettingsView, CommandError> {
    let controller = controller.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        with_tx_quiesced(&app, || {
            controller.apply_settings(expected_revision, settings)
        })?;
        Ok(controller.settings_view())
    })
    .await
    .map_err(|e| CommandError::new("Worker", e, None))?
}

#[tauri::command]
async fn revoke_reporting(
    controller: State<'_, Controller>,
) -> Result<controller::SettingsView, CommandError> {
    let controller = controller.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        controller.revoke_reporting()?;
        Ok(controller.settings_view())
    })
    .await
    .map_err(|e| CommandError::new("Worker", e, None))?
}

#[tauri::command]
async fn test_qrz_key(key: Option<String>) -> Result<String, String> {
    let key = key.map(zeroize::Zeroizing::new);
    tauri::async_runtime::spawn_blocking(move || qrz::test_key(key.as_ref().map(|k| k.as_str())))
        .await
        .map_err(|_| QRZ_UNAVAILABLE.to_owned())?
}

#[tauri::command]
async fn retry_qrz_upload(id: i64) -> Result<(), &'static str> {
    tauri::async_runtime::spawn_blocking(move || {
        let queue = qrz::Outbox::open().map_err(|_| QRZ_UNAVAILABLE)?;
        let mut client = qrz::Client::new().map_err(qrz::message)?;
        queue
            .send(&mut client, Some(id))
            .map(|_| ())
            .map_err(|_| QRZ_UNAVAILABLE)
    })
    .await
    .map_err(|_| QRZ_UNAVAILABLE)?
}

#[tauri::command]
async fn qrz_history(call: String) -> Result<Vec<qrz::Upload>, &'static str> {
    tauri::async_runtime::spawn_blocking(move || qrz::Outbox::open()?.list(Some(&call)))
        .await
        .map_err(|_| QRZ_UNAVAILABLE)?
        .map_err(|_| QRZ_UNAVAILABLE)
}

#[tauri::command]
async fn wsjtx_log_qso(
    controller: State<'_, Controller>,
    qso: tdigi_core::wsjt_udp::logged::LoggedQso,
    manual: Option<bool>,
) -> Result<(), CommandError> {
    let controller = controller.inner().clone();
    tauri::async_runtime::spawn_blocking(move || controller.log_qso(qso, manual.unwrap_or(false)))
        .await
        .map_err(|_| CommandError::new("Worker", QRZ_UNAVAILABLE, None))?
}

#[tauri::command]
async fn reload_settings(
    app: AppHandle,
    controller: State<'_, Controller>,
) -> Result<controller::SettingsView, CommandError> {
    let controller = controller.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        with_tx_quiesced(&app, || controller.reload_settings())?;
        Ok(controller.settings_view())
    })
    .await
    .map_err(|e| CommandError::new("Worker", e, None))?
}

#[tauri::command]
fn band_presets() -> &'static [tdigi_core::bands::BandPreset] {
    tdigi_core::bands::PRESETS
}

#[tauri::command]
fn select_band(
    app: AppHandle,
    controller: State<'_, Controller>,
    expected_revision: u64,
    meters: u16,
    focus: Option<tdigi_core::decoder::Mode>,
) -> Result<Status, CommandError> {
    with_tx_quiesced(&app, || {
        controller.select_band_mode(expected_revision, meters, focus)
    })
}

#[tauri::command]
fn set_listen(
    controller: State<'_, Controller>,
    request: controller::ListenRequest,
) -> Result<Status, CommandError> {
    controller.set_listen(request)
}

#[tauri::command]
fn tune_radio_scope(
    controller: State<'_, Controller>,
    session_id: u64,
    view_revision: u64,
    hz: u64,
) -> Result<Status, CommandError> {
    controller.tune_radio_scope(session_id, view_revision, hz)
}

#[tauri::command]
fn set_scope_view(
    controller: State<'_, Controller>,
    receiver_id: String,
    session_id: u64,
    base_view_revision: u64,
    rf_epoch: u64,
    center_hz: f64,
    span_hz: f64,
) -> Result<Status, CommandError> {
    controller.set_scope_view(
        &receiver_id,
        session_id,
        base_view_revision,
        rf_epoch,
        center_hz,
        span_hz,
    )
}

#[tauri::command]
fn stop(
    app: AppHandle,
    controller: State<'_, Controller>,
    session_id: u64,
) -> Result<Status, CommandError> {
    #[cfg(feature = "audio-output")]
    if let Some(tx) = app.try_state::<transmit_session::TxSession>() {
        return stop_receiver(&tx, &controller, session_id);
    }
    let _ = app;
    Ok(controller.stop(session_id))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SmokeOptions {
    smoke: bool,
    smoke_replay: bool,
    smoke_close_active: bool,
    perf_endpoint: Option<String>,
    perf_seconds: u32,
    perf_rate: u32,
    smoke_listen: bool,
    smoke_band: bool,
    smoke_settings: bool,
    settings_source: Option<String>,
    kiwi_port: Option<u16>,
}

#[tauri::command]
fn smoke_enabled(smoke: State<'_, Smoke>) -> SmokeOptions {
    SmokeOptions {
        smoke: smoke.report.lock().unwrap().is_some(),
        smoke_replay: smoke.replay,
        smoke_close_active: smoke.close_ready.is_some(),
        perf_endpoint: smoke.perf_endpoint.clone(),
        perf_seconds: smoke.perf_seconds,
        perf_rate: smoke.perf_rate,
        smoke_listen: smoke.listen_dir.is_some(),
        smoke_band: smoke.band_dir.is_some(),
        smoke_settings: smoke.settings_dir.is_some(),
        settings_source: smoke.settings_source.clone(),
        kiwi_port: smoke.kiwi_port,
    }
}

#[tauri::command]
fn smoke_listen_checkpoint(
    stage: String,
    observation: serde_json::Value,
    controller: State<'_, Controller>,
    smoke: State<'_, Smoke>,
) -> Result<bool, CommandError> {
    let dir = smoke
        .listen_dir
        .as_ref()
        .ok_or_else(|| CommandError::new("Disabled", "Smoke mode not enabled", None))?;
    if !matches!(stage.as_str(), "full" | "zoom" | "filter") {
        return Err(CommandError::new(
            "Observation",
            "Invalid smoke stage",
            None,
        ));
    }
    let path = dir.join(format!("listen-{stage}.json"));
    if !path.exists() {
        let snapshot = serde_json::to_value(controller.snapshot()).expect("serializable snapshot");
        // A monitor loss may reset PCM between a DOM paint and this invocation.
        // Persist only observations of the same applied VFO generation.
        if stage != "full" {
            let listen = &snapshot["listen"];
            if listen["phase"] != "listening"
                || observation["appliedPhase"] != "listening"
                || observation["vfoRevision"] != listen["revision"]
                || observation["rfEpoch"] != listen["rfEpoch"]
                || observation["observedFrames"].as_u64().unwrap_or(0) < 4800
                || listen["audioStats"]["observedFrames"].as_u64().unwrap_or(0) < 4800
            {
                return Ok(false);
            }
        }
        let data = serde_json::json!({"observation": observation, "state": snapshot});
        let tmp = path.with_extension("partial");
        std::fs::write(
            &tmp,
            serde_json::to_vec(&data).expect("serializable report"),
        )
        .and_then(|_| std::fs::rename(&tmp, &path))
        .map_err(|e| CommandError::new("Report", e, None))?;
    }
    Ok(dir.join(format!("listen-{stage}.ready")).is_file())
}

#[tauri::command]
fn smoke_band_state(
    controller: State<'_, Controller>,
    smoke: State<'_, Smoke>,
    stage: String,
    layout: serde_json::Value,
) -> Result<(), CommandError> {
    let dir = smoke
        .band_dir
        .as_ref()
        .ok_or_else(|| CommandError::new("Disabled", "Smoke mode not enabled", None))?;
    if !matches!(
        stage.as_str(),
        "selected" | "hover" | "switched" | "stopped"
    ) {
        return Err(CommandError::new(
            "Observation",
            "Incomplete webview observation",
            None,
        ));
    }
    let report = dir.join(format!("{stage}.json"));
    let tmp = report.with_extension("partial");
    let data = serde_json::json!({"layout": layout, "state": controller.snapshot()});
    std::fs::write(
        &tmp,
        serde_json::to_vec(&data).expect("serializable report"),
    )
    .and_then(|_| std::fs::rename(tmp, report))
    .map_err(|e| CommandError::new("Report", e, None))
}

#[tauri::command]
fn smoke_settings_checkpoint(
    app: AppHandle,
    stage: String,
    observation: serde_json::Value,
    controller: State<'_, Controller>,
    smoke: State<'_, Smoke>,
) -> Result<bool, CommandError> {
    let dir = smoke
        .settings_dir
        .as_ref()
        .ok_or_else(|| CommandError::new("Disabled", "Smoke mode not enabled", None))?;
    if !matches!(
        stage.as_str(),
        "general"
            | "award-settings"
            | "external-edit"
            | "rebased"
            | "dx-settings"
            | "dx-all-feed"
            | "dx-hidden-settings"
            | "dx-hidden-feed"
            | "frequencies"
            | "colors-feed"
            | "reporting"
            | "revoked"
            | "default-colors"
            | "dxcc"
            | "grid"
            | "stopped-colors"
            | "restart"
            | "feed-ft4-only"
            | "award-feed"
            | "mixed"
            | "failure"
            | "done"
    ) {
        return Err(CommandError::new(
            "Observation",
            "Invalid smoke stage",
            None,
        ));
    }
    let path = dir.join(format!("{stage}.json"));
    if !path.exists() {
        let data = serde_json::json!({"observation": observation, "state": controller.snapshot()});
        let tmp = path.with_extension("partial");
        std::fs::write(
            &tmp,
            serde_json::to_vec(&data).expect("serializable report"),
        )
        .and_then(|_| std::fs::rename(tmp, path))
        .map_err(|e| CommandError::new("Report", e, None))?;
    }
    let ready = dir.join(format!("{stage}.ready")).is_file();
    if ready && stage == "done" {
        app.get_webview_window("main")
            .ok_or_else(|| CommandError::new("Window", "Main window missing", None))?
            .close()
            .map_err(|e| CommandError::new("Window", e, None))?;
    }
    Ok(ready)
}

#[tauri::command]
fn smoke_observed(
    app: AppHandle,
    controller: State<'_, Controller>,
    smoke: State<'_, Smoke>,
    observation: Observation,
) -> Result<bool, CommandError> {
    if smoke.settings_dir.is_some() {
        return Ok(false);
    }
    let mut path = smoke.report.lock().unwrap();
    let report = path
        .as_ref()
        .ok_or_else(|| CommandError::new("Disabled", "Smoke mode not enabled", None))?;
    let snapshot = controller.snapshot();
    let close_active = smoke.close_ready.is_some();
    if let Some(ready) = &smoke.close_ready
        && (snapshot.phase
            != if smoke.band_dir.is_some() {
                controller::Phase::Idle
            } else {
                controller::Phase::Running
            }
            || !ready.is_file())
    {
        return Ok(false);
    }
    if observation.heartbeats.len() != 2
        || observation.heartbeats[0] >= observation.heartbeats[1]
        || observation.rows.len() > 500
        || observation
            .rows
            .iter()
            .any(|row| row.cells.iter().any(|cell| cell.len() > 8192))
        || observation.spectrum.axis.len() > 256
        || observation.spectrum.dial.len() > 100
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
        "rows": observation.rows,
        "spectrum": observation.spectrum,
        "flatSpectrum": observation.flat_spectrum,
        "regression": observation.regression,
        "heightResize": observation.height_resize,
        "performance": observation.performance,
        "layout": observation.layout,
        "compactNumeric": observation.compact_numeric,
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
    if smoke.kiwi_port.is_some() {
        eprintln!(
            "Kiwi smoke report saved with {} rows",
            observation.rows.len()
        );
        close_after_receive(app, controller.inner().clone());
    } else if close_active || smoke.perf_endpoint.is_some() {
        app.get_webview_window("main")
            .ok_or_else(|| CommandError::new("Window", "Main window missing", None))?
            .close()
            .map_err(|e| CommandError::new("Window", e, None))?;
    } else if let Some(ready) = smoke.capture_ready.clone() {
        thread::spawn(move || {
            let deadline = Instant::now() + Duration::from_secs(90);
            while !ready.is_file() && Instant::now() < deadline {
                thread::sleep(Duration::from_millis(50));
            }
            if ready.is_file() {
                if let Some(window) = app.get_webview_window("main") {
                    let _ = window.close();
                }
            } else {
                app.exit(1);
            }
        });
    } else {
        controller.close();
        app.exit(0);
    }
    Ok(true)
}

const FRAME_INTERVAL: Duration = Duration::from_millis(125);

#[derive(Default)]
struct FrameGate(Option<Instant>);
impl FrameGate {
    fn accept(&mut self, now: Instant) -> bool {
        if self
            .0
            .is_some_and(|last| now.duration_since(last) < FRAME_INTERVAL)
        {
            return false;
        }
        self.0 = Some(now);
        true
    }
}

fn publish(app: AppHandle, controller: Controller) {
    thread::spawn(move || {
        let mut last_state = None;
        let mut last_record = 0;
        let mut gate = FrameGate::default();
        let mut last_frame = None;
        let mut heartbeat_sequence = 0;
        let mut next_heartbeat = Instant::now();
        loop {
            let controller::Updates {
                status: snapshot,
                records,
                spectrum,
                spectrum_frames,
            } = controller.updates(last_record, last_frame);
            if last_state != Some(snapshot.sequence)
                && app.emit_to("main", "tdigi-status", &snapshot).is_ok()
            {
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
                last_state = Some(snapshot.sequence);
            }
            if let Some(last) = records.last()
                && app.emit_to("main", "tdigi-decode", &records).is_ok()
            {
                last_record = last.sequence;
            }
            if let Some(frame) = spectrum
                && gate.accept(Instant::now())
            {
                let sent = if spectrum_frames.is_empty() {
                    app.emit_to("main", "tdigi-spectrum", &frame)
                } else {
                    app.emit_to("main", "tdigi-spectrum", &spectrum_frames)
                };
                if sent.is_ok() {
                    last_frame = Some((frame.session_id, frame.sequence));
                }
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
            thread::sleep(FRAME_INTERVAL);
        }
    });
}

#[cfg(feature = "audio-output")]
fn install_tx_hotkey(app: &mut tauri::App) {
    use tauri_plugin_global_shortcut::{Code, Modifiers, Shortcut, ShortcutState};
    let session = app.state::<transmit_session::TxSession>().inner().clone();
    #[cfg(target_os = "linux")]
    if std::env::var_os("WAYLAND_DISPLAY").is_some()
        || std::env::var_os("XDG_SESSION_TYPE").is_some_and(|value| value == "wayland")
    {
        session.set_hotkey_ready(false);
        return;
    }
    let shortcut = Shortcut::new(
        Some(Modifiers::CONTROL | Modifiers::ALT | Modifiers::SHIFT),
        Code::KeyT,
    );
    let handler = session.clone();
    let plugin = tauri_plugin_global_shortcut::Builder::new()
        .with_shortcut(shortcut)
        .expect("static transmit shortcut")
        .with_handler(move |_, _, event| {
            if event.state() == ShortcutState::Pressed {
                let _ = handler.stop();
            }
        })
        .build();
    session.set_hotkey_ready(app.handle().plugin(plugin).is_ok());
}

fn close_after_receive(app: AppHandle, controller: Controller) {
    controller.close();
    thread::spawn(move || {
        while controller.working() {
            thread::sleep(Duration::from_millis(50));
        }
        tauri::async_runtime::block_on(app.state::<awards::AwardService>().finish_imports());
        app.exit(0);
    });
}

#[tauri::command]
async fn recording(
    controller: State<'_, Controller>,
    enabled: Option<bool>,
    raw: bool,
) -> Result<Option<(u64, u64)>, String> {
    let controller = controller.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        controller
            .recording(enabled, raw)
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

fn main() {
    if let Ok(root) = tdigi_core::recording::default_root()
        && let Err(e) = tdigi_core::recording::recover(&root)
    {
        eprintln!("Recording recovery failed: {e}");
    }
    let args = Args::parse();
    if args.soapy_diagnostics {
        let (report, healthy) = picker::soapy_report();
        print!("{report}");
        std::process::exit(i32::from(!healthy));
    }
    let verify_replay = args.replay.is_some() && args.smoke_report.is_some();
    let null_audio = args.smoke_listen_dir.is_some();
    let smoke_mode = args.smoke_report.is_some() || args.smoke_settings_dir.is_some();
    let controller = Controller::new(args.replay.clone())
        .with_null_audio(null_audio)
        .with_settings_smoke(args.smoke_settings_dir.is_some())
        .with_replay_verification(verify_replay)
        .with_offline_reporter(smoke_mode);
    if let Some(endpoint) = args.smoke_settings_endpoint {
        controller
            .set_loopback_reporter(endpoint)
            .expect("loopback smoke reporter");
    }
    assert!(
        args.smoke_settings_source
            .is_none_or(|addr| addr.ip().is_loopback() && addr.port() != 0),
        "smoke source must be loopback"
    );
    let smoke = Smoke {
        replay: args.replay.is_some(),
        report: Mutex::new(args.smoke_report),
        close_ready: args
            .smoke_close_ready
            .or_else(|| args.smoke_band_dir.as_ref().map(|dir| dir.join("ready"))),
        capture_ready: args.smoke_capture_ready,
        perf_endpoint: args.smoke_perf_endpoint,
        perf_seconds: args.smoke_perf_seconds,
        perf_rate: args.smoke_perf_rate,
        kiwi_port: args.smoke_kiwi_port,
        listen_dir: args.smoke_listen_dir,
        band_dir: args.smoke_band_dir,
        settings_dir: args.smoke_settings_dir,
        settings_source: args.smoke_settings_source.map(|addr| addr.to_string()),
    };
    let grind = grind::Service::default();
    *grind.initial.lock().unwrap() = args.grind_panel;
    let builder = tauri::Builder::default()
        .manage(grind)
        .manage(controller)
        .manage(smoke)
        .manage(qrz_state::QrzService::default());
    #[cfg(feature = "audio-output")]
    let builder = builder.manage(transmit_session::TxSession::default());
    builder
        .setup(move |app| {
            #[cfg(feature = "audio-output")]
            install_tx_hotkey(app);
            #[cfg(target_os = "linux")]
            if let Some(window) = app.get_webview_window("main") {
                pinch::install(&window);
            }
            let award_path = if smoke_mode {
                let smoke = app.state::<Smoke>();
                smoke
                    .settings_dir
                    .clone()
                    .or_else(|| {
                        smoke
                            .report
                            .lock()
                            .unwrap()
                            .as_ref()
                            .and_then(|p| p.parent().map(PathBuf::from))
                    })
                    .ok_or("smoke output directory unavailable")?
                    .join("profile/data/awards.json")
            } else {
                app.path().app_data_dir()?.join("awards.json")
            };
            app.manage(awards::AwardService::open_for_controller(
                award_path,
                &app.state::<Controller>(),
            ));
            if args.smoke_compact {
                app.get_webview_window("main")
                    .unwrap()
                    .set_size(tauri::LogicalSize::new(1024, 680))?;
            }
            let smoke = app.state::<Smoke>();
            if let Some(dir) = &smoke.settings_dir {
                app.state::<Controller>()
                    .configure_startup(dir.join("profile/config.yaml"));
            } else if smoke.report.lock().unwrap().is_none() || smoke.band_dir.is_some() {
                let path = app.path().app_config_dir()?.join("config.yaml");
                app.state::<Controller>().configure_startup(path);
            }
            if !smoke_mode {
                let controller = app.state::<Controller>().inner().clone();
                std::thread::spawn(move || {
                    let mut worker = None;
                    loop {
                        std::thread::sleep(std::time::Duration::from_secs(2));
                        if !controller.qrz_enabled() {
                            continue;
                        }
                        if worker.is_none() {
                            worker = qrz::Outbox::open().ok().zip(qrz::Client::new().ok());
                        }
                        if let Some((queue, client)) = &mut worker {
                            let _ = queue.send(client, None);
                        }
                    }
                });
            }
            publish(
                app.handle().clone(),
                app.state::<Controller>().inner().clone(),
            );
            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                window.state::<grind::Service>().stop();
                let app = window.app_handle().clone();
                let controller = app.state::<Controller>().inner().clone();
                let _ = with_tx_quiesced(&app, || {
                    close_after_receive(app.clone(), controller);
                    Ok(())
                });
            }
        })
        .invoke_handler(tauri::generate_handler![
            grind::grind_initial,
            grind::grind_status,
            grind::grind_start,
            grind::grind_stop,
            grind::grind_confirm,
            awards::lookup_awards,
            awards::get_spots,
            awards::import_adif,
            awards::import_country_files,
            get_state,
            recording,
            tx_status,
            tx_stop,
            remember_calls,
            tx_send,
            tx_arm,
            qrz_status,
            save_qrz_key,
            delete_qrz_key,
            sync_qrz,
            get_settings,
            apply_settings,
            revoke_reporting,
            wsjtx_log_qso,
            test_qrz_key,
            qrz_history,
            retry_qrz_upload,
            reload_settings,
            view_ready,
            radio_manifests,
            list_sources,
            list_serial_ports,
            detect_de19,
            list_audio_inputs,
            select_source,
            tci_cat,
            set_receiver,
            set_listen,
            set_scope_view,
            tune_radio_scope,
            band_presets,
            select_band,
            start,
            stop,
            smoke_enabled,
            smoke_listen_checkpoint,
            smoke_observed,
            smoke_band_state,
            smoke_settings_checkpoint
        ])
        .build(tauri::generate_context!())
        .expect("TDIGI desktop runtime")
        .run(|app, event| {
            // A native Quit can bypass the window's CloseRequested handler.
            if let tauri::RunEvent::Exit = event
                && let Some(service) = app.try_state::<awards::AwardService>()
            {
                tauri::async_runtime::block_on(service.finish_imports());
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grind_handoff_enforces_supervised_limits_before_startup() {
        let parse = |input: &str| Args::try_parse_from(["tdigi-desktop", "--grind-panel", input]);
        let mut options = tdigi_core::grind::Options::default();
        let valid = serde_json::to_string(&options).unwrap();
        assert_eq!(parse(&valid).unwrap().grind_panel.unwrap().max_qsos, 5);
        options.seconds = 0;
        let unlimited = serde_json::to_string(&options).unwrap();
        for input in ["{", "{}", &unlimited] {
            let Err(error) = parse(input) else {
                panic!("accepted {input}")
            };
            assert_eq!(error.kind(), clap::error::ErrorKind::ValueValidation);
        }
    }

    #[test]
    #[cfg(all(target_os = "macos", feature = "audio-output"))]
    fn macos_audio_host() {
        assert_eq!(cpal::default_host().id(), cpal::HostId::CoreAudio);
        let _ = tdigi_core::radio::audio_input::devices();
    }

    #[test]
    fn accelerated_replay_cannot_publish_over_eight_frames_per_second() {
        let start = Instant::now();
        let mut gate = FrameGate::default();
        let accepted: Vec<_> = (0..1000)
            .filter(|ms| gate.accept(start + Duration::from_millis(*ms)))
            .collect();
        assert_eq!(accepted, vec![0, 125, 250, 375, 500, 625, 750, 875]);
        assert!(gate.accept(start + Duration::from_secs(2)));
        assert!(!gate.accept(start + Duration::from_secs(2) + Duration::from_millis(1)));
    }
}
