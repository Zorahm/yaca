//! Decision model (System One) settings and live `/v1/systemone` probe for the
//! settings window.
//!
//! All persistence and validation live in `yaca_core::decision` so `yaca-cli`
//! and the desktop window share the exact same `decision.json` file.

use std::time::Duration;

use serde::Serialize;
use ts_rs::TS;
use yaca_core::decision::{
    self, DecisionConfig, DecisionProbeResult, ResolvedDecisionModel, DEFAULT_PROBE_TIMEOUT_MS,
};
use yaca_core::provider::models;
use yaca_core::provider::registry::Providers;

use crate::config_dir;
use crate::providers::announce;

/// Snapshot shown in Settings → Decision (System One): the saved config plus
/// the model new sessions will actually use and where it came from.
#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct DecisionSettingsState {
    pub config: DecisionConfig,
    pub resolved: Option<ResolvedDecisionModel>,
}

fn snapshot(dir: &std::path::Path, config: DecisionConfig) -> Result<DecisionSettingsState, String> {
    let providers = Providers::load(dir).map_err(|e| e.to_string())?;
    let resolved = decision::resolve_model_with_config(&config, dir, &providers);
    Ok(DecisionSettingsState { config, resolved })
}

#[tauri::command]
pub fn decision_settings() -> Result<DecisionSettingsState, String> {
    let dir = config_dir()?;
    let config = decision::load(&dir).map_err(|e| e.to_string())?;
    snapshot(&dir, config)
}

#[tauri::command]
pub fn save_decision_settings(
    app: tauri::AppHandle,
    config: DecisionConfig,
) -> Result<DecisionSettingsState, String> {
    let dir = config_dir()?;
    decision::save(&dir, &config).map_err(|e| e.to_string())?;
    announce(&app);
    snapshot(&dir, config)
}

#[tauri::command]
pub async fn probe_decision_model(
    provider: String,
    model: String,
    timeout_ms: Option<u32>,
) -> Result<DecisionProbeResult, String> {
    let dir = config_dir()?;
    let providers = Providers::load(&dir).map_err(|e| e.to_string())?;
    let spec = providers
        .get(&provider)
        .ok_or_else(|| format!("provider «{provider}» is not in the list"))?
        .clone();
    let key = models::stored_key(&spec);
    let timeout = Duration::from_millis(u64::from(
        timeout_ms.unwrap_or(DEFAULT_PROBE_TIMEOUT_MS).clamp(500, 60_000),
    ));
    Ok(decision::probe(&spec, key, &model, timeout).await)
}
