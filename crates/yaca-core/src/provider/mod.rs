//! Provider boundary.
//!
//! The core knows nothing about Anthropic or SSE. It sends [`ProviderRequest`]
//! and reads a stream of normalized [`ProviderEvent`]. §8 promises work with any
//! model, including weak local ones, so a second implementation will surely
//! appear, and the boundary is drawn now rather than when it is needed.

pub mod anthropic;
pub mod chatgpt_oauth;
pub mod cloud;
pub mod fallback;
mod http;
pub mod mock;
pub mod models;
pub mod openai;
pub mod openrouter;
pub mod registry;
pub mod responses;
pub mod sse;
pub mod systemone;
pub mod vertex_pacer;

use std::pin::Pin;
use std::sync::Arc;

use async_trait::async_trait;
use futures_util::Stream;

use crate::error::ProviderError;
use crate::event::StopReason;
use crate::intent::Effort;
use crate::message::Message;
use crate::usage::TokenCounts;

pub type ProviderStream = Pin<Box<dyn Stream<Item = Result<ProviderEvent, ProviderError>> + Send>>;

#[async_trait]
pub trait Provider: Send + Sync {
    fn name(&self) -> &str;

    async fn stream(&self, req: ProviderRequest) -> Result<ProviderStream, ProviderError>;

    /// Notifies a rate-limited provider (e.g. Google Vertex adaptive pacer)
    /// of the scheduled retry backoff so concurrent callers share one cooldown
    /// without double-sleeping the retrying task.
    fn on_rate_limit(&self, _backoff: std::time::Duration) {}
}

/// Provider built from its description.
///
/// The key is taken from the keychain under `spec.id` — and only if the description asks for it:
/// a gateway without authorization must not require a key it does not have
/// (see `ProviderSpec::needs_key`).
pub fn build(spec: registry::ProviderSpec) -> Arc<dyn Provider> {
    if spec.is_chatgpt_subscription() {
        if let Ok(dir) = registry::config_dir() {
            return Arc::new(responses::ResponsesProvider::chatgpt_oauth(spec, dir));
        }
    }
    let key = spec
        .needs_key()
        .then(|| crate::secrets::api_key(&spec.id).0)
        .flatten();
    build_with_key(spec, key)
}

/// The typed-decision client of a provider, with its key from the keychain as
/// for [`build`].
pub fn build_systemone(spec: registry::ProviderSpec) -> Arc<systemone::SystemOne> {
    let key = spec
        .needs_key()
        .then(|| crate::secrets::api_key(&spec.id).0)
        .flatten();
    Arc::new(systemone::SystemOne::new(spec, key))
}

/// The same with an explicit key: used by the CLI with a key from the environment, and by tests.
pub fn build_with_key(spec: registry::ProviderSpec, key: Option<String>) -> Arc<dyn Provider> {
    match spec.protocol {
        registry::Protocol::Anthropic => Arc::new(anthropic::AnthropicProvider::new(spec, key)),
        registry::Protocol::OpenAi => Arc::new(openai::OpenAiProvider::new(spec, key)),
        registry::Protocol::Decision => Arc::new(systemone::DecisionOnlyProvider::new(spec)),
    }
}

#[derive(Debug, Clone)]
pub struct ProviderRequest {
    pub model: String,
    pub system: String,
    pub messages: Vec<Message>,
    pub tools: Vec<ToolSchema>,
    pub max_tokens: u32,
    /// A validated model-specific depth. `None` leaves the provider's default intact.
    pub effort: Option<Effort>,
    /// Whether to ask for reasoning. The display is always `summarized`: §5.3 draws the text
    /// of the reasoning, and by default the API returns an empty one.
    pub thinking: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ToolSchema {
    pub name: String,
    pub description: String,
    pub input_schema: serde_json::Value,
}

/// Normalized stream event. The index is the position of the block in the response;
/// the provider must emit it monotonically, the core builds its assembly on that.
#[derive(Debug, Clone, PartialEq)]
pub enum ProviderEvent {
    /// Emitted by a routing provider before `MessageStart`: which model it chose for this request and why.
    Routed {
        /// The name of the matched decision; `None` when the default was used.
        route: Option<String>,
        provider: String,
        model: String,
        /// The names of the signals that were read to make the choice.
        matched: Vec<String>,
    },
    MessageStart {
        model: String,
        usage: TokenCounts,
    },
    BlockStart {
        index: u32,
        kind: BlockKind,
    },
    TextDelta {
        index: u32,
        text: String,
    },
    ThinkingDelta {
        index: u32,
        text: String,
    },
    SignatureDelta {
        index: u32,
        signature: String,
    },
    /// Tool arguments arrive as JSON chunks and are concatenated up to `BlockStop`.
    ToolInputDelta {
        index: u32,
        partial_json: String,
    },
    BlockStop {
        index: u32,
    },
    MessageDelta {
        stop_reason: Option<StopReason>,
        usage: TokenCounts,
    },
    /// Exact dollar cost reported by the provider for this response.
    Cost {
        usd: f64,
    },
    /// Actual upstream inference provider reported by a gateway (e.g. OpenRouter).
    InferenceProvider {
        provider: String,
    },
    /// Usage of a separate routing request; it does not occupy the main context.
    AsideUsage {
        usage: TokenCounts,
        pricing: crate::usage::Pricing,
        cost: Option<f64>,
    },
    MessageStop,
}

#[derive(Debug, Clone, PartialEq)]
pub enum BlockKind {
    Text,
    Thinking,
    RedactedThinking { data: String },
    ToolUse { id: String, name: String },
}
