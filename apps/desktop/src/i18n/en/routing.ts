/**
 * English strings: model router, fallback, and Decision (System One) settings.
 */

import type { routing as source } from "../ru/routing";

export const routing = {
  "routing.title": "Router",
  "routing.lede":
    "Route each message to the right model automatically using a fast classifier and custom rules.",
  "routing.state_absent": "Not configured",
  "routing.state_ready": "Active · listed in model picker as “{name}”",
  "routing.state_broken": "Error: {error}",
  "routing.editor": "Router configuration (JSON)",
  "routing.save": "Save",
  "routing.remove": "Remove router",
  "routing.saved": "Saved",
  "routing.next_chat":
    "Applies to new chats. Open chats keep their current model setup.",
  "routing.default_route": "default",
  "routing.chip": "Route: {route} → {model}",
  "routing.menu_broken": "Router error: {error}",
  "routing.wizard_title": "Quick setup",
  "routing.wizard_lede":
    "Pick three models to generate a starter config: hard requests go to the strong model, everything else goes to the default. Nothing is saved until you click Save.",
  "routing.wizard_decider": "Classifier model",
  "routing.wizard_default": "Default model",
  "routing.wizard_strong": "Strong model",
  "routing.wizard_build": "Generate config",
  "routing.wizard_none": "No models available. Connect a provider first.",
  "routing.wizard_pick": "Select a model",
  "routing.decision_hint":
    "For best speed, pick a model from the Decision server configured above.",
  "routing.wizard_overwrite": "Replace current config?",
  "routing.decision_only_hint":
    "Only Decision models are connected. Add a chat provider for default and strong models.",
  "fallback.title": "Model fallback",
  "fallback.lede":
    "Automatically switch to the next available model if the active one fails or hits a rate limit. Applies to new chats.",
  "fallback.enable": "Switch automatically",
  "fallback.enable_hint": "Try backup models from top to bottom when the active model fails.",
  "fallback.add": "Add model",
  "fallback.add_pick": "Select a model…",
  "fallback.empty": "List is empty. Add at least one model.",
  "fallback.none_available": "All available models are already in the list.",
  "fallback.no_models": "No models available. Connect and refresh a provider first.",
  "fallback.move_up": "Move up",
  "fallback.move_down": "Move down",
  "fallback.remove": "Remove",
  "fallback.chip": "Fallback → {model}",

  "decision.title": "Decision models (System One)",
  "decision.lede":
    "Fast scoring model for safety reviews in Auto and Computer Use, the Decision tool, and model routing. Shared across all projects.",
  "decision.status_disabled": "Disabled",
  "decision.status_active": "Active · {model}",
  "decision.status_unconfigured": "Not configured",
  "decision.server_title": "Decision servers",
  "decision.server_hint":
    "Local or cloud servers speaking the Decision protocol (/v1/systemone) such as Ollama, jev-style, LM Studio, llama.cpp, or vLLM. You can also pick or flag a Decision model inside any LLM provider.",
  "decision.model_title": "Active model",
  "decision.model_hint":
    "Shared across the desktop app and yaca-cli.",
  "decision.enabled": "Use Decision model",
  "decision.enabled_hint":
    "Reviews tool safety in Auto and Computer Use and enables the Decision tool.",
  "decision.active_model": "Decision model",
  "decision.model_auto": "Automatic",
  "decision.resolved_disabled": "Disabled for new chats",
  "decision.resolved_explicit": "Manual: {model} · {provider}",
  "decision.resolved_router": "From router config: {model} · {provider}",
  "decision.resolved_preset": "Default on Decision server: {model} · {provider}",
  "decision.resolved_missing": "Model “{model}” was not found on its provider. Select another model or refresh.",
  "decision.resolved_none": "No model available. Refresh the Decision server above or select a model manually.",
  "decision.probe_title": "Test /v1/systemone",
  "decision.probe_hint":
    "Runs a quick yes/no probe to verify System One support and measure latency.",
  "decision.probe_run": "Test",
  "decision.probe_running": "Testing…",
  "decision.probe_badge_systemone": "System One · {ms} ms",
  "decision.probe_badge_chat": "Chat only · {ms} ms",
  "decision.probe_badge_failed": "Failed",
  "decision.probe_ok_detail": "Supports /v1/systemone (score {score} in {ms} ms).",
  "decision.probe_chat_detail":
    "No /v1/systemone endpoint ({ms} ms). Requests will fall back to chat completions when enabled.",
  "decision.params_title": "Parameters",
  "decision.params_hint":
    "Adjust safety review strictness, timeouts, and fallback behavior.",
  "decision.review_threshold": "Approval threshold",
  "decision.review_threshold_hint":
    "Minimum confidence (0 to 1) to run an Auto or Computer Use action without asking. Higher is stricter (default: 0.60).",
  "decision.review_timeout": "Safety review timeout",
  "decision.review_timeout_hint":
    "Ask you directly if the model does not respond in time (default: 15s).",
  "decision.enable_tool": "Agent Decision tool",
  "decision.enable_tool_hint":
    "Lets the agent consult the Decision model for quick judgments and classification.",
  "decision.tool_timeout": "Decision tool timeout",
  "decision.tool_timeout_hint":
    "Max wait time per Decision tool call (default: 30s).",
  "decision.chat_fallback": "Chat API fallback",
  "decision.chat_fallback_hint":
    "Fall back to /v1/chat/completions when /v1/systemone is unavailable, or use the chat model for safety reviews when no Decision model is set.",
  "decision.unit_sec": "s",
} satisfies Record<keyof typeof source, string>;
