//! Automatic model fallback wrapper over any [`Provider`].
//!
//! When enabled in `model-defaults.json`, wraps the session's primary provider
//! with an ordered list of user-chosen backup models across any configured
//! providers. If the active model fails with an eligible error (rate limit,
//! server/network error, timeout, missing/unavailable model, auth/billing
//! refusal), the request is adapted and forwarded to the next available model
//! in priority order, emitting [`ProviderEvent::Routed`] with
//! `route: Some("fallback")` so the feed reports the substitution and usage
//! billing uses the answering model's pricing.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use futures_util::stream::{self, StreamExt};

use crate::error::ProviderError;
use crate::message::{has_images, strip_thinking, without_images};
use crate::model_defaults::{FallbackConfig, ModelDefaults};
use crate::provider::registry::{ProviderSpec, Providers, DECISION_ID};
use crate::provider::{self, Provider, ProviderEvent, ProviderRequest, ProviderStream};
use crate::router::config::ModelRef;
use crate::router::ROUTER_ID;
use crate::session::SessionConfig;
use crate::usage::ModelInfo;

/// Route name emitted on [`ProviderEvent::Routed`] when a fallback model answers.
pub const FALLBACK_ROUTE: &str = "fallback";

/// How long a failed model stays cooled down before being tried ahead of
/// working backups again, so multi-step tool loops in the same turn do not
/// hammer a rate-limited or down endpoint on every step.
const DEFAULT_COOLDOWN: Duration = Duration::from_secs(60);

/// One resolved backup model and its provider backend.
pub struct FallbackTarget {
    pub model: ModelRef,
    pub info: ModelInfo,
    pub backend: Arc<dyn Provider>,
}

type ModelKey = (String, String);
type CooldownMap = HashMap<ModelKey, (Instant, String)>;

/// Wraps a primary [`Provider`] with prioritized backup models.
pub struct FallbackProvider {
    primary: Arc<dyn Provider>,
    primary_id: String,
    targets: Vec<FallbackTarget>,
    cooldown: Duration,
    /// Failed `(provider, model)` pairs with their cooldown deadline and error code.
    cooled_until: Arc<Mutex<CooldownMap>>,
    blind_targets: Mutex<HashSet<usize>>,
}

impl FallbackProvider {
    pub fn new(primary: Arc<dyn Provider>, targets: Vec<FallbackTarget>) -> Self {
        Self::with_cooldown(primary, targets, DEFAULT_COOLDOWN)
    }

    pub fn with_cooldown(
        primary: Arc<dyn Provider>,
        targets: Vec<FallbackTarget>,
        cooldown: Duration,
    ) -> Self {
        let primary_id = primary.name().to_string();
        Self {
            primary,
            primary_id,
            targets,
            cooldown,
            cooled_until: Arc::new(Mutex::new(HashMap::new())),
            blind_targets: Mutex::new(HashSet::new()),
        }
    }

    fn cooling_reason(&self, key: &(String, String), now: Instant) -> Option<String> {
        let mut map = self
            .cooled_until
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        match map.get(key) {
            Some((until, reason)) if *until > now => Some(reason.clone()),
            Some(_) => {
                map.remove(key);
                None
            }
            None => None,
        }
    }

    fn mark_cooling(&self, key: (String, String), reason: String) {
        if self.cooldown.is_zero() {
            return;
        }
        let until = Instant::now() + self.cooldown;
        self.cooled_until
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(key, (until, reason));
    }

    fn clear_cooling(&self, key: &(String, String)) {
        self.cooled_until
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(key);
    }

    fn observe_stream(&self, key: (String, String), stream: ProviderStream) -> ProviderStream {
        let cooled = Arc::clone(&self.cooled_until);
        let cooldown = self.cooldown;
        Box::pin(stream.map(move |item| {
            if let Err(err) = &item {
                if !cooldown.is_zero() && should_fallback(err, false) {
                    cooled
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .insert(key.clone(), (Instant::now() + cooldown, err.code()));
                }
            }
            item
        }))
    }

    async fn send_target(
        &self,
        index: usize,
        mut req: ProviderRequest,
        reason: String,
    ) -> Result<ProviderStream, ProviderError> {
        let target = &self.targets[index];
        // Reasoning signatures belong to the model/provider that produced them;
        // replaying them to a backup model causes HTTP 400 rejections.
        strip_thinking(&mut req.messages);
        let target_blind = !target.info.supports_images
            || self
                .blind_targets
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .contains(&index);
        if target_blind {
            req.messages = without_images(&req.messages);
        }
        let had_images = !target_blind && has_images(&req.messages);
        let forwarded = ProviderRequest {
            model: target.model.model.clone(),
            system: req.system,
            messages: req.messages,
            tools: req.tools,
            max_tokens: req.max_tokens.min(target.info.max_output),
            effort: req
                .effort
                .and_then(|effort| target.info.request_effort(effort)),
            thinking: req.thinking && target.info.supports_thinking,
        };
        let retry_template = had_images.then(|| forwarded.clone());
        let inner = match target.backend.stream(forwarded).await {
            Ok(stream) => stream,
            Err(refused) if refused.is_unacceptable() => {
                if let Some(mut blind) = retry_template {
                    blind.messages = without_images(&blind.messages);
                    match target.backend.stream(blind).await {
                        Ok(stream) => {
                            self.blind_targets
                                .lock()
                                .unwrap_or_else(PoisonError::into_inner)
                                .insert(index);
                            stream
                        }
                        Err(_) => return Err(refused),
                    }
                } else {
                    return Err(refused);
                }
            }
            Err(err) => return Err(err),
        };
        let key = (target.model.provider.clone(), target.model.model.clone());
        let inner = self.observe_stream(key, inner);
        let routed = ProviderEvent::Routed {
            route: Some(FALLBACK_ROUTE.into()),
            provider: target.model.provider.clone(),
            model: target.model.model.clone(),
            matched: vec![reason],
        };
        Ok(Box::pin(
            stream::iter([Ok::<_, ProviderError>(routed)]).chain(inner),
        ))
    }
}

/// Whether `err` should trigger switching to the next configured fallback model.
///
/// Context overflow is left to the session's auto-compaction path, image-bearing
/// 400/415/422 errors are left to `session::vision` to retry without images on
/// the primary first, and explicit cancellation stops immediately.
fn should_fallback(err: &ProviderError, request_has_images: bool) -> bool {
    if err.is_context_overflow() {
        return false;
    }
    if request_has_images && err.is_unacceptable() {
        return false;
    }
    if matches!(err, ProviderError::Network(msg) if msg == "cancelled") {
        return false;
    }
    true
}

#[derive(Clone, Copy)]
enum Candidate {
    Primary,
    Target(usize),
}

#[async_trait]
impl Provider for FallbackProvider {
    fn name(&self) -> &str {
        self.primary.name()
    }

    async fn stream(&self, req: ProviderRequest) -> Result<ProviderStream, ProviderError> {
        let primary_key = (self.primary_id.clone(), req.model.clone());
        let req_has_images = has_images(&req.messages);
        let now = Instant::now();

        let mut ready = Vec::with_capacity(self.targets.len() + 1);
        let mut cooling = Vec::new();
        let mut reason = String::from("fallback");

        if let Some(prev_reason) = self.cooling_reason(&primary_key, now) {
            reason = prev_reason;
            cooling.push((Candidate::Primary, primary_key.clone()));
        } else {
            ready.push((Candidate::Primary, primary_key.clone()));
        }
        for (idx, target) in self.targets.iter().enumerate() {
            let key = (target.model.provider.clone(), target.model.model.clone());
            if key == primary_key {
                continue;
            }
            if self.cooling_reason(&key, now).is_some() {
                cooling.push((Candidate::Target(idx), key));
            } else {
                ready.push((Candidate::Target(idx), key));
            }
        }

        // Try non-cooling candidates first; if all fail (or every candidate was
        // cooling), try the cooling ones too so a stale cooldown never blocks a
        // retry when models have recovered.
        let ordered = ready.into_iter().chain(cooling);
        let mut first_err: Option<ProviderError> = None;

        for (candidate, key) in ordered {
            let outcome = match candidate {
                Candidate::Primary => self.primary.stream(req.clone()).await.map(|s| {
                    self.clear_cooling(&key);
                    self.observe_stream(key.clone(), s)
                }),
                Candidate::Target(idx) => self
                    .send_target(idx, req.clone(), reason.clone())
                    .await
                    .inspect(|_| self.clear_cooling(&key)),
            };
            match outcome {
                Ok(stream) => return Ok(stream),
                Err(err) => {
                    if matches!(candidate, Candidate::Primary)
                        && !should_fallback(&err, req_has_images)
                    {
                        return Err(err);
                    }
                    if !should_fallback(&err, false) {
                        return Err(err);
                    }
                    let code = err.code();
                    if first_err.is_none() {
                        reason = code.clone();
                        first_err = Some(err);
                    }
                    self.mark_cooling(key, code);
                }
            }
        }

        Err(first_err.unwrap_or_else(|| {
            ProviderError::Config("no available model in fallback chain".into())
        }))
    }
}

/// Wraps `primary` with configured fallback models from `model-defaults.json`,
/// appending their `ModelInfo` entries to `config.models` so usage pricing
/// reflects whichever model answered.
pub fn attach(
    config_dir: &Path,
    providers: &Providers,
    config: &mut SessionConfig,
    primary: Arc<dyn Provider>,
) -> Arc<dyn Provider> {
    let Ok(defaults) = ModelDefaults::load(config_dir) else {
        return primary;
    };
    attach_from_config(&defaults.fallback, providers, config, primary)
}

/// Same as [`attach`] using an already loaded [`FallbackConfig`].
pub fn attach_from_config(
    cfg: &FallbackConfig,
    providers: &Providers,
    config: &mut SessionConfig,
    primary: Arc<dyn Provider>,
) -> Arc<dyn Provider> {
    attach_with(cfg, providers, config, primary, |spec| {
        provider::build(spec.clone())
    })
}

/// Same as [`attach_from_config`] with a caller-supplied backend builder so
/// tests never touch the OS keychain.
pub fn attach_with(
    cfg: &FallbackConfig,
    providers: &Providers,
    config: &mut SessionConfig,
    primary: Arc<dyn Provider>,
    build: impl Fn(&ProviderSpec) -> Arc<dyn Provider>,
) -> Arc<dyn Provider> {
    if !cfg.enabled || cfg.models.is_empty() {
        return primary;
    }

    let mut backends: BTreeMap<String, Arc<dyn Provider>> = BTreeMap::new();
    let mut seen: HashSet<(String, String)> = HashSet::new();
    let mut targets = Vec::new();

    for entry in &cfg.models {
        if entry.provider == ROUTER_ID || entry.provider == DECISION_ID {
            continue;
        }
        let key = (entry.provider.clone(), entry.model.clone());
        if !seen.insert(key) {
            continue;
        }
        let Some(spec) = providers.get(&entry.provider) else {
            continue;
        };
        if spec.protocol.is_decision() {
            continue;
        }
        let Some(mut info) = spec
            .model(&entry.model)
            .filter(|m| m.enabled && !m.decision)
            .cloned()
        else {
            continue;
        };
        info.provider_id = spec.id.clone();

        let backend = if spec.id == primary.name() {
            Arc::clone(&primary)
        } else if let Some(existing) = backends.get(&spec.id) {
            Arc::clone(existing)
        } else {
            let built = build(spec);
            backends.insert(spec.id.clone(), Arc::clone(&built));
            built
        };

        let listed = config
            .models
            .iter()
            .any(|m| m.id == info.id && m.provider_id == info.provider_id);
        if !listed {
            config.models.push(info.clone());
        }

        targets.push(FallbackTarget {
            model: entry.clone(),
            info,
            backend,
        });
    }

    if targets.is_empty() {
        return primary;
    }

    Arc::new(FallbackProvider::new(primary, targets))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::StopReason;
    use crate::intent::Effort;
    use crate::message::{ContentBlock, Message};
    use crate::provider::mock::MockProvider;
    use crate::provider::registry::Protocol;
    use crate::provider::BlockKind;
    use crate::reasoning::ReasoningCapabilities;
    use crate::usage::{ContextSource, Pricing, TokenCounts};
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct ScriptedProvider {
        id: String,
        results: Mutex<Vec<Result<Vec<Result<ProviderEvent, ProviderError>>, ProviderError>>>,
        seen: Mutex<Vec<ProviderRequest>>,
        calls: AtomicUsize,
    }

    impl ScriptedProvider {
        fn new(
            id: &str,
            results: Vec<Result<Vec<Result<ProviderEvent, ProviderError>>, ProviderError>>,
        ) -> Arc<Self> {
            Arc::new(Self {
                id: id.into(),
                results: Mutex::new(results),
                seen: Mutex::new(Vec::new()),
                calls: AtomicUsize::new(0),
            })
        }

        fn calls(&self) -> usize {
            self.calls.load(Ordering::SeqCst)
        }

        fn last_request(&self) -> Option<ProviderRequest> {
            self.seen.lock().unwrap().last().cloned()
        }
    }

    #[async_trait]
    impl Provider for ScriptedProvider {
        fn name(&self) -> &str {
            &self.id
        }

        async fn stream(&self, req: ProviderRequest) -> Result<ProviderStream, ProviderError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            self.seen.lock().unwrap().push(req);
            let next = {
                let mut guard = self.results.lock().unwrap();
                if guard.is_empty() {
                    return Err(ProviderError::Network("no scripted response".into()));
                }
                guard.remove(0)
            };
            next.map(|events| Box::pin(stream::iter(events)) as ProviderStream)
        }
    }

    fn text_events(model: &str, text: &str) -> Vec<Result<ProviderEvent, ProviderError>> {
        vec![
            Ok(ProviderEvent::MessageStart {
                model: model.into(),
                usage: TokenCounts::default(),
            }),
            Ok(ProviderEvent::BlockStart {
                index: 0,
                kind: BlockKind::Text,
            }),
            Ok(ProviderEvent::TextDelta {
                index: 0,
                text: text.into(),
            }),
            Ok(ProviderEvent::BlockStop { index: 0 }),
            Ok(ProviderEvent::MessageDelta {
                stop_reason: Some(StopReason::EndTurn),
                usage: TokenCounts::default(),
            }),
            Ok(ProviderEvent::MessageStop),
        ]
    }

    fn model_info(provider: &str, id: &str, max_output: u32, thinking: bool) -> ModelInfo {
        ModelInfo {
            id: id.into(),
            provider_id: provider.into(),
            display_name: id.into(),
            context_max: 128_000,
            context_source: ContextSource::ProviderReported,
            max_output,
            pricing: Pricing {
                input: 1.0,
                output: 2.0,
                cache_read: None,
                cache_write: None,
            },
            supports_effort: false,
            reasoning: None,
            supports_thinking: thinking,
            supports_images: true,
            pricing_by_hand: false,
            by_hand: false,
            fetched: None,
            overrides: None,
            enabled: true,
            supported_parameters: None,
            input_modalities: None,
            expiration_date: None,
            cache_read: None,
            cache_write: None,
            decision: false,
            field_sources: None,
            openrouter_routing: None,
        }
    }

    fn sample_req(model: &str) -> ProviderRequest {
        ProviderRequest {
            model: model.into(),
            system: "sys".into(),
            messages: vec![
                Message::user_text("hi"),
                Message::assistant(vec![
                    ContentBlock::Thinking {
                        thinking: "secret".into(),
                        signature: Some("sig".into()),
                    },
                    ContentBlock::Text {
                        text: "hello".into(),
                    },
                ]),
                Message::user_text("next"),
            ],
            tools: vec![],
            max_tokens: 32_000,
            effort: Some(Effort::High),
            thinking: true,
        }
    }

    #[tokio::test]
    async fn falls_back_on_rate_limit_and_adapts_request() {
        let primary = ScriptedProvider::new(
            "anthropic",
            vec![Err(ProviderError::Http {
                status: 429,
                message: "rate limited".into(),
                retry_after_s: Some(30),
            })],
        );
        let backup = ScriptedProvider::new(
            "openai",
            vec![Ok(text_events("gpt-4o", "answered by backup"))],
        );
        let target = FallbackTarget {
            model: ModelRef {
                provider: "openai".into(),
                model: "gpt-4o".into(),
            },
            info: model_info("openai", "gpt-4o", 4096, false),
            backend: backup.clone(),
        };
        let fallback = FallbackProvider::new(primary.clone(), vec![target]);

        let events: Vec<_> = fallback
            .stream(sample_req("claude-sonnet"))
            .await
            .unwrap()
            .collect()
            .await;

        assert_eq!(primary.calls(), 1);
        assert_eq!(backup.calls(), 1);
        assert!(matches!(
            &events[0],
            Ok(ProviderEvent::Routed { route, provider, model, matched })
                if route.as_deref() == Some(FALLBACK_ROUTE)
                    && provider == "openai"
                    && model == "gpt-4o"
                    && matched == &vec!["http_429".to_string()]
        ));

        let sent = backup.last_request().unwrap();
        assert_eq!(sent.model, "gpt-4o");
        assert_eq!(sent.max_tokens, 4096);
        assert_eq!(sent.effort, None);
        assert!(!sent.thinking);
        assert!(sent.messages.iter().all(|m| {
            m.content
                .iter()
                .all(|b| !matches!(b, ContentBlock::Thinking { .. }))
        }));
    }

    #[tokio::test]
    async fn skips_same_model_and_tries_next_backup_in_order() {
        let primary = ScriptedProvider::new(
            "p1",
            vec![Err(ProviderError::Http {
                status: 503,
                message: "overloaded".into(),
                retry_after_s: None,
            })],
        );
        let backup1 = ScriptedProvider::new(
            "p2",
            vec![Err(ProviderError::Network("timeout".into()))],
        );
        let backup2 = ScriptedProvider::new("p3", vec![Ok(text_events("m3", "ok"))]);

        let fallback = FallbackProvider::new(
            primary.clone(),
            vec![
                FallbackTarget {
                    model: ModelRef {
                        provider: "p1".into(),
                        model: "m1".into(),
                    },
                    info: model_info("p1", "m1", 8192, false),
                    backend: primary.clone(),
                },
                FallbackTarget {
                    model: ModelRef {
                        provider: "p2".into(),
                        model: "m2".into(),
                    },
                    info: model_info("p2", "m2", 8192, false),
                    backend: backup1.clone(),
                },
                FallbackTarget {
                    model: ModelRef {
                        provider: "p3".into(),
                        model: "m3".into(),
                    },
                    info: model_info("p3", "m3", 8192, false),
                    backend: backup2.clone(),
                },
            ],
        );

        let events: Vec<_> = fallback
            .stream(sample_req("m1"))
            .await
            .unwrap()
            .collect()
            .await;

        // Primary was not retried via the matching target entry.
        assert_eq!(primary.calls(), 1);
        assert_eq!(backup1.calls(), 1);
        assert_eq!(backup2.calls(), 1);
        assert!(matches!(
            &events[0],
            Ok(ProviderEvent::Routed { provider, model, .. })
                if provider == "p3" && model == "m3"
        ));
    }

    #[tokio::test]
    async fn does_not_fall_back_on_context_overflow() {
        let primary = ScriptedProvider::new(
            "anthropic",
            vec![Err(ProviderError::Http {
                status: 400,
                message: "prompt is too long: 210000 tokens".into(),
                retry_after_s: None,
            })],
        );
        let backup = ScriptedProvider::new("openai", vec![Ok(text_events("gpt-4o", "nope"))]);
        let fallback = FallbackProvider::new(
            primary.clone(),
            vec![FallbackTarget {
                model: ModelRef {
                    provider: "openai".into(),
                    model: "gpt-4o".into(),
                },
                info: model_info("openai", "gpt-4o", 4096, false),
                backend: backup.clone(),
            }],
        );

        let err = fallback.stream(sample_req("claude")).await.err().unwrap();
        assert!(err.is_context_overflow());
        assert_eq!(backup.calls(), 0);
    }

    #[tokio::test]
    async fn cools_down_failed_primary_across_steps() {
        let primary = ScriptedProvider::new(
            "anthropic",
            vec![Err(ProviderError::Http {
                status: 429,
                message: "rate limited".into(),
                retry_after_s: None,
            })],
        );
        let backup = ScriptedProvider::new(
            "openai",
            vec![
                Ok(text_events("gpt-4o", "step 1")),
                Ok(text_events("gpt-4o", "step 2")),
            ],
        );
        let fallback = FallbackProvider::new(
            primary.clone(),
            vec![FallbackTarget {
                model: ModelRef {
                    provider: "openai".into(),
                    model: "gpt-4o".into(),
                },
                info: model_info("openai", "gpt-4o", 4096, false),
                backend: backup.clone(),
            }],
        );

        let _ = fallback.stream(sample_req("claude")).await.unwrap();
        let _ = fallback.stream(sample_req("claude")).await.unwrap();

        assert_eq!(primary.calls(), 1, "primary should stay in cooldown for step 2");
        assert_eq!(backup.calls(), 2);
    }

    #[test]
    fn attach_filters_disabled_and_missing_models_and_appends_pricing() {
        let mut enabled_model = model_info("openai", "gpt-4o", 16_384, false);
        enabled_model.reasoning = Some(ReasoningCapabilities {
            supported_efforts: Some(vec![Effort::Low, Effort::Medium]),
            default_effort: None,
            default_enabled: None,
            mandatory: false,
            supports_max_tokens: false,
        });
        let mut disabled_model = model_info("openai", "gpt-disabled", 4096, false);
        disabled_model.enabled = false;

        let providers = Providers {
            list: vec![ProviderSpec {
                id: "openai".into(),
                display_name: "OpenAI".into(),
                protocol: Protocol::OpenAi,
                base_url: "https://api.openai.com/v1".into(),
                headers: BTreeMap::new(),
                models: vec![enabled_model.clone(), disabled_model],
                openrouter_routing: None,
            priority_paygo: false,
            }],
            polls: BTreeMap::new(),
        };

        let cfg = FallbackConfig {
            enabled: true,
            models: vec![
                ModelRef {
                    provider: "missing".into(),
                    model: "x".into(),
                },
                ModelRef {
                    provider: "openai".into(),
                    model: "gpt-disabled".into(),
                },
                ModelRef {
                    provider: "openai".into(),
                    model: "gpt-4o".into(),
                },
                ModelRef {
                    provider: "openai".into(),
                    model: "gpt-4o".into(),
                },
            ],
        };

        let dir = crate::testutil::TempDir::new();
        let mut session_cfg = SessionConfig::new(dir.path());
        session_cfg.models.clear();
        let primary: Arc<dyn Provider> = Arc::new(MockProvider::new(vec![]));
        let wrapped = attach_with(&cfg, &providers, &mut session_cfg, primary, |_| {
            Arc::new(MockProvider::new(vec![]))
        });

        assert_eq!(wrapped.name(), "mock");
        assert_eq!(session_cfg.models.len(), 1);
        assert_eq!(session_cfg.models[0].id, "gpt-4o");
        assert_eq!(session_cfg.models[0].provider_id, "openai");
    }
}
