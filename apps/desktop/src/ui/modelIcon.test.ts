import { describe, expect, it } from "vitest";

import { resolveModelIcon } from "./modelIcon";

describe("resolveModelIcon", () => {
  it("automatically discovers brands from @dev.icons/react without hardcoding each one", () => {
    expect(resolveModelIcon("minimax/minimax-m2.5")).toEqual({ name: "MinimaxIcon", mono: false });
    expect(resolveModelIcon("MiniMax-Text-01")).toEqual({ name: "MinimaxIcon", mono: false });
    expect(resolveModelIcon("kimi-k2")).toEqual({ name: "KimiIcon", mono: false });
    expect(resolveModelIcon("moonshotai/kimi-k2-0905")).toEqual({ name: "KimiIcon", mono: false });
    expect(resolveModelIcon("moonshotai/moonshot-v1-8k")).toEqual({ name: "MoonshotIcon", mono: true });
    expect(resolveModelIcon("cohere/command-a")).toEqual({ name: "CohereIcon", mono: false });
    expect(resolveModelIcon("perplexity/sonar-pro")).toEqual({ name: "PerplexityIcon", mono: false });
    expect(resolveModelIcon("bytedance/doubao-1.5-pro")).toEqual({ name: "DoubaoIcon", mono: false });
    expect(resolveModelIcon("nvidia/llama-3.1-nemotron")).toEqual({ name: "MetaIcon", mono: false });
    expect(resolveModelIcon("nvidia/nemotron-4-340b")).toEqual({ name: "Nvidia", mono: false });
    expect(resolveModelIcon("ollama/qwen3:8b")).toEqual({ name: "QwenIcon", mono: false });
    expect(resolveModelIcon("ollama/custom-model")).toEqual({ name: "OllamaIcon", mono: true });
    expect(resolveModelIcon("google/gemma-3-27b-it")).toEqual({ name: "GoogleGemmaIcon", mono: false });
  });

  it("handles aliases and versioned model names", () => {
    expect(resolveModelIcon("google/gemini-2.5-pro")).toEqual({ name: "GoogleGeminiIcon", mono: false });
    expect(resolveModelIcon("anthropic/claude-sonnet-4.5")).toEqual({ name: "ClaudeIcon", mono: false });
    expect(resolveModelIcon("openai/gpt-5.1-codex")).toEqual({ name: "OpenaiIcon", mono: true });
    expect(resolveModelIcon("o3-mini")).toEqual({ name: "OpenaiIcon", mono: true });
    expect(resolveModelIcon("deepseek/deepseek-r1")).toEqual({ name: "Deepseek", mono: false });
    expect(resolveModelIcon("qwen/qwen3-coder:30b")).toEqual({ name: "QwenIcon", mono: false });
    expect(resolveModelIcon("meta-llama/llama-4-maverick")).toEqual({ name: "MetaIcon", mono: false });
    expect(resolveModelIcon("mistralai/devstral-small")).toEqual({ name: "MistralAiIcon", mono: false });
    expect(resolveModelIcon("x-ai/grok-4")).toEqual({ name: "GrokIcon", mono: true });
    expect(resolveModelIcon("z-ai/glm-4.5")).toEqual({ name: "Zai", mono: true });
  });

  it("falls back to providerId when the model id is unrecognized", () => {
    expect(resolveModelIcon("custom-model", "google")).toEqual({ name: "GoogleAiStudioIcon", mono: false });
    expect(resolveModelIcon("custom-model", "anthropic")).toEqual({ name: "AnthropicIcon", mono: false });
    expect(resolveModelIcon("custom-model", "openai")).toEqual({ name: "OpenaiIcon", mono: true });
    expect(resolveModelIcon("custom-model", "openrouter")).toEqual({ name: "OpenrouterIcon", mono: false });
    expect(resolveModelIcon("custom-model", "deepseek")).toEqual({ name: "Deepseek", mono: false });
    expect(resolveModelIcon("custom-model", "zai")).toEqual({ name: "Zai", mono: true });
  });

  it("avoids false positives on generic qualifiers and short names", () => {
    expect(resolveModelIcon("unknown/model-v1")).toBeNull();
    expect(resolveModelIcon("custom/my-model-go")).toBeNull();
    expect(resolveModelIcon("custom/model-base-pro")).toBeNull();
    expect(resolveModelIcon("custom/model-flow-lite")).toBeNull();
    expect(resolveModelIcon("custom/model-flux-max")).toBeNull();
  });
});
