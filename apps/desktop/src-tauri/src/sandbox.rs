//! Tauri command exposing host OS sandbox status to Settings UI.

#[tauri::command]
pub fn sandbox_status() -> Result<yaca_core::SandboxStatus, String> {
    yaca_core::sandbox_status(None)
}
