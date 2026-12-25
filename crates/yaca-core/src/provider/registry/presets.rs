//! The providers Yaca ships with (§10): an address and a wire shape each,
//! waiting only for a key.
//!
//! There used to be two, one per wire shape, on the grounds that a third would
//! be a name and not a shape. That was true of the core and wrong for the
//! person: typing `https://generativelanguage.googleapis.com/v1beta/openai`
//! from memory is exactly the work a preset exists to remove.
//!
//! None of them carries a model list. A preset is not configured until its
//! address answered (see the module note in [`super`]), and the answer arrives
//! the moment a key is stored — [`crate::provider::models::refresh`].

use std::collections::BTreeMap;

use super::{Protocol, ProviderSpec};
use crate::provider::cloud;

pub const OPENAI_ID: &str = "openai";
pub const CHATGPT_ID: &str = "chatgpt";
pub const ANTHROPIC_ID: &str = "anthropic";
/// The place of the small model that answers the router's questions. Not a
/// service of its own: an address to be filled in with whatever serves that
/// model, a local server or a cloud one.
pub const DECISION_ID: &str = "decision";
pub use cloud::{GOOGLE_VERTEX_ID, YANDEX_AI_STUDIO_ID};

enum DefaultHeaders {
    None,
    /// A server that never asks for a key (`authorization` overridden to empty).
    Keyless,
    VertexApiKey,
    YandexApiKey,
}

struct Preset {
    id: &'static str,
    display_name: &'static str,
    protocol: Protocol,
    /// With the version segment where the provider's own path has one that is
    /// not `/v1` — see [`ProviderSpec::api`].
    base_url: &'static str,
    headers: DefaultHeaders,
}

/// In the order the panel lists them on a first launch.
const PRESETS: &[Preset] = &[
    Preset {
        id: OPENAI_ID,
        display_name: "OpenAI",
        protocol: Protocol::OpenAi,
        base_url: "https://api.openai.com",
        headers: DefaultHeaders::None,
    },
    Preset {
        // Sign in with ChatGPT (ChatGPT plan usage): authenticates via OAuth
        // bearer token from the system keychain, never via an API key.
        id: CHATGPT_ID,
        display_name: "ChatGPT",
        protocol: Protocol::OpenAi,
        base_url: "https://api.openai.com",
        headers: DefaultHeaders::Keyless,
    },
    Preset {
        id: ANTHROPIC_ID,
        display_name: "Anthropic",
        protocol: Protocol::Anthropic,
        base_url: "https://api.anthropic.com",
        headers: DefaultHeaders::None,
    },
    Preset {
        id: "google",
        display_name: "Google AI Studio",
        protocol: Protocol::OpenAi,
        base_url: "https://generativelanguage.googleapis.com/v1beta/openai",
        headers: DefaultHeaders::None,
    },
    Preset {
        id: "openrouter",
        display_name: "OpenRouter",
        protocol: Protocol::OpenAi,
        base_url: "https://openrouter.ai/api",
        headers: DefaultHeaders::None,
    },
    Preset {
        id: "deepseek",
        display_name: "DeepSeek",
        protocol: Protocol::OpenAi,
        base_url: "https://api.deepseek.com",
        headers: DefaultHeaders::None,
    },
    Preset {
        // The coding plan has its own address; the pay-as-you-go one
        // (`/api/paas/v4`) refuses a coding-plan key.
        id: "zai",
        display_name: "z.ai (coding plan)",
        protocol: Protocol::OpenAi,
        base_url: "https://api.z.ai/api/coding/paas/v4",
        headers: DefaultHeaders::None,
    },
    Preset {
        // Ollama's address, where a small local model most often is. Changed
        // in the provider form to a llama.cpp, jev-style, or vLLM server, or
        // to a cloud one; the router and safety reviewer ask its models.
        id: DECISION_ID,
        display_name: "Decision",
        protocol: Protocol::Decision,
        base_url: "http://localhost:11434",
        headers: DefaultHeaders::Keyless,
    },
    Preset {
        id: GOOGLE_VERTEX_ID,
        display_name: "Google Vertex",
        protocol: Protocol::OpenAi,
        base_url: cloud::VERTEX_DEFAULT_BASE_URL,
        headers: DefaultHeaders::VertexApiKey,
    },
    Preset {
        id: YANDEX_AI_STUDIO_ID,
        display_name: "Yandex AI Studio",
        protocol: Protocol::OpenAi,
        base_url: cloud::YANDEX_PAYG_BASE_URL,
        headers: DefaultHeaders::YandexApiKey,
    },
];

/// Is this one of the presets? They stay in the list: a delete that the next
/// load undoes is a button lying about what it did (§0).
pub fn is_preset(id: &str) -> bool {
    PRESETS.iter().any(|p| p.id == id)
}

/// Whether `base_url` points to the host of a built-in official cloud preset.
pub fn is_official_url(base_url: &str) -> bool {
    if cloud::is_official_cloud_url(base_url) {
        return true;
    }
    let Some(host) = host_of(base_url) else {
        return false;
    };
    PRESETS
        .iter()
        .filter(|p| !matches!(p.headers, DefaultHeaders::Keyless))
        .any(|p| host_of(p.base_url).as_deref() == Some(host.as_str()))
}

fn host_of(url: &str) -> Option<String> {
    let after_scheme = url.split_once("://").map_or(url, |(_, rest)| rest);
    let authority = after_scheme.split(['/', '?', '#']).next()?;
    let host = authority
        .rsplit('@')
        .next()?
        .split(':')
        .next()?
        .trim()
        .trim_end_matches('.');
    let host = host.to_ascii_lowercase();
    (host.contains('.') && !host.contains('{')).then_some(host)
}

/// Every preset, without models.
pub(super) fn all() -> Vec<ProviderSpec> {
    PRESETS.iter().map(spec).collect()
}

/// One preset by id, without models.
pub(super) fn get(id: &str) -> Option<ProviderSpec> {
    PRESETS.iter().find(|p| p.id == id).map(spec)
}

fn spec(preset: &Preset) -> ProviderSpec {
    let headers = match preset.headers {
        DefaultHeaders::None => BTreeMap::new(),
        DefaultHeaders::Keyless => BTreeMap::from([("authorization".to_string(), String::new())]),
        DefaultHeaders::VertexApiKey => cloud::vertex_headers(cloud::VertexAuthMode::ApiKey),
        DefaultHeaders::YandexApiKey => cloud::yandex_headers(cloud::YandexAuthMode::ApiKey, None),
    };
    ProviderSpec {
        id: preset.id.to_string(),
        display_name: preset.display_name.to_string(),
        protocol: preset.protocol,
        base_url: preset.base_url.to_string(),
        headers,
        models: Vec::new(),
        openrouter_routing: None,
        priority_paygo: false,
    }
}
