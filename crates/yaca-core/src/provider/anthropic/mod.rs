//! Provider on top of the Messages API.
//!
//! Not only `api.anthropic.com`: the address, headers and model list come in a
//! description (`registry::ProviderSpec`), so the same implementation talks to a
//! corporate proxy, OpenRouter, LiteLLM and anything else that serves
//! `/v1/messages` in the Anthropic shape.
//!
//! Building the body is in [`body`], parsing the stream is in [`events`], and the
//! HTTP code shared with the OpenAI shape is in [`super::http`].

mod body;
mod events;

use async_trait::async_trait;

use super::http;
use super::registry::ProviderSpec;
use super::{Provider, ProviderRequest, ProviderStream};
use crate::error::ProviderError;

pub struct AnthropicProvider {
    http: reqwest::Client,
    spec: ProviderSpec,
    key: Option<String>,
}

impl AnthropicProvider {
    /// The key is optional: the description may not ask for it at all — see
    /// `ProviderSpec::needs_key`.
    pub fn new(spec: ProviderSpec, key: Option<String>) -> Self {
        let http = reqwest::Client::builder()
            .connect_timeout(std::time::Duration::from_secs(30))
            .read_timeout(http::STREAM_IDLE_TIMEOUT)
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        AnthropicProvider {
            http,
            spec,
            key,
        }
    }

    /// Built-in Anthropic with a key. A short path for the CLI and tests.
    pub fn with_key(key: impl Into<String>) -> Self {
        Self::new(ProviderSpec::anthropic(), Some(key.into()))
    }
}

#[async_trait]
impl Provider for AnthropicProvider {
    fn name(&self) -> &str {
        &self.spec.id
    }

    async fn stream(&self, req: ProviderRequest) -> Result<ProviderStream, ProviderError> {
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

        let mut payload = body::build_body(&req);
        if let Some(provider) = openrouter_provider {
            payload["provider"] = provider;
        }

        let resp = self
            .http
            .post(self.spec.api("/messages"))
            .headers(headers)
            .json(&payload)
            .send()
            .await
            .map_err(http::network_error)?;

        let resp = http::check_status(resp, &self.spec, self.key.as_deref()).await?;
        Ok(http::pump(resp, events::Decoder::default()))
    }
}
