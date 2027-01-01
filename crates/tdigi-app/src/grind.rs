//! Opt-in panel. The WebView can approve one displayed proposal, never supply TX text.
#[cfg(feature = "audio-output")]
mod live;
use serde::Serialize;
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
};
use tauri::{AppHandle, Manager, State};
use tdigi_core::{
    Cancel, Result,
    grind::{Options, Proposal, Stats, sim},
};

#[derive(Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Panel {
    id: u64,
    running: bool,
    feed: VecDeque<String>,
    stats: Stats,
    proposal: Option<Proposal>,
    ticket: u64,
    presence: bool,
    retry: Option<String>,
}

impl Panel {
    fn note(&mut self, text: impl Into<String>) {
        if self.feed.len() == 60 {
            self.feed.pop_front();
        }
        self.feed.push_back(text.into());
    }
}

#[derive(Default)]
struct Session {
    panel: Panel,
    cancel: Cancel,
    #[cfg(feature = "audio-output")]
    live: Option<live::Guard>,
}

#[derive(Default)]
pub struct Service {
    pub initial: Mutex<Option<Options>>,
    session: Arc<Mutex<Session>>,
}

impl Service {
    pub fn stop(&self) {
        self.session.lock().unwrap().cancel.cancel();
    }
}

#[tauri::command]
pub fn grind_initial(service: State<'_, Service>) -> Option<Options> {
    service.initial.lock().unwrap().take()
}

#[tauri::command]
pub fn grind_status(service: State<'_, Service>) -> Panel {
    service.session.lock().unwrap().panel.clone()
}

#[tauri::command]
pub fn grind_stop(service: State<'_, Service>) {
    service.stop();
}

#[tauri::command]
pub fn grind_confirm(
    service: State<'_, Service>,
    id: u64,
    ticket: u64,
    action: String,
    licensed: bool,
) -> std::result::Result<(), String> {
    #[cfg(feature = "audio-output")]
    {
        let mut session = service.session.lock().unwrap();
        live::confirm(&mut session, id, ticket, &action, licensed).map_err(|e| e.to_string())
    }
    #[cfg(not(feature = "audio-output"))]
    {
        let _ = (service, id, ticket, action, licensed);
        Err("Supervised TX unavailable.".into())
    }
}

#[tauri::command]
pub fn grind_start(
    app: AppHandle,
    service: State<'_, Service>,
    options: Options,
    experimental: bool,
    simulate: bool,
    revision: u64,
    receiver: u64,
) -> std::result::Result<(), String> {
    if !experimental {
        return Err("Enable experimental Grind for this session".into());
    }
    options.validate(simulate).map_err(|e| e.to_string())?;
    let shared = service.session.clone();
    let mut session = shared.lock().unwrap();
    if session.panel.running {
        return Err("Grind is already running.".into());
    }
    let id = session.panel.id + 1;
    let cancel = Cancel::new();
    *session = Session {
        panel: Panel {
            id,
            running: true,
            ..Default::default()
        },
        cancel: cancel.clone(),
        ..Default::default()
    };
    let worker = shared.clone();
    std::thread::Builder::new()
        .name("grind".into())
        .spawn(move || {
            let result = if simulate {
                simulate_band(&app, &worker, &cancel, options)
            } else {
                #[cfg(feature = "audio-output")]
                {
                    live::run(&app, &worker, &cancel, options, revision, receiver)
                }
                #[cfg(not(feature = "audio-output"))]
                {
                    let _ = (revision, receiver);
                    Err("Supervised TX unavailable.".into())
                }
            };
            let mut session = worker.lock().unwrap();
            session.panel.running = false;
            session.panel.proposal = None;
            session.panel.presence = false;
            session.panel.retry = None;
            session.panel.note(match result {
                Err(error) => format!("Stopped · {error}"),
                Ok(()) if cancel.is_cancelled() => "Stopped".into(),
                Ok(()) => "Session limit reached".into(),
            });
        })
        .map_err(|e| {
            session.panel.running = false;
            e.to_string()
        })?;
    Ok(())
}

fn simulate_band(
    app: &AppHandle,
    shared: &Mutex<Session>,
    cancel: &Cancel,
    options: Options,
) -> Result<()> {
    let path = crate::discovery::discover(
        &app.path().resource_dir()?,
        std::env::var_os("PATH")
            .iter()
            .flat_map(std::env::split_paths),
        None,
        cancel,
    )?;
    sim::run(&path, options, cancel, |event| {
        let mut session = shared.lock().unwrap();
        session.panel.stats = event.stats;
        session.panel.note(event.text);
        if let Some(log) = event.log {
            session.panel.note(format!(
                "SIM logged · {} {} {} {}",
                log.dx_call, log.mode, log.report_sent, log.report_received
            ));
        }
        Ok(())
    })
}
