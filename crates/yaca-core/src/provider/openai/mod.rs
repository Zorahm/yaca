//! Provider on top of Chat Completions.
//!
//! The shape served by Ollama, LM Studio, vLLM, OpenAI itself, Groq, Together,
//! DeepSeek and OpenRouter. It differs from the Messages API not only in the body: here
//! there are no block indexes and no explicit end of the message, so parsing the stream
//! keeps state — see [`events`].
//!
//! This shape has no reasoning signature or prompt cache controls. DeepSeek's
//! API uses unsigned reasoning text and requires it back when tools are enabled.
//!
//! One thing the provider tells us about itself — which field it takes the response
//! ceiling in. See [`OpenAiProvider::stream`].

mod body;
mod events;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use async_trait::async_trait;

use super::cloud;
use super::http;
use super::registry::ProviderSpec;
use super::vertex_pacer::{self, PermitStream, VertexPacer};
use super::{Provider, ProviderRequest, ProviderStream};
use crate::error::ProviderError;
use body::MaxField;

pub struct OpenAiProvider {
    http: reqwest::Client,
    spec: ProviderSpec,
    key: Option<String>,
    deepseek: bool,
    cloud_kind: Option<cloud::RequestKind>,
    /// Shared adaptive rate pacer — populated ONLY for Google Vertex endpoints.
    vertex_pacer: Option<Arc<VertexPacer>>,
    /// Whether the provider asked for `max_completion_tokens` instead of `max_tokens`.
    ///
    /// It lives on the provider, not in the description: this is a property of the model, not of
    /// the address — one and the same gateway serves both kinds. It does not outlive
    /// the session, and that is right: the next launch asks again and finds out if
    /// the model has changed.
    completion_tokens: AtomicBool,
}

impl OpenAiProvider {
    /// The key is optional: a local gateway usually does not ask for it, and
    /// requiring it would keep Yaca from reaching Ollama on the same machine.
    pub fn new(spec: ProviderSpec, key: Option<String>) -> Self {
        let deepseek = reqwest::Url::parse(&spec.base_url)
            .is_ok_and(|url| url.scheme() == "https" && url.host_str() == Some("api.deepseek.com"));
        let http = reqwest::Client::builder()
            .connect_timeout(std::time::Duration::from_secs(30))
            .read_timeout(http::STREAM_IDLE_TIMEOUT)
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        let cloud_kind = cloud::request_kind(&spec);
        let vertex_pacer =
            vertex_pacer::is_vertex_provider(&spec).then(|| vertex_pacer::pacer_for(&spec));
        OpenAiProvider {
            http,
            spec,
            key,
            deepseek,
            cloud_kind,
            vertex_pacer,
            completion_tokens: AtomicBool::new(false),
        }
    }

    fn max_field(&self) -> MaxField {
        if self.completion_tokens.load(Ordering::Relaxed) {
            MaxField::MaxCompletionTokens
        } else {
            MaxField::MaxTokens
        }
    }

    async fn post(
        &self,
        req: &ProviderRequest,
        max_field: MaxField,
    ) -> Result<ProviderStream, ProviderError> {
        let headers = http::header_map(&self.spec, self.key.as_deref())?;

        let openrouter_provider = if super::openrouter::is_openrouter_spec(&self.spec) {
            let model_routing = self
                .spec
                .model(&req.model)
                .and_then(|m| m.openrouter_routing.as_ref());
            super::openrouter::build_provider_param(
                self.spec.openrouter_routing.as_ref(),
                model_routing,
            )
        } else {
            None
        };

        let permit = match &self.vertex_pacer {
            Some(pacer) => Some(pacer.acquire(None).await?),
            None => None,
        };

        let resp = self
            .http
            .post(self.spec.api("/chat/completions"))
            .headers(headers)
            .json(&body::build_body(
                req,
                max_field,
                self.deepseek,
                self.cloud_kind.as_ref(),
                openrouter_provider,
            ))
            .send()
            .await
            .map_err(http::network_error)?;

        let resp = match http::check_status(resp, &self.spec, self.key.as_deref()).await {
            Ok(resp) => resp,
            Err(err) => {
                // Always drop the concurrency permit before returning so a retry
                // wait never holds a slot.
                drop(permit);
                return Err(err);
            }
        };
        if let Some(pacer) = &self.vertex_pacer {
            pacer.on_success();
        }
        let stream = http::pump(resp, events::Decoder::default());
        Ok(match permit {
            Some(permit) => Box::pin(PermitStream::new(stream, permit)),
            None => stream,
        })
    }
}

/// Refusal in which the provider itself named the field it wants instead of ours.
///
/// OpenAI's text is unambiguous: `Unsupported parameter: 'max_tokens' is not
/// supported with this model. Use 'max_completion_tokens' instead.` Only the
/// mention of the name is checked, not the code and not the model: guessing from
/// the model name is a list that goes stale by the next release.
fn asks_for_completion_tokens(err: &ProviderError) -> bool {
    matches!(
        err,
        ProviderError::Http { status: 400, message, .. } if message.contains("max_completion_tokens")
    )
}

#[async_trait]
impl Provider for OpenAiProvider {
    fn name(&self) -> &str {
        &self.spec.id
    }

    /// The request, and if needed a second one.
    ///
    /// The response ceiling is called `max_tokens` almost everywhere and
    /// `max_completion_tokens` on newer OpenAI models. Sending both is not possible,
    /// and guessing from the address or the model name would mean keeping a list
    /// that goes stale. So we ask the usual way, and if the provider refused and
    /// named another field in the refusal, we ask again with that field and remember
    /// it for the session. A turn costs one extra attempt, once — not a setting the
    /// human has to guess.
    async fn stream(&self, req: ProviderRequest) -> Result<ProviderStream, ProviderError> {
        let field = self.max_field();
        match self.post(&req, field).await {
            Err(e) if field == MaxField::MaxTokens && asks_for_completion_tokens(&e) => {
                self.completion_tokens.store(true, Ordering::Relaxed);
                self.post(&req, MaxField::MaxCompletionTokens).await
            }
            other => other,
        }
    }

    fn on_rate_limit(&self, backoff: std::time::Duration) {
        if let Some(pacer) = &self.vertex_pacer {
            pacer.on_rate_limit(backoff);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deepseek_replay_follows_the_endpoint_not_the_provider_id() {
        let mut spec = ProviderSpec::openai();
        spec.base_url = "https://api.deepseek.com/v1/".into();
        assert!(OpenAiProvider::new(spec.clone(), None).deepseek);

        spec.id = "deepseek".into();
        spec.base_url = "https://api.deepseek.com.example.org/v1".into();
        assert!(!OpenAiProvider::new(spec, None).deepseek);
    }

    fn http(status: u16, message: &str) -> ProviderError {
        ProviderError::Http {
            status,
            message: message.into(),
            retry_after_s: None,
        }
    }

    #[test]
    fn a_refusal_naming_the_field_is_recognised() {
        assert!(asks_for_completion_tokens(&http(
            400,
            "Unsupported parameter: 'max_tokens' is not supported with this \
             model. Use 'max_completion_tokens' instead."
        )));
    }

    #[test]
    fn other_refusals_do_not_count_as_a_request_to_ask_again() {
        // A different reason for the same code — there is nothing to ask again with.
        assert!(!asks_for_completion_tokens(&http(
            400,
            "model `gpt-nope` does not exist"
        )));
        // The same text, but not a 400: a 429 is cured by waiting, not by a field.
        assert!(!asks_for_completion_tokens(&http(
            429,
            "max_completion_tokens"
        )));
        assert!(!asks_for_completion_tokens(&ProviderError::Network(
            "max_completion_tokens".into()
        )));
    }
}
