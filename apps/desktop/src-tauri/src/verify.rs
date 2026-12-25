//! Tauri IPC bridge for the Yaca Verify side panel.
//!
//! Real-time frames, process logs, network telemetry, and action overlays
//! stream over a dedicated `tauri::ipc::Channel<VerifyStreamEvent>` so binary
//! JPEG screencast frames bypass the global event bus.

use base64::Engine;
use tauri::ipc::Channel;
use tauri::State;
use tokio::sync::broadcast::error::RecvError;
use yaca_core::runtime_verify::{settings as verify_settings_store, VerifyStreamEvent, VerifyUserSettings};
use yaca_core::Command;

use crate::state::AppState;

/// Subscribes a side-panel channel to a session's Verify stream, sending the
/// replay snapshot first and then forwarding live events until the channel
/// closes.
#[tauri::command]
pub async fn verify_subscribe(
    state: State<'_, AppState>,
    session: String,
    channel: Channel<VerifyStreamEvent>,
) -> Result<(), String> {
    let handle = crate::chat(&state, &session)?;
    let (initial, mut rx) = handle.subscribe_verify();
    for event in initial {
        if channel.send(event).is_err() {
            return Ok(());
        }
    }
    tauri::async_runtime::spawn(async move {
        loop {
            match rx.recv().await {
                Ok(event) => {
                    if channel.send(event).is_err() {
                        break;
                    }
                }
                Err(RecvError::Lagged(_)) => continue,
                Err(RecvError::Closed) => break,
            }
        }
    });
    Ok(())
}

/// Immediately aborts the active Verify session and tears down its processes,
/// browser, profile, proxy, and optional worktree.
#[tauri::command]
pub async fn verify_abort(state: State<'_, AppState>, session: String) -> Result<(), String> {
    let handle = crate::chat(&state, &session)?;
    handle.abort_verify_now();
    let _ = handle.send(Command::AbortVerify).await;
    Ok(())
}

/// Acknowledges a rendered screencast frame to release CDP backpressure.
#[tauri::command]
pub fn verify_ack_frame(
    state: State<'_, AppState>,
    session: String,
    session_frame_id: u64,
) -> Result<(), String> {
    let handle = crate::chat(&state, &session)?;
    handle.ack_verify_frame(session_frame_id);
    Ok(())
}

/// Reads user-level Verify security settings from `<config_dir>/verify.json`.
#[tauri::command]
pub fn verify_settings() -> Result<VerifyUserSettings, String> {
    let dir = crate::config_dir()?;
    verify_settings_store::load(&dir).map_err(|e| e.to_string())
}

/// Saves user-level Verify security settings and pushes them to all open chats.
#[tauri::command]
pub fn save_verify_settings(
    state: State<'_, AppState>,
    settings: VerifyUserSettings,
) -> Result<VerifyUserSettings, String> {
    let dir = crate::config_dir()?;
    verify_settings_store::save(&dir, &settings).map_err(|e| e.to_string())?;
    let loaded = verify_settings_store::load(&dir).map_err(|e| e.to_string())?;
    for (handle, _) in state.live() {
        handle.update_verify_settings(loaded.clone());
    }
    Ok(loaded)
}

/// Reads a saved verification PNG artifact strictly inside
/// `.yaca/verify-artifacts/` and returns it as a base64 `data:` URL.
#[tauri::command]
pub async fn verify_artifact_data(
    state: State<'_, AppState>,
    session: String,
    path: String,
) -> Result<String, String> {
    let handle = crate::chat(&state, &session)?;
    tauri::async_runtime::spawn_blocking(move || {
        let abs = handle
            .resolve_verify_artifact(&path)
            .map_err(|e| e.to_string())?;
        let bytes = std::fs::read(&abs).map_err(|e| format!("failed to read artifact: {e}"))?;
        let b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
        Ok(format!("data:image/png;base64,{b64}"))
    })
    .await
    .map_err(|e| e.to_string())?
}
