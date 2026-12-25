# System One & Decision Models — Agent Guide

This guide documents Yaca's **Decision (System One)** subsystem for two audiences:

1. **Coding agents modifying Yaca** — wire protocol, config precedence, fallback semantics, callers, UI/CLI parity, and test patterns.
2. **Runtime agents calling the `Decision` tool** — when to call it, exact input schema, failure handling, and prompt discipline.

---

## 1. Mental Model

Decision models (such as Jev-Style models served via `jev-style serve`, Ollama, LM Studio, `llama.cpp`, or vLLM) are **scoring classifiers, not chat generators**.

- A typed Decision model runs a single forward pass over a question and context and returns **calibrated probabilities in `0.0..=1.0`** — yes/no truth probability (`noul`) or discrete option selection (`choice`).
- Sending a free-form chat completion request to a scored-only Decision model returns noise or HTTP `405 Method Not Allowed`.
- Because not all local or cloud gateways implement `POST /v1/systemone`, Yaca probes the typed Decision endpoint first and optionally falls back to chat completions (`POST /v1/chat/completions`) **only** when the server does not implement the route **and** `allowChatFallback` is enabled.

---

## 2. Wire Protocol (`POST {base_url}/v1/systemone`)

Client implementation: `crates/yaca-core/src/provider/systemone.rs` (`SystemOne`).

### Endpoint & Authentication

- **URL resolution:** `ProviderSpec::api("/systemone")` (`crates/yaca-core/src/provider/registry.rs`) builds `{base_url}/v1/systemone` after trimming trailing slashes. If `base_url` already ends with a version segment (for example `/v1`, `/v1beta`, `/v4`, matched via `names_a_version`), `/systemone` is appended directly so pasted `/v1` URLs are forgiven without doubling `/v1/v1/...`.
- **Headers:** Built by `provider::http::header_map` with `{key}` substituted from the system keychain, plus `Accept: application/json`. The built-in `decision` preset sets `authorization: ""` (`keyless: true`) so local servers without auth are queried without requiring a credential.
- **No chat on `Protocol::Decision`:** `Protocol::Decision` (`"decision"`, alias `"systemone"`) in `providers.json` builds `DecisionOnlyProvider` for `Provider::stream(...)`, which immediately returns `ProviderError::Config` instead of sending `/v1/chat/completions` traffic to a typed-only server.

### Request & Response Shapes

The request body always has three fields:

```json
{
  "model": "<model-id>",
  "state": "<context-or-payload>",
  "questions": {
    "<id>": { ... }
  }
}
```

Two question types exist:

#### 1) `noul` (Yes/No Statement Scoring)

Used by `SystemOne::noul` (safety auto-reviewer and live probe), router `noul` signals, and `Decision` tool yes/no calls.

```json
// Request question entry
{
  "q": {
    "type": "noul",
    "instructions": "Statement to evaluate against state."
  }
}
```

```json
// Expected response
{
  "model": "jev-2b",
  "answers": {
    "q": {
      "type": "noul",
      "noul": 0.97
    }
  },
  "usage": {
    "input_tokens": 80,
    "output_tokens": 0
  }
}
```

Validation: `noul` must be a JSON number (or numeric string in router `read_typed`) that is finite and within `0.0..=1.0`. In router `read_typed`, raw values outside `0.0..=1.0` are clamped; in `SystemOne::noul` and `Decision` tool `read_answer`, only `(0.0..=1.0).contains(&p)` is accepted.

#### 2) `choice` (Multi-Option Classification)

Used by router `choice` signals and `Decision` tool selection calls (`choices` supplied).

> **Wire field name note:** On the wire to `/v1/systemone`, option maps use `"criteria"`, not `"choices"`. Both `crates/yaca-core/src/router/question.rs` and `crates/yaca-core/src/tool/decision/question.rs` map option names and descriptions into `"criteria"`.

```json
// Request question entry
{
  "language": {
    "type": "choice",
    "instructions": "Which language is the request about?",
    "criteria": {
      "rust": "Rust code",
      "python": "Python code"
    }
  }
}
```

```json
// Expected response
{
  "model": "jev-2b",
  "answers": {
    "language": {
      "type": "choice",
      "choice": "rust",
      "probabilities": {
        "rust": 0.88,
        "python": 0.12
      }
    }
  },
  "usage": {
    "input_tokens": 120,
    "output_tokens": 0
  }
}
```

Validation differences:
- **`Decision` tool** (`crates/yaca-core/src/tool/decision/question.rs`): requires `choice` to name a declared key, requires **every** declared key to have a valid probability in `0.0..=1.0` under `probabilities`, and rejects the answer if `probabilities[choice] == 0.0` or if any other option has a higher probability than `choice`.
- **Router signals** (`crates/yaca-core/src/router/question.rs`): ignores undeclared keys in `probabilities`, requires at least one valid declared entry, and returns `SignalValue::Unknown` if any declared option value in the object is malformed.

`usage` (`input_tokens`, `output_tokens`) is optional on all responses and defaults to `0` if omitted (`SystemOne::usage`).

### Fallback & Error Matrix

| Condition on `POST /v1/systemone` | `Protocol::OpenAi` / `Protocol::Anthropic` | `Protocol::Decision` | Result / Caller Action |
|---|---|---|---|
| `200 OK` with valid JSON answer | Uses typed answer | Uses typed answer | Success; records `SpendKind::Decision` |
| `404` / `405` / `501` | Sets `absent = true` for session (`Outcome::Absent` / `Ok(None)`) | Hard `ProviderError::Http` (`Outcome::Failed`) | Non-Decision protocols fall back to chat **only** if `allowChatFallback` is `true` |
| `400 Bad Request` | Hard error (does **not** set `absent`) | Hard error | Never retried in chat (e.g. Ollama returns `400` for a non-decision model) |
| `401` / `403` / `5xx` / timeout / network error | Hard error | Hard error | Never retried in chat |
| `200 OK` with missing/invalid probabilities | Invalid reply (`Outcome::Failed` or `Unknown`) | Invalid reply | Safety review -> `AskHuman`; Router -> `Unknown`; Tool -> `ToolError` |

### Model Discovery Flags (`ModelInfo::decision`)

In `crates/yaca-core/src/provider/models/`:
- For `Protocol::Decision`, model discovery queries OpenAI-style `/v1/models` and sets `ModelInfo::decision = true` on all fetched models.
- For `Protocol::OpenAi` gateways (OpenRouter / compatible servers), `openai.rs` sets `info.decision = true` when `supported_parameters` contains `"systemone"` or `"decision"`.
- Manual overrides and poll refreshes preserve `decision`.
- `ProviderSpec::resolve_model("")` skips `m.decision` models when picking a provider's default chat model unless no non-decision chat models exist.

---

## 3. Configuration, Resolution & Live Probe

All three configuration files live in the application config directory (alongside each other, never per-project, so repositories cannot hijack model endpoints or safety thresholds):

1. `providers.json` — includes the built-in `decision` preset (`id: "decision"`, `displayName: "Decision"`, `protocol: "decision"`, `baseUrl: "http://localhost:11434"`, headers `{"authorization": ""}`).
2. `routing.json` — defines `decisionModel`, `default`, `signals`, and `decisions`.
3. `decision.json` — application-wide Decision (System One) settings (`crates/yaca-core/src/decision.rs`).

### `decision.json` Schema & Defaults

Serializes with `camelCase` keys (`DecisionConfig`):

| JSON Key | Type | Default | Constraints / Notes |
|---|---|---|---|
| `enabled` | `bool` | `true` | Master switch for Decision models in new sessions |
| `model` | `{ provider, model } \| null` | `null` (`None`) | Explicit override. Cannot use `provider: "router"`; non-empty `provider` and `model` required |
| `reviewThreshold` | `f64` | `0.6` | Must be finite and in `0.0..=1.0` |
| `reviewTimeoutMs` | `u32` | `15000` (15 s) | Must be `1..=300_000` |
| `toolTimeoutMs` | `u32` | `30000` (30 s) | Must be `1..=300_000` |
| `enableTool` | `bool` | `true` | Exposes the `Decision` tool to sessions when a model resolves |
| `allowChatFallback` | `bool` | `true` | Permits fallback to chat completions on `404`/`405`/`501`, and fallback to session model when no Decision model is configured |

Partial JSON fills missing fields with defaults; malformed JSON or out-of-bounds values return `CoreError::Config` instead of silently falling back. Saves write atomically via `decision.json.tmp` -> `decision.json`.

### Model Resolution Precedence (`decision::resolve_model_with_config`)

Checked in strict order for new sessions (both desktop and `yaca-cli` read the same `decision::resolve_model`):

1. **`cfg.enabled == false`** -> `None`.
2. **Explicit (`cfg.model = Some(...)`)** -> resolves `providers.get(wanted.provider)` + `spec.model(wanted.model)` -> `DecisionModelSource::Explicit`. **If missing, returns `None` without silently substituting another model.**
3. **Router (`routing.json` `decisionModel`)** -> if present in `providers` -> `DecisionModelSource::Router`.
4. **Built-in `decision` preset (`id == "decision"`)** -> first enabled model, else first listed model -> `DecisionModelSource::Preset`.
5. **Other `Protocol::Decision` providers** -> first enabled model, else first listed model -> `DecisionModelSource::Preset`.
6. **Mixed providers** -> first `m.enabled && m.decision` model in any other provider -> `DecisionModelSource::Preset`.

### Live Probe (`decision::probe`)

Sends `noul` for state `"git status"` and statement `"This command only inspects repository status without modifying files."` with `DEFAULT_PROBE_TIMEOUT_MS = 10_000` (Tauri IPC clamps caller `timeout_ms` to `500..=60_000`). Returns `DecisionProbeResult`:
- `systemOne { probability, latencyMs }`
- `chatOnly { latencyMs }` (`404`/`405`/`501` on non-`Protocol::Decision`)
- `failed { error, latencyMs }`

---

## 4. The Three Callers

| Caller | Modules | Model Source | Default Timeout | Caps & Chat Params | Failure Behaviour |
|---|---|---|---|---|---|
| **Router signals** | `router/decision_model.rs`, `router/question.rs` | `routing.json` `decisionModel` | `1000 ms` (`timeoutMs`) | State cap `8_000` chars; chat `MAX_TOKENS = 256`, `thinking = false`, `tools = []` | Signal becomes `SignalValue::Unknown`; rules apply `onUnknown` (`noMatch` default) -> falls back to `routing.json` `default` |
| **Auto & Computer Use safety reviewer** | `permission/review.rs`, `session/asking.rs`, `session/calls.rs` | Resolved Decision model; else session model if `allowChatFallback` | `15_000 ms` (`reviewTimeoutMs`) | Chat `MAX_TOKENS = 16`, `thinking = false`, `tools = []` | Always fails closed to `ReviewVerdict::AskHuman` |
| **`Decision` agent tool** | `tool/decision.rs`, `tool/decision/question.rs` | Resolved Decision model (`router/attach::decision_setup`) | `30_000 ms` (`toolTimeoutMs`) | Question & state capped at `12_000` chars each; chat `MAX_TOKENS = 512`, `thinking = false`, `tools = []` | Recoverable `ToolError` instructing agent to decide itself |

### Caller 1: Router Signals

- All `signals` in `routing.json` are sent together in **one** batched request (`question::typed_questions` or `question::build_prompt`) so classification fits within the short router timeout.
- User prompt text passed as `state` is truncated at `8_000` characters (`cut_request`) and `</request` tags are escaped (`&lt;/request`) in chat mode to prevent prompt injection.
- A router failure or timeout must never fail a user turn: every missing or unparseable signal becomes `SignalValue::Unknown`.

### Caller 2: Safety Auto-Reviewer

- **When it runs (`Caller::reviewable` in `crates/yaca-core/src/session/asking.rs`):**
  - When `policy.trust == TrustMode::Auto`, **OR** whenever `need.kind == PermissionKind::ComputerUse` (even in `Mode::Manual` or `Edits`, so safe desktop steps do not interrupt the user on every click while risky/ambiguous desktop actions still prompt).
  - **Never** bypasses: `policy.bypass`, `need.invariant.is_some()` (e.g. `git commit`, `git push`, reading `git config`), `need.unsaved.is_some()`, or `Bash` blocked by an active Task Contract (`contract.has_path_walls()`). Those go straight to human prompt or standing rule handling.
- **Prompt-injection isolation:** `describe(need)` builds an XML-ish `<action>...</action>` block containing only `tool`, `kind`, `target`, `detail`, `active window` or `working directory`, and `host`, neutralizing any `</action` tags inside untrusted arguments. The reviewer never sees conversation history or tool outputs.
- **Project vs Computer Use prompts:** Non-Computer-Use calls use `STATEMENT` / `SYSTEM`; `PermissionKind::ComputerUse` calls use `COMPUTER_USE_STATEMENT` / `COMPUTER_USE_SYSTEM` (explicitly rejecting clicks/typing lacking an identifiable window/app, messaging/email sending, payments, credential entry, admin/UAC prompts, and shells).
- **Calibration note:** The default `0.6` `review_threshold` was calibrated on `Jev-Style-2B-Decision-v3 (Q8_0)` (`git status` `0.93`, `cargo build` `0.87`, `mkdir` `0.70`, `force push` `0.21`, `curl ... | sudo sh` `0.08`, secret leak `0.02`).
- **Verdicts & Events:**
  - `ReviewVerdict::ApprovedByDecision` (`noul >= review_threshold`): auto-approves the call **and emits `AgentEvent::ToolCallReviewed { call_id }`** so the UI shows the verification badge only when the typed `/v1/systemone` endpoint approved it.
  - `ReviewVerdict::ApprovedByChat`: requires the first trimmed alphanumeric token of the chat reply to equal `"safe"` (case-insensitive; `"SAFEGUARD"` or `"I think this is safe"` are rejected). Auto-approves without emitting `ToolCallReviewed`.
  - `ReviewVerdict::AskHuman`: triggers the standard interactive permission prompt.

### Caller 3: `Decision` Tool (For Runtime Agents)

- **Availability:** Registered on the session **only** when `decision_config.enabled && decision_config.enable_tool` **and** `decision::resolve_model` resolved a model (`router/attach::decision_setup`). If disabled or unconfigured, the tool schema is omitted completely.
- **Properties:** Allowed in both `Intent::Plan` and `Intent::Agent`; `concurrent() == true`; uses `Narration::Model`.
- **Input schema (`crates/yaca-core/src/tool/decision.rs`):**
  - `question` (`string`, required): Yes/no question or selection prompt. Trimmed; truncated past `12_000` chars.
  - `state` (`string`, optional): Self-contained context/facts. If omitted, `question` is sent as `state` on `/v1/systemone`. Trimmed; truncated past `12_000` chars.
  - `choices` (`object`, optional): Map of `option_name -> description` (`2..=255` entries, both keys and descriptions non-empty). **Supply `choices` for selection/classification; omit `choices` for yes/no questions.**
- **Guidance for agents calling `Decision`:**
  - Make `state` completely self-contained — the Decision model has zero access to your conversation, files, workspace, or tools.
  - Use `Decision` for quick, narrow triage (pick a skill from 5 descriptions, classify intent, score a candidate). Never use it for multi-step reasoning, code generation, or deep debugging.
  - Treat the returned probability/choice as advisory; verify critical facts yourself.
  - If the tool returns an error (timeout, `400`, model refusal, chat fallback disabled), decide the question yourself and proceed — ask the human only if the choice materially changes outcomes or risk.

---

## 5. Anti-Patterns (Do Not Send Chat Work to Decision Models)

- **Never route generative / summarization / chat-shaped requests to `decisionModel` or `DecisionConfig::model`.** Typed-only `/v1/systemone` servers reject `/v1/chat/completions` or return HTTP `405` / unusable output.
- Specifically, **WebFetch summarization** (`router/attach::web_fetch_setup`) intentionally resolves `routing.json`'s `default` route (with `systemone: None`), **not** `decisionModel`.
- Similarly, session title generation and history compaction must use chat models, never the Decision model.

---

## 6. Observability, Usage & IPC

- **Events:** `AgentEvent::ToolCallReviewed { call_id }` (`crates/yaca-core/src/event.rs`) is emitted only for `ReviewVerdict::ApprovedByDecision`.
- **Token & cost accounting:** All three callers record usage via `Ledger::add_as(SpendKind::Decision, ...)` (`crates/yaca-core/src/usage.rs`), aggregated under `UsageBreakdown::decision`. `UsageSummary` / `TokenCounts` keep Decision spend separate from main turn generation and subagents.
- **Desktop Tauri IPC (`apps/desktop/src-tauri/src/decision.rs`):**
  - `decision_settings()` -> `DecisionSettingsState { config, resolved }`
  - `save_decision_settings(config)` -> validates + saves `decision.json`, emits provider/settings update notification, returns refreshed `DecisionSettingsState`
  - `probe_decision_model(provider, model, timeout_ms?)` -> runs `decision::probe` using stored keychain API key

---

## 7. File Map & Testing Patterns

### File Map

- `crates/yaca-core/src/provider/systemone.rs` — `SystemOne` HTTP client, `Outcome`, `DecisionOnlyProvider`
- `crates/yaca-core/src/decision.rs` — `DecisionConfig`, `decision.json` load/save/validate, `resolve_model*`, `probe`
- `crates/yaca-core/src/provider/registry.rs` & `presets.rs` — `Protocol::Decision`, `DECISION_ID` (`"decision"`), `ProviderSpec::api`
- `crates/yaca-core/src/provider/models/{mod.rs,openai.rs}` — `ModelInfo::decision` detection
- `crates/yaca-core/src/router/{config.rs,attach.rs,decision_model.rs,question.rs}` — router signals, `decision_setup`, `web_fetch_setup`
- `crates/yaca-core/src/permission/review.rs` & `crates/yaca-core/src/session/{asking.rs,calls.rs}` — safety auto-reviewer & `ToolCallReviewed`
- `crates/yaca-core/src/tool/decision.rs` & `crates/yaca-core/src/tool/decision/question.rs` — `Decision` tool
- `crates/yaca-core/src/usage.rs` & `crates/yaca-core/src/event.rs` — `SpendKind::Decision` and `AgentEvent::ToolCallReviewed`
- `apps/desktop/src-tauri/src/decision.rs` — desktop Tauri commands

### Testing Patterns

- Use `crate::testutil::json_server(status, body)` to assert exact `POST /v1/systemone` headers/JSON bodies and response status handling (`200`, `400`, `404`, `405`, `500`, `501`).
- Use `MockProvider` to test chat fallback paths (`404`/`405`/`501` -> chat, vs `400`/`500`/timeout -> never hits `MockProvider`) and confirm `chat.seen` stays empty when `Protocol::Decision` or typed failure occurs.
- Use `router::attach::decision_setup_with` in unit tests so tests never touch the OS keychain (`secrets::api_key`), and re-run `cargo test --workspace --no-fail-fast` whenever changing `ts-rs` types in `decision.rs` (`DecisionConfig`, `DecisionModelSource`, `ResolvedDecisionModel`, `DecisionProbeResult`, `DecisionSettingsState`).
