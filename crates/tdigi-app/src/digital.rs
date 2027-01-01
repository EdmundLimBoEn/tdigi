use crate::Controller;
use serde::Deserialize;
use tauri::{AppHandle, Manager, State};
use tdigi_core::{Cancel, transmit::digital::Request};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", tag = "action", deny_unknown_fields)]
pub enum Action {
    Save,
    Simulate { licensed: bool, epoch: String },
    Live { session: u64, epoch: String },
}

#[cfg(feature = "audio-output")]
pub(crate) fn js8_partner(request: &Request) -> Option<&str> {
    request.profile.mode().js8_speed()?;
    let first = request.message.split_ascii_whitespace().next()?;
    let call = first.split('>').next()?;
    tdigi_core::reporter::valid_call(call).then_some(call)
}

#[tauri::command]
pub async fn digital_tx(
    app: AppHandle,
    controller: State<'_, Controller>,
    expected_revision: u64,
    request: Request,
    operation: Action,
) -> Result<String, String> {
    let controller = controller.inner().clone();
    tauri::async_runtime::spawn_blocking(move || -> tdigi_core::Result<String> {
        match operation {
            Action::Save => {
                let settings = controller.digital_settings(expected_revision)?;
                let wave = request.generate(&settings, &Cancel::new())?;
                let path = app.path().download_dir()?.join(format!(
                    "tdigi-{}.wav",
                    time::OffsetDateTime::now_utc().unix_timestamp_nanos()
                ));
                let mut file = tempfile::NamedTempFile::new_in(
                    path.parent().ok_or("Downloads unavailable.")?,
                )?;
                wave.write_wav(std::io::BufWriter::new(file.as_file_mut()))?;
                file.persist_noclobber(&path)?;
                Ok(format!("Saved {} · {}", path.display(), wave.decoded))
            }
            #[cfg(feature = "audio-output")]
            Action::Simulate { licensed, epoch } => {
                let tx = app.state::<crate::transmit_session::TxSession>();
                let settings = controller.digital_settings(expected_revision)?;
                let decoded = tx.simulate(settings, request, licensed, &epoch)?;
                Ok(format!("Loopback complete · {decoded}"))
            }
            #[cfg(feature = "audio-output")]
            Action::Live { session, epoch } => {
                let tx = app.state::<crate::transmit_session::TxSession>();
                let (_guard, epoch) = tx.request_guard(&epoch)?;
                let context = controller
                    .transmit_context(expected_revision, session, request.profile.mode())
                    .map_err(|e| e.message.into());
                let observed = context
                    .as_ref()
                    .ok()
                    .and_then(|ctx| controller.observed_js8_slot(ctx.target, &request));
                tx.queue_input(
                    context,
                    crate::transmit_session::Input::Digital(request, observed),
                    epoch,
                )?;
                Ok(tdigi_core::transmit::text::PREPARING.into())
            }
            #[cfg(not(feature = "audio-output"))]
            _ => Err(tdigi_core::transmit::text::HOTKEY_UNAVAILABLE.into()),
        }
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())
}
