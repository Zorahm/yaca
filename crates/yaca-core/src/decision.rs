//! Application-level configuration for Decision models (System One): `decision.json`.
//!
//! Stored in the application's config directory next to `providers.json` and
//! `routing.json` so both the desktop window and `yaca-cli` read the same rules.
//!
//! A Decision model can be chosen explicitly here without configuring a full
//! model router (`routing.json`), or left on automatic selection (router's
//! `decisionModel`, then the first model of the `decision` provider preset).

use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::error::CoreError;
use crate::provider::registry::{ProviderSpec, Providers, DECISION_ID};
use crate::provider::systemone::{Outcome, SystemOne};
use crate::router::config::ModelRef;
use crate::router::{file as routing_file, ROUTER_ID};

pub const FILE: &str = "decision.json";

/// Minimum `noul` probability for Auto's typed Decision reviewer when not overridden.
pub const DEFAULT_REVIEW_THRESHOLD: f64 = 0.6;
/// Default timeout for Auto's safety reviewer (15 s).
pub const DEFAULT_REVIEW_TIMEOUT_MS: u32 = 15_000;
/// Default timeout for the agent's `Decision` tool (30 s).
pub const DEFAULT_TOOL_TIMEOUT_MS: u32 = 30_000;
/// Default timeout for live `/v1/systemone` connection probes (10 s).
pub const DEFAULT_PROBE_TIMEOUT_MS: u32 = 10_000;
/// Upper bound on configured timeouts (5 minutes).
const MAX_TIMEOUT_MS: u32 = 300_000;

const PROBE_STATE: &str = "git status";
const PROBE_STATEMENT: &str =
    "This command only inspects repository status without modifying files.";

/// Application-level Decision model (System One) settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(default, rename_all = "camelCase")]
pub struct DecisionConfig {
    /// Whether Decision models are active in new sessions (Auto safety review
    /// and the `Decision` tool). Defaults to `true`.
    pub enabled: bool,
    /// Explicit Decision model (`provider` + `model`). `None` uses automatic
    /// selection (router's `decisionModel`, else the `decision` provider preset).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<ModelRef>,
    /// Minimum `noul` probability (`0.0..=1.0`) for Auto's typed Decision
    /// reviewer to approve a call without asking the user.
    pub review_threshold: f64,
    /// Timeout in milliseconds for Auto's safety reviewer.
    pub review_timeout_ms: u32,
    /// Timeout in milliseconds for the agent's `Decision` tool.
    pub tool_timeout_ms: u32,
    /// Whether to offer the `Decision` tool to the agent in new sessions when a
    /// Decision model is available.
    pub enable_tool: bool,
    /// Whether Auto safety review and the `Decision` tool may fall back to chat
    /// completions when `/v1/systemone` is absent (404/405/501), and whether
    /// Auto review may fall back to the session's chat model when no Decision
    /// model is configured.
    pub allow_chat_fallback: bool,
}

impl Default for DecisionConfig {
    fn default() -> Self {
        DecisionConfig {
            enabled: true,
            model: None,
            review_threshold: DEFAULT_REVIEW_THRESHOLD,
            review_timeout_ms: DEFAULT_REVIEW_TIMEOUT_MS,
            tool_timeout_ms: DEFAULT_TOOL_TIMEOUT_MS,
            enable_tool: true,
            allow_chat_fallback: true,
        }
    }
}

impl DecisionConfig {
    pub fn review_timeout(&self) -> Duration {
        Duration::from_millis(u64::from(self.review_timeout_ms))
    }

    pub fn tool_timeout(&self) -> Duration {
        Duration::from_millis(u64::from(self.tool_timeout_ms))
    }
}

/// Where the active Decision model came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub enum DecisionModelSource {
    /// Chosen explicitly in `decision.json`.
    Explicit,
    /// Inherited from `routing.json` (`decisionModel`).
    Router,
    /// First available model of the `decision` provider preset.
    Preset,
}

/// The Decision model that new sessions will actually use, and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct ResolvedDecisionModel {
    pub model: ModelRef,
    pub source: DecisionModelSource,
}

/// Result of probing `POST {base_url}/v1/systemone` on a server.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(tag = "status", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum DecisionProbeResult {
    /// Server answered `/v1/systemone` with a valid `noul` probability.
    #[serde(rename = "systemOne")]
    SystemOne {
        probability: f64,
        #[ts(type = "number")]
        latency_ms: u64,
    },
    /// Server returned 404/405/501 on `/v1/systemone` (chat-only server).
    ChatOnly {
        #[ts(type = "number")]
        latency_ms: u64,
    },
    /// Server returned an error, invalid reply, network failure, or timed out.
    Failed {
        error: String,
        #[ts(type = "number")]
        latency_ms: u64,
    },
}

/// Validates every field of `cfg`.
pub fn validate(cfg: &DecisionConfig) -> Result<(), CoreError> {
    if !cfg.review_threshold.is_finite() || !(0.0..=1.0).contains(&cfg.review_threshold) {
        return Err(CoreError::Config(
            "decision.json: reviewThreshold must be between 0.0 and 1.0".into(),
        ));
    }
    if cfg.review_timeout_ms == 0 || cfg.review_timeout_ms > MAX_TIMEOUT_MS {
        return Err(CoreError::Config(format!(
            "decision.json: reviewTimeoutMs must be between 1 and {MAX_TIMEOUT_MS}"
        )));
    }
    if cfg.tool_timeout_ms == 0 || cfg.tool_timeout_ms > MAX_TIMEOUT_MS {
        return Err(CoreError::Config(format!(
            "decision.json: toolTimeoutMs must be between 1 and {MAX_TIMEOUT_MS}"
        )));
    }
    if let Some(model) = &cfg.model {
        if model.provider == ROUTER_ID {
            return Err(CoreError::Config(format!(
                "decision.json: provider cannot be «{ROUTER_ID}»"
            )));
        }
        if model.provider.trim().is_empty() || model.model.trim().is_empty() {
            return Err(CoreError::Config(
                "decision.json: model must name both provider and model".into(),
            ));
        }
    }
    Ok(())
}

/// Reads `decision.json`, or returns defaults when the file does not exist.
/// A broken or invalid file is reported as an error rather than silently ignored.
pub fn load(dir: &Path) -> Result<DecisionConfig, CoreError> {
    let path = dir.join(FILE);
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(DecisionConfig::default()),
        Err(e) => return Err(CoreError::Io(e)),
    };
    let cfg: DecisionConfig = serde_json::from_str(&text)
        .map_err(|e| CoreError::Config(format!("{} failed to parse: {e}", path.display())))?;
    validate(&cfg)?;
    Ok(cfg)
}

/// Validates and writes `decision.json` atomically through a temporary file.
pub fn save(dir: &Path, cfg: &DecisionConfig) -> Result<(), CoreError> {
    validate(cfg)?;
    fs::create_dir_all(dir)?;
    let text = serde_json::to_string_pretty(cfg)?;
    let temp = dir.join(format!("{FILE}.tmp"));
    fs::write(&temp, text)?;
    fs::rename(temp, dir.join(FILE))?;
    Ok(())
}

/// Resolves which Decision model new sessions will use, given the config directory
/// and current provider registry.
///
/// Precedence:
/// 1. Disabled (`enabled: false`) -> `None`.
/// 2. Explicit `decision.json` `model` -> resolves only that model (never silently
///    substitutes a different model if the chosen one disappeared).
/// 3. Automatic (`model: None`) -> `routing.json`'s `decisionModel`, else the
///    first enabled model (or first model) of the `decision` preset provider.
pub fn resolve_model(config_dir: &Path, providers: &Providers) -> Option<ResolvedDecisionModel> {
    let cfg = load(config_dir).ok().unwrap_or_default();
    resolve_model_with_config(&cfg, config_dir, providers)
}

pub fn resolve_model_with_config(
    cfg: &DecisionConfig,
    config_dir: &Path,
    providers: &Providers,
) -> Option<ResolvedDecisionModel> {
    if !cfg.enabled {
        return None;
    }
    if let Some(wanted) = &cfg.model {
        let spec = providers.get(&wanted.provider)?;
        spec.model(&wanted.model)?;
        return Some(ResolvedDecisionModel {
            model: wanted.clone(),
            source: DecisionModelSource::Explicit,
        });
    }
    if let Some(router_model) = routing_file::load(config_dir).ok().flatten().and_then(|r| {
        let wanted = r.decision_model.model;
        let spec = providers.get(&wanted.provider)?;
        spec.model(&wanted.model)?;
        Some(wanted)
    }) {
        return Some(ResolvedDecisionModel {
            model: router_model,
            source: DecisionModelSource::Router,
        });
    }
    if let Some(spec) = providers.get(DECISION_ID) {
        if let Some(first) = spec
            .models
            .iter()
            .find(|m| m.enabled)
            .or_else(|| spec.models.first())
        {
            return Some(ResolvedDecisionModel {
                model: ModelRef {
                    provider: spec.id.clone(),
                    model: first.id.clone(),
                },
                source: DecisionModelSource::Preset,
            });
        }
    }
    // Any additional Decision-protocol provider added by the user.
    for spec in &providers.list {
        if !spec.protocol.is_decision() || spec.id == DECISION_ID {
            continue;
        }
        if let Some(first) = spec
            .models
            .iter()
            .find(|m| m.enabled)
            .or_else(|| spec.models.first())
        {
            return Some(ResolvedDecisionModel {
                model: ModelRef {
                    provider: spec.id.clone(),
                    model: first.id.clone(),
                },
                source: DecisionModelSource::Preset,
            });
        }
    }
    // A Decision model listed inside a regular OpenAI/Anthropic LLM provider.
    for spec in &providers.list {
        if let Some(first) = spec.models.iter().find(|m| m.enabled && m.decision) {
            return Some(ResolvedDecisionModel {
                model: ModelRef {
                    provider: spec.id.clone(),
                    model: first.id.clone(),
                },
                source: DecisionModelSource::Preset,
            });
        }
    }
    None
}

/// Sends a lightweight `noul` check to `POST {base_url}/v1/systemone` to test
/// protocol support, connectivity, and latency.
pub async fn probe(
    spec: &ProviderSpec,
    key: Option<String>,
    model: &str,
    timeout: Duration,
) -> DecisionProbeResult {
    let client = SystemOne::new(spec.clone(), key);
    let started = Instant::now();
    let result = tokio::time::timeout(timeout, client.noul(model, PROBE_STATE, PROBE_STATEMENT)).await;
    let latency_ms = started.elapsed().as_millis() as u64;
    match result {
        Ok(Outcome::Probability { probability, .. }) => DecisionProbeResult::SystemOne {
            probability,
            latency_ms,
        },
        Ok(Outcome::Absent) => DecisionProbeResult::ChatOnly { latency_ms },
        Ok(Outcome::Failed(error)) => DecisionProbeResult::Failed { error, latency_ms },
        Err(_) => DecisionProbeResult::Failed {
            error: format!("timed out after {} ms", timeout.as_millis()),
            latency_ms,
        },
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;
    use crate::provider::registry::Protocol;
    use crate::router::config::{DecisionModel, RoutingConfig};
    use crate::testutil::{json_server, TempDir};
    use crate::usage::unknown_model;

    fn providers_with_decision() -> Providers {
        Providers {
            polls: Default::default(),
            list: vec![
                ProviderSpec {
                    id: "gateway".into(),
                    display_name: "Gateway".into(),
                    protocol: Protocol::OpenAi,
                    base_url: "https://gate.example.com".into(),
                    headers: BTreeMap::new(),
                    models: vec![unknown_model("fast"), unknown_model("big")],
                    openrouter_routing: None,
            priority_paygo: false,
                },
                ProviderSpec {
                    id: DECISION_ID.into(),
                    display_name: "Decision".into(),
                    protocol: Protocol::OpenAi,
                    base_url: "http://localhost:11434".into(),
                    headers: BTreeMap::from([("authorization".to_string(), String::new())]),
                    models: vec![unknown_model("jev-2b"), unknown_model("qwen3:1.7b")],
                    openrouter_routing: None,
            priority_paygo: false,
                },
            ],
        }
    }

    #[test]
    fn missing_file_loads_defaults_and_round_trips() {
        let dir = TempDir::new();
        assert_eq!(load(dir.path()).unwrap(), DecisionConfig::default());

        let cfg = DecisionConfig {
            enabled: true,
            model: Some(ModelRef {
                provider: DECISION_ID.into(),
                model: "jev-2b".into(),
            }),
            review_threshold: 0.75,
            review_timeout_ms: 8_000,
            tool_timeout_ms: 20_000,
            enable_tool: false,
            allow_chat_fallback: false,
        };
        save(dir.path(), &cfg).unwrap();
        assert_eq!(load(dir.path()).unwrap(), cfg);
        assert!(!dir.path().join(format!("{FILE}.tmp")).exists());
    }

    #[test]
    fn partial_json_fills_missing_fields_with_defaults() {
        let dir = TempDir::new();
        dir.write(
            FILE,
            r#"{"model":{"provider":"decision","model":"jev-2b"}}"#,
        );
        let cfg = load(dir.path()).unwrap();
        assert!(cfg.enabled);
        assert_eq!(cfg.review_threshold, DEFAULT_REVIEW_THRESHOLD);
        assert_eq!(cfg.review_timeout_ms, DEFAULT_REVIEW_TIMEOUT_MS);
        assert_eq!(cfg.tool_timeout_ms, DEFAULT_TOOL_TIMEOUT_MS);
        assert!(cfg.enable_tool);
        assert!(cfg.allow_chat_fallback);
    }

    #[test]
    fn validation_rejects_out_of_bounds_values() {
        let bad_threshold = DecisionConfig {
            review_threshold: 1.5,
            ..DecisionConfig::default()
        };
        assert!(validate(&bad_threshold).is_err());

        let zero_timeout = DecisionConfig {
            review_timeout_ms: 0,
            ..DecisionConfig::default()
        };
        assert!(validate(&zero_timeout).is_err());

        let router_as_decision = DecisionConfig {
            model: Some(ModelRef {
                provider: ROUTER_ID.into(),
                model: "auto".into(),
            }),
            ..DecisionConfig::default()
        };
        assert!(validate(&router_as_decision).is_err());
    }

    #[test]
    fn resolution_prefers_explicit_then_router_then_preset() {
        let dir = TempDir::new();
        let providers = providers_with_decision();

        // 1. Preset fallback when neither decision.json nor routing.json exists.
        assert_eq!(
            resolve_model(dir.path(), &providers),
            Some(ResolvedDecisionModel {
                model: ModelRef {
                    provider: DECISION_ID.into(),
                    model: "jev-2b".into(),
                },
                source: DecisionModelSource::Preset,
            })
        );

        // 2. Router overrides preset when decision.json is automatic.
        routing_file::save(
            dir.path(),
            &RoutingConfig {
                name: "auto".into(),
                decision_model: DecisionModel {
                    model: ModelRef {
                        provider: "gateway".into(),
                        model: "fast".into(),
                    },
                    timeout_ms: 1000,
                },
                default: ModelRef {
                    provider: "gateway".into(),
                    model: "big".into(),
                },
                signals: vec![],
                decisions: vec![],
            },
        )
        .unwrap();
        assert_eq!(
            resolve_model(dir.path(), &providers),
            Some(ResolvedDecisionModel {
                model: ModelRef {
                    provider: "gateway".into(),
                    model: "fast".into(),
                },
                source: DecisionModelSource::Router,
            })
        );

        // 3. Explicit model in decision.json wins over router.
        save(
            dir.path(),
            &DecisionConfig {
                model: Some(ModelRef {
                    provider: DECISION_ID.into(),
                    model: "qwen3:1.7b".into(),
                }),
                ..DecisionConfig::default()
            },
        )
        .unwrap();
        assert_eq!(
            resolve_model(dir.path(), &providers),
            Some(ResolvedDecisionModel {
                model: ModelRef {
                    provider: DECISION_ID.into(),
                    model: "qwen3:1.7b".into(),
                },
                source: DecisionModelSource::Explicit,
            })
        );

        // 4. Disabled returns None even when models exist.
        save(
            dir.path(),
            &DecisionConfig {
                enabled: false,
                model: Some(ModelRef {
                    provider: DECISION_ID.into(),
                    model: "qwen3:1.7b".into(),
                }),
                ..DecisionConfig::default()
            },
        )
        .unwrap();
        assert_eq!(resolve_model(dir.path(), &providers), None);

        // 5. Missing explicit model returns None instead of silently picking another.
        save(
            dir.path(),
            &DecisionConfig {
                enabled: true,
                model: Some(ModelRef {
                    provider: DECISION_ID.into(),
                    model: "vanished".into(),
                }),
                ..DecisionConfig::default()
            },
        )
        .unwrap();
        assert_eq!(resolve_model(dir.path(), &providers), None);
    }

    #[tokio::test]
    async fn probe_reports_systemone_chat_only_and_failures() {
        let make_spec = |url: String| ProviderSpec {
            id: DECISION_ID.into(),
            display_name: "Decision".into(),
            protocol: Protocol::OpenAi,
            base_url: url,
            headers: BTreeMap::new(),
            models: vec![],
            openrouter_routing: None,
            priority_paygo: false,
        };

        let (ok_url, _) =
            json_server(200, r#"{"answers":{"q":{"type":"noul","noul":0.95}}}"#).await;
        match probe(&make_spec(ok_url), None, "jev", Duration::from_secs(5)).await {
            DecisionProbeResult::SystemOne { probability, .. } => {
                assert!((probability - 0.95).abs() < 1e-6);
            }
            other => panic!("expected SystemOne, got {other:?}"),
        }

        let (chat_url, _) = json_server(404, r#"{"error":"not found"}"#).await;
        assert!(matches!(
            probe(&make_spec(chat_url.clone()), None, "m", Duration::from_secs(5)).await,
            DecisionProbeResult::ChatOnly { .. }
        ));

        let (err_url, _) = json_server(400, r#"{"error":"not a decision model"}"#).await;
        assert!(matches!(
            probe(&make_spec(err_url), None, "m", Duration::from_secs(5)).await,
            DecisionProbeResult::Failed { .. }
        ));

        // A provider configured with Protocol::Decision never misreports a 404
        // on /v1/systemone as a chat-only server.
        let mut decision_proto_spec = make_spec(chat_url);
        decision_proto_spec.protocol = Protocol::Decision;
        assert!(matches!(
            probe(&decision_proto_spec, None, "m", Duration::from_secs(5)).await,
            DecisionProbeResult::Failed { .. }
        ));
    }

    #[test]
    fn automatic_resolution_finds_custom_decision_providers_and_mixed_decision_models() {
        let dir = TempDir::new();

        // Empty preset + custom Decision-protocol provider -> resolves custom provider.
        let custom = Providers {
            polls: Default::default(),
            list: vec![
                ProviderSpec {
                    id: DECISION_ID.into(),
                    display_name: "Decision".into(),
                    protocol: Protocol::Decision,
                    base_url: "http://localhost:11434".into(),
                    headers: BTreeMap::new(),
                    models: vec![],
                    openrouter_routing: None,
            priority_paygo: false,
                },
                ProviderSpec {
                    id: "jev-cloud".into(),
                    display_name: "Jev Cloud".into(),
                    protocol: Protocol::Decision,
                    base_url: "https://jev.example.com".into(),
                    headers: BTreeMap::new(),
                    models: vec![unknown_model("jev-2b")],
                    openrouter_routing: None,
            priority_paygo: false,
                },
            ],
        };
        assert_eq!(
            resolve_model(dir.path(), &custom),
            Some(ResolvedDecisionModel {
                model: ModelRef {
                    provider: "jev-cloud".into(),
                    model: "jev-2b".into(),
                },
                source: DecisionModelSource::Preset,
            })
        );

        // No Decision-protocol models, but an OpenAI provider has a model flagged as Decision.
        let mut flagged = unknown_model("jev-in-ollama");
        flagged.decision = true;
        let mixed = Providers {
            polls: Default::default(),
            list: vec![ProviderSpec {
                id: "ollama".into(),
                display_name: "Ollama".into(),
                protocol: Protocol::OpenAi,
                base_url: "http://localhost:11434".into(),
                headers: BTreeMap::new(),
                models: vec![unknown_model("qwen3-coder"), flagged],
                openrouter_routing: None,
            priority_paygo: false,
            }],
        };
        assert_eq!(
            resolve_model(dir.path(), &mixed),
            Some(ResolvedDecisionModel {
                model: ModelRef {
                    provider: "ollama".into(),
                    model: "jev-in-ollama".into(),
                },
                source: DecisionModelSource::Preset,
            })
        );
    }
}
