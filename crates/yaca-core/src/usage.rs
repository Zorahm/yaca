//! Tokens and money. The state ring (§7.1) shows both: the fill is how much of
//! the context is occupied, the tooltip is `24k/200k · $0.31`.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::provider::registry::ANTHROPIC_ID;

/// Raw token counts of a single provider response.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct TokenCounts {
    pub input: u32,
    pub output: u32,
    /// Written to the cache — billed higher than ordinary input.
    pub cache_write: u32,
    /// Read from the cache — billed at almost nothing.
    pub cache_read: u32,
}

impl TokenCounts {
    pub fn add(&mut self, other: TokenCounts) {
        self.input += other.input;
        self.output += other.output;
        self.cache_write += other.cache_write;
        self.cache_read += other.cache_read;
    }

    /// Merges cumulative usage from a later event of the same response,
    /// replacing any non-zero counter while keeping earlier fields that the
    /// later event left as zero.
    pub fn merge(&mut self, other: TokenCounts) {
        if other.input > 0 {
            self.input = other.input;
        }
        if other.output > 0 {
            self.output = other.output;
        }
        if other.cache_write > 0 {
            self.cache_write = other.cache_write;
        }
        if other.cache_read > 0 {
            self.cache_read = other.cache_read;
        }
    }

    /// How much of the context window is occupied right now.
    ///
    /// Computed from the last response, not summed over the session: the history
    /// is sent again in full each turn, so a sum would mean nothing.
    pub fn context_used(&self) -> u32 {
        self.input + self.cache_read + self.cache_write + self.output
    }
}

/// What the occupied part of the context window is made of, in tokens.
///
/// The provider measures one number for the whole request, so the split is an
/// estimate: that number shared out by the size of each part's text
/// (`session::window`). The parts other than `reserved` add up to
/// `UsageSnapshot::context_used` exactly, so the list never disagrees with
/// the figure above it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct ContextBreakdown {
    /// The core's own system prompt, without the sections counted below.
    pub system_prompt: u32,
    /// `AGENTS.md` at the root and in the directories below it.
    pub instructions: u32,
    /// The project's memory index.
    pub memory: u32,
    /// The project's skills list.
    pub skills: u32,
    /// Schemas of the core's own tools.
    pub tools: u32,
    /// Schemas of the tools the MCP servers brought.
    pub mcp_tools: u32,
    /// What the MCP servers say about themselves in the system prompt.
    pub mcp_notes: u32,
    /// Named subagent catalog, `Task` tool schema, and `Task` calls/reports in history.
    #[serde(default)]
    pub subagents: u32,
    /// `Decision` tool schema and `Decision` calls/answers in history.
    #[serde(default)]
    pub decision: u32,
    /// The conversation: messages, calls and their results.
    pub messages: u32,
    /// Not occupied, but not free either: the room kept for the answer and
    /// the margin before compaction starts on its own (§5.11). Outside
    /// `context_used`.
    pub reserved: u32,
}

/// Which subsystem spent a request's tokens and money.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SpendKind {
    #[default]
    Main,
    Subagent,
    Decision,
    Other,
}

/// Accumulated tokens and USD cost for one spending category across the session.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct SpendPart {
    #[serde(default)]
    pub tokens: TokenCounts,
    #[serde(default)]
    pub cost_usd: f64,
}

impl SpendPart {
    pub fn total_tokens(&self) -> u64 {
        u64::from(self.tokens.input)
            + u64::from(self.tokens.output)
            + u64::from(self.tokens.cache_write)
            + u64::from(self.tokens.cache_read)
    }

    pub fn is_empty(&self) -> bool {
        self.total_tokens() == 0 && self.cost_usd <= 0.0
    }
}

/// Accumulated session tokens and cost split by source.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct SpendBreakdown {
    #[serde(default)]
    pub main: SpendPart,
    #[serde(default)]
    pub subagents: SpendPart,
    #[serde(default)]
    pub decision: SpendPart,
    #[serde(default)]
    pub other: SpendPart,
}

impl SpendBreakdown {
    pub fn part_mut(&mut self, kind: SpendKind) -> &mut SpendPart {
        match kind {
            SpendKind::Main => &mut self.main,
            SpendKind::Subagent => &mut self.subagents,
            SpendKind::Decision => &mut self.decision,
            SpendKind::Other => &mut self.other,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.main.is_empty()
            && self.subagents.is_empty()
            && self.decision.is_empty()
            && self.other.is_empty()
    }
}

/// What the interface puts into the state ring.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct UsageSnapshot {
    /// Tokens of the last response.
    pub last: TokenCounts,
    /// Tokens for the whole session — for `/cost`.
    pub total: TokenCounts,
    /// Occupied in the context window.
    pub context_used: u32,
    /// Size of the selected model's window.
    pub context_max: u32,
    /// What `context_used` is made of. All zeroes in a snapshot recorded
    /// before the field existed, and until the session's worker fills it.
    #[serde(default)]
    pub breakdown: ContextBreakdown,
    /// Accumulated session cost in dollars.
    pub cost_usd: f64,
    /// Session tokens and cost broken down by main model, subagents, Decision
    /// model, and other auxiliary passes.
    #[serde(default)]
    pub spend: SpendBreakdown,
    /// `true` when requests in this session were covered by a ChatGPT subscription
    /// (tokens are still counted, while dollar cost stays `$0.0`).
    #[serde(default)]
    pub subscription_covered: bool,
}

/// Model price, dollars per million tokens.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct Pricing {
    pub input: f64,
    pub output: f64,
    /// Explicit cache read price per million tokens; falls back to `0.10 * input`.
    #[ts(optional)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_read: Option<f64>,
    /// Explicit cache write price per million tokens; falls back to `1.25 * input`.
    #[ts(optional)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_write: Option<f64>,
}

impl Pricing {
    pub const fn new(input: f64, output: f64) -> Self {
        Self {
            input,
            output,
            cache_read: None,
            cache_write: None,
        }
    }

    /// Cost in dollars. Uses explicit cache prices when known; otherwise falls
    /// back to Anthropic's multipliers (writes ~1.25× input, reads ~0.10×).
    pub fn cost(&self, t: TokenCounts) -> f64 {
        let m = 1e-6;
        // OpenRouter's -1 means that the eventual route determines the rate.
        // It must not make an estimate negative before reported cost arrives.
        let input = self.input.max(0.0);
        let output = self.output.max(0.0);
        let cache_write = self.cache_write.unwrap_or(input * 1.25).max(0.0);
        let cache_read = self.cache_read.unwrap_or(input * 0.10).max(0.0);
        t.input as f64 * input * m
            + t.output as f64 * output * m
            + t.cache_write as f64 * cache_write * m
            + t.cache_read as f64 * cache_read * m
    }
}

/// Where the context window came from.
///
/// How the number was obtained, not the number itself: the difference between
/// "the server answered", "the core asked the local server what the OpenAI
/// shape leaves out" and "the number was made up by a default" is the visibility
/// of a fallback that §10 asks for. An old `providers.json` has no such field —
/// `default` keeps a guess recorded there a guess.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum ContextSource {
    /// The server said nothing of what `provider::models` names — the
    /// `unknown_model`'s 1 000 000 stands, and it is a guess, not a fact.
    #[default]
    DefaultGuess,
    /// The provider answered with a number from its own model list.
    ProviderReported,
    /// The local server answered with how much it actually allocated to the
    /// loaded model (`provider::models::local`).
    DetectedAllocated,
    /// The local server answered with the model's architectural maximum: what a
    /// fresh load will get, but not necessarily what the session runs under.
    DetectedMaximum,
    /// A person typed the number in the models panel (§10). It is no more a
    /// guess than a server's answer, and the tag keeps the ring from drawing it
    /// dashed — and the local probe from writing over it.
    Hand,
}

/// Public catalog that supplied a model metadata field.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, TS)]
#[ts(export)]
pub enum CatalogSource {
    #[serde(rename = "OpenRouter")]
    OpenRouter,
    #[serde(rename = "models.dev")]
    ModelsDev,
}

/// Provenance of a single model metadata field.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum FieldSource {
    Manual,
    ProviderApi,
    CatalogExact { catalog: CatalogSource },
    CatalogInferred { catalog: CatalogSource },
    #[default]
    Default,
}

impl FieldSource {
    pub fn is_inferred(self) -> bool {
        matches!(self, FieldSource::CatalogInferred { .. })
    }

    pub fn catalog(self) -> Option<CatalogSource> {
        match self {
            FieldSource::CatalogExact { catalog } | FieldSource::CatalogInferred { catalog } => {
                Some(catalog)
            }
            _ => None,
        }
    }
}

/// Per-field provenance for model metadata (before manual overrides).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct ModelFieldSources {
    #[ts(optional)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<FieldSource>,
    #[ts(optional)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_output: Option<FieldSource>,
    #[ts(optional)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_price: Option<FieldSource>,
    #[ts(optional)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_price: Option<FieldSource>,
    #[ts(optional)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_read: Option<FieldSource>,
    #[ts(optional)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_write: Option<FieldSource>,
    #[ts(optional)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning: Option<FieldSource>,
}

impl ModelFieldSources {
    pub fn is_empty(&self) -> bool {
        self.context.is_none()
            && self.max_output.is_none()
            && self.input_price.is_none()
            && self.output_price.is_none()
            && self.cache_read.is_none()
            && self.cache_write.is_none()
            && self.reasoning.is_none()
    }

    pub fn has_provider_api(&self) -> bool {
        [self.context, self.max_output, self.input_price, self.output_price, self.cache_read, self.cache_write, self.reasoning]
            .into_iter()
            .any(|s| s == Some(FieldSource::ProviderApi))
    }
}

/// Metadata fields tracked for provenance.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MetadataField {
    Context,
    MaxOutput,
    InputPrice,
    OutputPrice,
    CacheRead,
    CacheWrite,
    Reasoning,
}

/// What one source says about a model's numbers: the provider's answer, a
/// public catalog, or a person's hand.
///
/// `None` is silence, and silence is not zero: a price nobody stated is
/// "unknown", a window nobody stated is a guess, and a model with no limit on
/// its answer is not a model that answers in 8 192 tokens. Keeping the two
/// kinds of source apart is what lets a refresh replace one without eating the
/// other (`provider::models::keep_hand_edits`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct ModelFacts {
    #[ts(optional)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning: Option<crate::reasoning::ReasoningCapabilities>,
    #[ts(optional)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_max: Option<u32>,
    #[ts(optional)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_output: Option<u32>,
    #[ts(optional)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pricing: Option<Pricing>,
    #[ts(optional)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supports_effort: Option<bool>,
    #[ts(optional)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_read: Option<f64>,
    #[ts(optional)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_write: Option<f64>,
    #[ts(optional)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_price: Option<f64>,
    #[ts(optional)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_price: Option<f64>,
    #[ts(optional)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decision: Option<bool>,
}

impl ModelFacts {
    pub fn is_empty(&self) -> bool {
        self.context_max.is_none()
            && self.max_output.is_none()
            && self.pricing.is_none()
            && self.supports_effort.is_none()
            && self.reasoning.is_none()
            && self.cache_read.is_none()
            && self.cache_write.is_none()
            && self.input_price.is_none()
            && self.output_price.is_none()
            && self.decision.is_none()
    }

    /// Fills what this source left unsaid from another one: the first word on a
    /// field wins, so a provider's own answer outranks a catalog.
    pub fn fill_missing(&mut self, other: &ModelFacts) {
        self.input_price = self
            .input_price
            .or(self.pricing.map(|p| p.input))
            .or(other.input_price)
            .or(other.pricing.map(|p| p.input));
        self.output_price = self
            .output_price
            .or(self.pricing.map(|p| p.output))
            .or(other.output_price)
            .or(other.pricing.map(|p| p.output));
        self.context_max = self.context_max.or(other.context_max);
        self.max_output = self.max_output.or(other.max_output);
        self.pricing = self.pricing.or(other.pricing);
        self.supports_effort = self.supports_effort.or(other.supports_effort);
        if self.reasoning.is_none() {
            self.reasoning = other.reasoning.clone();
        } else if let (Some(ours), Some(theirs)) = (&mut self.reasoning, &other.reasoning) {
            // A capability-only report may be enriched, but an explicit list wins.
            if ours.supported_efforts.is_none() {
                let budget = ours.supports_max_tokens;
                *ours = theirs.clone();
                ours.supports_max_tokens |= budget;
            }
        }
        self.cache_read = self.cache_read.or(other.cache_read);
        self.cache_write = self.cache_write.or(other.cache_write);
        self.decision = self.decision.or(other.decision);
    }

    /// The facts a row holds as plain numbers — used to read a fresh answer
    /// back into `fetched`.
    pub fn of(model: &ModelInfo) -> ModelFacts {
        if let Some(stated) = &model.fetched {
            return stated.clone();
        }
        ModelFacts {
            // A guess is not a statement: `DefaultGuess` means nobody said.
            context_max: (model.context_source != ContextSource::DefaultGuess)
                .then_some(model.context_max),
            max_output: (model.max_output != DEFAULT_MAX_OUTPUT).then_some(model.max_output),
            // Zero is "free" and "unknown" at once (§4 of the models panel);
            // only a positive price is a statement a catalog may overrule.
            pricing: (model.pricing.input > 0.0 || model.pricing.output > 0.0)
                .then_some(model.pricing),
            supports_effort: model.supports_effort.then_some(true),
            reasoning: model.reasoning.clone(),
            cache_read: model.cache_read,
            cache_write: model.cache_write,
            input_price: None,
            output_price: None,
            decision: model.decision.then_some(true),
        }
    }
}

/// A model available in the switcher (§7.1).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct ModelInfo {
    #[ts(optional)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning: Option<crate::reasoning::ReasoningCapabilities>,
    pub id: String,
    #[serde(default)]
    pub provider_id: String,
    pub display_name: String,
    pub context_max: u32,
    pub max_output: u32,
    pub pricing: Pricing,
    /// User-provided price, retained when the model list is refreshed.
    #[serde(default)]
    pub pricing_by_hand: bool,
    /// Whether it supports `output_config.effort`. Older models do not.
    pub supports_effort: bool,
    /// Whether it supports adaptive reasoning — the only form Yaca knows how to
    /// ask for. Kept apart from effort, because the provider reports them
    /// separately: Haiku 4.5 reasons by `budget_tokens` but does not understand
    /// `effort`, and one flag for both would send it something it refuses.
    ///
    /// `default` is for `providers.json` written before the field existed: a
    /// broken file stops the start here, and silently dropping someone's setting
    /// on an update is not allowed. The `false` default is the refusing side: a
    /// reasoning that was not sent costs depth, an extra one is a 400.
    #[serde(default)]
    pub supports_thinking: bool,
    /// How `context_max` came to be. A fallback stays visible: see
    /// [`ContextSource`].
    #[serde(default)]
    pub context_source: ContextSource,
    /// Whether the model can be shown an image.
    ///
    /// Silence is a yes here, the opposite of the two flags above, because
    /// the costs are the other way round. A model wrongly taken to see
    /// refuses one request, which is sent again without the images
    /// (`session::vision`); a model wrongly taken to be blind is never shown
    /// a screenshot it could have read, and nothing says why.
    #[serde(default = "yes")]
    pub supports_images: bool,
    /// Whether the row was written by hand in the models panel (§10) rather
    /// than answered by the provider.
    ///
    /// Such a row is kept when the provider is asked again, even if the address
    /// never lists it — the point of writing it was to differ from the answer —
    /// while its numbers follow the same three states as every other row
    /// (`provider::models::keep_hand_edits`). `default` is `false`: a row from
    /// before the field existed is what the provider answered.
    #[serde(default)]
    pub by_hand: bool,
    /// What the provider last answered, kept apart from the numbers above so a
    /// hand edit can be undone and a refresh can replace the answer without
    /// touching the edit. `None` for a row written before the field existed, and
    /// for a model the provider has never listed.
    #[ts(optional)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fetched: Option<ModelFacts>,
    /// What a person set by hand in the models panel (§10).
    ///
    /// The numbers above are the result: `override ?? fetched ?? default`.
    #[ts(optional)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overrides: Option<ModelFacts>,
    /// Whether the model is offered in the switcher (§7.1).
    ///
    /// A provider like OpenRouter lists hundreds of models, and the few a
    /// person reaches for are a handful: the rest stay in the panel, switched
    /// off. The row is kept rather than dropped, because a refresh would
    /// otherwise bring it back switched on.
    #[serde(default = "yes")]
    pub enabled: bool,
    /// Presentation metadata must survive the registry round trip. Runtime
    /// image support deliberately has a permissive default; a capability chip
    /// only describes what the provider explicitly reported.
    #[ts(optional)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supported_parameters: Option<Vec<String>>,
    #[ts(optional)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_modalities: Option<Vec<String>>,
    #[ts(optional)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expiration_date: Option<String>,
    #[ts(optional)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_read: Option<f64>,
    #[ts(optional)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_write: Option<f64>,
    /// Whether this model is a Decision (System One) scoring model rather than
    /// a chat LLM. Always true for models from a `Protocol::Decision` provider;
    /// may also be set per model on an OpenAI/Anthropic provider whose catalog
    /// includes Decision models alongside chat LLMs.
    #[ts(as = "Option<bool>", optional)]
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub decision: bool,
    /// Provenance of each fetched metadata field (`provider_api`, `catalog_exact`,
    /// `catalog_inferred`, `default`). Manual edits live in `overrides` and
    /// always take precedence over this map.
    #[ts(optional)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub field_sources: Option<ModelFieldSources>,
    /// Per-model OpenRouter inference provider routing override.
    #[ts(optional)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub openrouter_routing: Option<crate::provider::openrouter::OpenRouterModelRouting>,
}

impl ModelInfo {
    /// Pricing with this model's explicit per-million cache rates folded in.
    pub fn effective_pricing(&self) -> Pricing {
        Pricing {
            input: self.pricing.input,
            output: self.pricing.output,
            cache_read: self.cache_read.or(self.pricing.cache_read),
            cache_write: self.cache_write.or(self.pricing.cache_write),
        }
    }

    /// Unsupported saved picks use provider defaults rather than another depth.
    pub fn normalize_effort(&self, effort: crate::intent::Effort) -> crate::intent::Effort {
        if self.supports_effort
            && self
                .reasoning
                .as_ref()
                .is_some_and(|caps| caps.allows(effort))
        {
            effort
        } else {
            crate::intent::Effort::Auto
        }
    }

    pub fn request_effort(&self, effort: crate::intent::Effort) -> Option<crate::intent::Effort> {
        let normalized = self.normalize_effort(effort);
        (normalized != crate::intent::Effort::Auto).then_some(normalized)
    }

    /// Lays the hand edits over the numbers, marking what they touched: the
    /// context source that keeps the ring from drawing a typed size as a
    /// guess, and the price flag a refresh reads.
    pub fn apply_overrides(&mut self) {
        // A copy, because the fields it writes live in the same struct.
        let Some(overrides) = self.overrides.clone() else {
            return;
        };
        if let Some(context) = overrides.context_max {
            self.context_max = context;
            self.context_source = ContextSource::Hand;
        }
        if let Some(output) = overrides.max_output {
            self.max_output = output;
        }
        if let Some(pricing) = overrides.pricing {
            self.pricing = pricing;
            self.pricing_by_hand = true;
        }
        if let Some(input) = overrides.input_price {
            self.pricing.input = input;
            self.pricing_by_hand = true;
        }
        if let Some(output) = overrides.output_price {
            self.pricing.output = output;
            self.pricing_by_hand = true;
        }
        if let Some(effort) = overrides.supports_effort {
            self.supports_effort = effort;
        }
        if let Some(reasoning) = overrides.reasoning {
            self.reasoning = Some(reasoning);
        }
        if let Some(price) = overrides.cache_read {
            self.cache_read = Some(price);
        }
        if let Some(price) = overrides.cache_write {
            self.cache_write = Some(price);
        }
        if let Some(decision) = overrides.decision {
            self.decision = decision;
        }
    }

    /// Effective source of a metadata field with strict priority:
    /// `manual` > `provider_api` > `catalog_exact` > `catalog_inferred` > `default`.
    pub fn effective_field_source(&self, field: MetadataField) -> FieldSource {
        if self.is_field_manual(field) {
            return FieldSource::Manual;
        }
        if let Some(sources) = &self.field_sources {
            let recorded = match field {
                MetadataField::Context => sources.context,
                MetadataField::MaxOutput => sources.max_output,
                MetadataField::InputPrice => sources.input_price,
                MetadataField::OutputPrice => sources.output_price,
                MetadataField::CacheRead => sources.cache_read,
                MetadataField::CacheWrite => sources.cache_write,
                MetadataField::Reasoning => sources.reasoning,
            };
            if let Some(src) = recorded {
                return src;
            }
        }
        // Backward-compatible fallback for configs persisted before `field_sources`.
        match field {
            MetadataField::Context => {
                if self.context_source != ContextSource::DefaultGuess
                    || self.fetched.as_ref().and_then(|f| f.context_max).is_some()
                {
                    FieldSource::ProviderApi
                } else {
                    FieldSource::Default
                }
            }
            MetadataField::MaxOutput => {
                if self.fetched.as_ref().and_then(|f| f.max_output).is_some() {
                    FieldSource::ProviderApi
                } else {
                    FieldSource::Default
                }
            }
            MetadataField::InputPrice => {
                if self
                    .fetched
                    .as_ref()
                    .is_some_and(|f| f.input_price.is_some() || f.pricing.is_some())
                {
                    FieldSource::ProviderApi
                } else {
                    FieldSource::Default
                }
            }
            MetadataField::OutputPrice => {
                if self
                    .fetched
                    .as_ref()
                    .is_some_and(|f| f.output_price.is_some() || f.pricing.is_some())
                {
                    FieldSource::ProviderApi
                } else {
                    FieldSource::Default
                }
            }
            MetadataField::CacheRead => {
                if self.fetched.as_ref().and_then(|f| f.cache_read).is_some() {
                    FieldSource::ProviderApi
                } else {
                    FieldSource::Default
                }
            }
            MetadataField::CacheWrite => {
                if self.fetched.as_ref().and_then(|f| f.cache_write).is_some() {
                    FieldSource::ProviderApi
                } else {
                    FieldSource::Default
                }
            }
            MetadataField::Reasoning => {
                if self
                    .fetched
                    .as_ref()
                    .is_some_and(|f| f.reasoning.is_some() || f.supports_effort.is_some())
                {
                    FieldSource::ProviderApi
                } else {
                    FieldSource::Default
                }
            }
        }
    }

    fn is_field_manual(&self, field: MetadataField) -> bool {
        if self.by_hand {
            return true;
        }
        let ov = self.overrides.as_ref();
        match field {
            MetadataField::Context => {
                self.context_source == ContextSource::Hand
                    || ov.is_some_and(|o| o.context_max.is_some())
            }
            MetadataField::MaxOutput => ov.is_some_and(|o| o.max_output.is_some()),
            MetadataField::InputPrice => {
                ov.is_some_and(|o| o.input_price.is_some() || o.pricing.is_some())
                    || (self.pricing_by_hand && ov.is_none_or(|o| o.output_price.is_none()))
            }
            MetadataField::OutputPrice => {
                ov.is_some_and(|o| o.output_price.is_some() || o.pricing.is_some())
                    || (self.pricing_by_hand && ov.is_none_or(|o| o.input_price.is_none()))
            }
            MetadataField::CacheRead => ov.is_some_and(|o| o.cache_read.is_some()),
            MetadataField::CacheWrite => ov.is_some_and(|o| o.cache_write.is_some()),
            MetadataField::Reasoning => {
                ov.is_some_and(|o| o.reasoning.is_some() || o.supports_effort.is_some())
            }
        }
    }
}

fn yes() -> bool {
    true
}

/// What `unknown_model` gives a model nobody said anything about: a million
/// tokens of window and 16 384 of answer. Named, because a number equal to one
/// of them is read as "not stated".
pub const DEFAULT_CONTEXT_MAX: u32 = 1_000_000;

/// See [`DEFAULT_CONTEXT_MAX`].
pub const DEFAULT_MAX_OUTPUT: u32 = 16_384;

/// Anthropic's price list, dollars per million tokens.
///
/// A snapshot, not the truth: the Models API does not return prices at all
/// (`provider::models`), and a paid model counted as free is a lie in the §7.1
/// ring. A model not on the list counts as free, like any unknown one — this
/// shows as a zero in the tooltip, which is more honest than an invented figure.
///
/// Matched by the start of the identifier: a dated snapshot
/// `claude-opus-4-5-20251101` falls under the `claude-opus-4-5` row.
const PRICES: &[(&str, f64, f64)] = &[
    ("claude-fable-5-1", 10.0, 50.0),
    ("claude-fable-5", 10.0, 50.0),
    ("claude-mythos-5-1", 10.0, 50.0),
    ("claude-mythos-5", 10.0, 50.0),
    ("claude-opus-5", 5.0, 25.0),
    ("claude-opus-4-8", 5.0, 25.0),
    ("claude-opus-4-7", 5.0, 25.0),
    ("claude-opus-4-6", 5.0, 25.0),
    ("claude-sonnet-5", 2.0, 10.0),
    ("claude-sonnet-4-6", 3.0, 15.0),
    ("claude-haiku-4-5", 1.0, 5.0),
];

/// The model's price from the price list, if it is there.
///
/// The longest matching prefix, not the first: `claude-fable-5` is the start of
/// `claude-fable-5-1`, and the shorter string must not override the exact one.
pub fn price_of(id: &str) -> Option<Pricing> {
    PRICES
        .iter()
        .filter(|(prefix, _, _)| id.starts_with(prefix))
        .max_by_key(|(prefix, _, _)| prefix.len())
        .map(|(_, input, output)| Pricing::new(*input, *output))
}

/// The models a session built by hand starts with: tests and the mock
/// provider. No provider offers them. A provider's models are what its address
/// answered (§10), and a list written here made a provider nobody had set up
/// look configured.
pub fn catalog() -> Vec<ModelInfo> {
    let m = |id: &str, name: &str, ctx: u32, out: u32| ModelInfo {
        id: id.to_string(),
        provider_id: ANTHROPIC_ID.to_string(),
        display_name: name.to_string(),
        context_max: ctx,
        max_output: out,
        pricing: price_of(id).unwrap_or_default(),
        supports_effort: true,
        reasoning: Some(crate::reasoning::ReasoningCapabilities {
            supported_efforts: Some(vec![
                crate::intent::Effort::Low,
                crate::intent::Effort::Medium,
                crate::intent::Effort::High,
                crate::intent::Effort::Extra,
                crate::intent::Effort::Max,
            ]),
            ..Default::default()
        }),
        supports_thinking: true,
        // Written down, not answered — but a stated constant, not a guess.
        context_source: ContextSource::ProviderReported,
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
    };
    vec![
        m("claude-opus-5", "Opus 5", 1_000_000, 128_000),
        m("claude-opus-4-8", "Opus 4.8", 1_000_000, 128_000),
        m("claude-sonnet-5", "Sonnet 5", 1_000_000, 128_000),
        // Haiku 4.5 is a previous-generation model: it understands neither
        // `output_config.effort` nor adaptive reasoning, and answers 400.
        ModelInfo {
            supports_effort: false,
            reasoning: None,
            supports_thinking: false,
            ..m("claude-haiku-4-5", "Haiku 4.5", 200_000, 64_000)
        },
    ]
}

pub const DEFAULT_MODEL: &str = "claude-opus-5";

pub fn model_info(id: &str) -> Option<ModelInfo> {
    catalog().into_iter().find(|m| m.id == id)
}

/// A model that is not in the provider's list. Counted as free and with a
/// default million-token window, but it does not fail: §8 promises to work with any
/// model, including ones Yaca has never heard of.
pub fn unknown_model(id: &str) -> ModelInfo {
    ModelInfo {
        id: id.to_string(),
        provider_id: String::new(),
        display_name: id.to_string(),
        context_max: DEFAULT_CONTEXT_MAX,
        max_output: DEFAULT_MAX_OUTPUT,
        pricing: price_of(id).unwrap_or_default(),
        supports_effort: false,
        reasoning: None,
        supports_thinking: false,
        context_source: ContextSource::DefaultGuess,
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

/// Accumulator for the session.
#[derive(Debug, Clone, Default)]
pub struct UsageMeter {
    total: TokenCounts,
    last: TokenCounts,
    cost_usd: f64,
    spend: SpendBreakdown,
    /// Set by a compaction, cleared by the next response (§5.11).
    ///
    /// The ring shows how full the window is, and after a compaction it is not
    /// as full as it was. Waiting for the provider to confirm that would leave
    /// the ring — and §6.1.1's bar — insisting the context is nearly full for
    /// as long as the human takes to write the next message.
    estimated_context: Option<u32>,
    subscription_covered: bool,
}

impl UsageMeter {
    /// Continues the count of a session being reopened (§9).
    ///
    /// `last` stays empty: it is the size of the previous response, and until
    /// the model answers again there has been no response in this run. The
    /// ring fills up on the first answer; the money is right from the start.
    pub fn resumed(total: TokenCounts, cost_usd: f64) -> Self {
        Self::resumed_with_spend(
            total,
            cost_usd,
            SpendBreakdown {
                main: SpendPart {
                    tokens: total,
                    cost_usd,
                },
                ..SpendBreakdown::default()
            },
        )
    }

    /// Resumes with a persisted per-category spend split when available.
    pub fn resumed_with_spend(
        total: TokenCounts,
        cost_usd: f64,
        spend: SpendBreakdown,
    ) -> Self {
        let spend = if spend.is_empty() && (cost_usd > 0.0 || total != TokenCounts::default()) {
            SpendBreakdown {
                main: SpendPart {
                    tokens: total,
                    cost_usd,
                },
                ..SpendBreakdown::default()
            }
        } else {
            spend
        };
        UsageMeter {
            total,
            last: TokenCounts::default(),
            cost_usd,
            spend,
            estimated_context: None,
            subscription_covered: false,
        }
    }

    /// Marks the session as having usage covered by a ChatGPT subscription.
    pub fn set_subscription_covered(&mut self, covered: bool) {
        self.subscription_covered = covered;
    }

    /// Records a subscription-covered turn: tracks all tokens accurately without
    /// accruing dollar cost in `cost_usd` or `spend.main.cost_usd`.
    pub fn record_subscription(&mut self, counts: TokenCounts) {
        self.subscription_covered = true;
        self.record(counts, Pricing::default());
    }

    /// The window shrank and no response has measured it yet (§5.11).
    ///
    /// An estimate standing in for a fact, and only until the fact arrives:
    /// the money is untouched, and the next response replaces this outright.
    pub fn shrank_by(&mut self, freed: u32) {
        let now = self
            .estimated_context
            .unwrap_or_else(|| self.last.context_used());
        self.estimated_context = Some(now.saturating_sub(freed));
    }

    pub fn record(&mut self, counts: TokenCounts, pricing: Pricing) {
        self.last = counts;
        self.record_aside_for(SpendKind::Main, counts, pricing);
        // The provider has now measured the window; the estimate is spent.
        self.estimated_context = None;
    }

    /// A request that is not the conversation — the summarizing pass of §5.11.
    ///
    /// Money and totals, but not `last`: the ring shows how full the window
    /// is, and a summarizer answering in two hundred tokens did not empty it.
    pub fn record_aside(&mut self, counts: TokenCounts, pricing: Pricing) {
        self.record_aside_for(SpendKind::Other, counts, pricing);
    }

    /// Records a request outside the main context window under a specific category.
    pub fn record_aside_for(&mut self, kind: SpendKind, counts: TokenCounts, pricing: Pricing) {
        let delta = pricing.cost(counts);
        self.total.add(counts);
        self.cost_usd += delta;
        let part = self.spend.part_mut(kind);
        part.tokens.add(counts);
        part.cost_usd += delta;
    }

    /// Replace an estimate with the amount reported by the provider.
    pub fn reconcile_cost(&mut self, counts: TokenCounts, pricing: Pricing, reported: Option<f64>) {
        self.reconcile_cost_for(SpendKind::Main, counts, pricing, reported);
    }

    /// Replace an estimate with the provider-reported cost for a specific category.
    pub fn reconcile_cost_for(
        &mut self,
        kind: SpendKind,
        counts: TokenCounts,
        pricing: Pricing,
        reported: Option<f64>,
    ) {
        if let Some(cost) = reported {
            let diff = cost - pricing.cost(counts);
            self.cost_usd += diff;
            self.spend.part_mut(kind).cost_usd += diff;
        }
    }

    pub fn snapshot(&self, context_max: u32) -> UsageSnapshot {
        UsageSnapshot {
            last: self.last,
            total: self.total,
            context_used: self
                .estimated_context
                .unwrap_or_else(|| self.last.context_used()),
            context_max,
            // The meter counts tokens and knows nothing of what was sent;
            // the worker does (`session::window`).
            breakdown: ContextBreakdown::default(),
            cost_usd: self.cost_usd,
            spend: self.spend,
            subscription_covered: self.subscription_covered,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn variable_route_rates_do_not_produce_negative_cost_estimates() {
        assert_eq!(
            Pricing {
                input: -1.0,
                output: -1.0,
                cache_read: Some(-1.0),
                cache_write: Some(-1.0),
            }
            .cost(TokenCounts {
                input: 1_000,
                output: 1_000,
                cache_read: 1_000,
                cache_write: 1_000,
            }),
            0.0
        );
    }

    #[test]
    fn cache_is_cheaper_than_fresh_input() {
        let p = Pricing::new(5.0, 25.0);
        let fresh = p.cost(TokenCounts {
            input: 1_000_000,
            ..Default::default()
        });
        let from_cache = p.cost(TokenCounts {
            cache_read: 1_000_000,
            ..Default::default()
        });
        assert_eq!(fresh, 5.0);
        assert!((from_cache - 0.5).abs() < 1e-9);
    }

    #[test]
    fn explicit_cache_prices_override_anthropic_multipliers() {
        let mut model = unknown_model("openai/gpt-5");
        model.pricing = Pricing::new(2.0, 10.0);
        model.cache_read = Some(0.5);
        model.cache_write = Some(0.0);

        let cost = model.effective_pricing().cost(TokenCounts {
            input: 1_000_000,
            output: 1_000_000,
            cache_read: 1_000_000,
            cache_write: 1_000_000,
        });
        assert!((cost - 12.5).abs() < 1e-9, "got {cost}");
    }

    #[test]
    fn a_side_request_costs_money_without_moving_the_ring() {
        let p = Pricing::new(5.0, 25.0);
        let mut meter = UsageMeter::default();
        meter.record(
            TokenCounts {
                input: 100_000,
                ..Default::default()
            },
            p,
        );
        let before = meter.snapshot(200_000);

        // Summarizing is a request of its own, not the conversation.
        meter.record_aside(
            TokenCounts {
                output: 500,
                ..Default::default()
            },
            p,
        );
        let after = meter.snapshot(200_000);

        assert_eq!(after.context_used, before.context_used);
        assert!(after.cost_usd > before.cost_usd);
        assert_eq!(after.total.output, 500);
    }

    #[test]
    fn compaction_moves_the_ring_before_the_provider_confirms_it() {
        let mut meter = UsageMeter::default();
        meter.record(
            TokenCounts {
                input: 100_000,
                ..Default::default()
            },
            Pricing::new(5.0, 25.0),
        );
        let spent = meter.snapshot(200_000).cost_usd;

        meter.shrank_by(80_000);
        assert_eq!(meter.snapshot(200_000).context_used, 20_000);
        assert_eq!(
            meter.snapshot(200_000).cost_usd,
            spent,
            "money is not returned"
        );

        // The next answer is measured, not estimated.
        meter.record(
            TokenCounts {
                input: 25_000,
                ..Default::default()
            },
            Pricing::new(5.0, 25.0),
        );
        assert_eq!(meter.snapshot(200_000).context_used, 25_000);
    }

    #[test]
    fn unknown_model_does_not_break_accounting() {
        let info = unknown_model("qwen2.5-coder:32b");
        assert_eq!(
            info.pricing.cost(TokenCounts {
                input: 1_000_000,
                ..Default::default()
            }),
            0.0
        );
        assert!(!info.supports_effort);
    }

    #[test]
    fn subscription_covered_counts_tokens_without_accruing_cost() {
        let mut meter = UsageMeter::default();
        meter.set_subscription_covered(true);
        meter.record_subscription(TokenCounts {
            input: 1_000,
            output: 250,
            cache_read: 500,
            cache_write: 0,
        });
        let snap = meter.snapshot(200_000);
        assert!(snap.subscription_covered);
        assert_eq!(snap.total.input, 1_000);
        assert_eq!(snap.total.output, 250);
        assert_eq!(snap.total.cache_read, 500);
        assert_eq!(snap.cost_usd, 0.0);
    }
}
