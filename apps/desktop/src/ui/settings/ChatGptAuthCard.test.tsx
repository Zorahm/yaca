import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { beforeEach, describe, expect, it, vi } from "vitest";

const mocks = vi.hoisted(() => ({
  available: vi.fn(() => true),
  status: vi.fn(),
  signIn: vi.fn(),
  cancelSignIn: vi.fn(),
  setActiveProfile: vi.fn(),
  logout: vi.fn(),
}));

vi.mock("../../core/client", () => ({
  chatgptAuth: mocks,
}));

vi.mock("virtual:devicons-index", () => ({
  DARK_ONLY_DEVICONS: new Set<string>(),
  DEVICON_EXPORTS: new Set<string>(),
}));

import type { ModelInfo, ProviderSpec } from "../../core/client";
import {
  CHATGPT_PROVIDER_ID,
  isChatGptSubscription,
  isPreset,
  isSubscriptionProvider,
} from "../../core/provider";
import { t, tp } from "../../i18n";
import { ChatGptAuthCard } from "./ChatGptAuthCard";
import { ModelsList } from "./ModelsList";
import { ProviderRow } from "./ProviderRow";

const chatgptSpec: ProviderSpec = {
  id: CHATGPT_PROVIDER_ID,
  displayName: "ChatGPT",
  protocol: "openai",
  baseUrl: "https://api.openai.com",
  headers: {},
  models: [],
};

const openaiSpec: ProviderSpec = {
  id: "openai",
  displayName: "OpenAI",
  protocol: "openai",
  baseUrl: "https://api.openai.com",
  headers: {},
  models: [],
};

const sampleModel: ModelInfo = {
  id: "gpt-5",
  providerId: CHATGPT_PROVIDER_ID,
  displayName: "GPT-5",
  contextMax: 128000,
  maxOutput: 16384,
  pricing: { input: 0, output: 0 },
  pricingByHand: false,
  supportsEffort: true,
  supportsThinking: false,
  contextSource: "provider_reported",
  supportsImages: true,
  byHand: false,
  enabled: true,
};

describe("ChatGptAuthCard", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    mocks.available.mockReturnValue(true);
    mocks.status.mockResolvedValue({ activeProfileId: null, profiles: [] });
  });

  it("registers chatgpt as a built-in subscription preset", () => {
    expect(isPreset(CHATGPT_PROVIDER_ID)).toBe(true);
    expect(isChatGptSubscription(CHATGPT_PROVIDER_ID)).toBe(true);
    expect(isSubscriptionProvider(CHATGPT_PROVIDER_ID)).toBe(true);
    expect(isSubscriptionProvider("openai")).toBe(false);
    expect(isSubscriptionProvider("anthropic")).toBe(false);
    expect(isSubscriptionProvider(chatgptSpec)).toBe(true);
    expect(isSubscriptionProvider(openaiSpec)).toBe(false);
  });

  it("shows desktop-only notice and hides sign-in button when Tauri is unavailable", () => {
    mocks.available.mockReturnValue(false);
    const html = renderToStaticMarkup(createElement(ChatGptAuthCard));
    expect(html).not.toContain("<button");
    expect(html).toMatch(/desktop app|настольном приложении/i);
  });

  it("renders sign-in button in desktop mode", () => {
    const html = renderToStaticMarkup(createElement(ChatGptAuthCard));
    expect(html).toContain('data-testid="chatgpt-auth-card"');
    expect(html).toMatch(/Sign in with ChatGPT|Войти через ChatGPT/i);
  });
});

describe("Subscription ProviderRow", () => {
  const noop = () => {};

  it("hides API URL, unasked label, and refresh button when disconnected", () => {
    const html = renderToStaticMarkup(
      createElement(ProviderRow, {
        spec: chatgptSpec,
        source: { kind: "not_needed" },
        status: "unasked",
        now: Date.now(),
        muted: false,
        current: false,
        locked: false,
        subscription: { connected: false, subtitle: t("prov.sub_not_connected") },
        onOpen: noop,
        onAsk: noop,
        onEdit: noop,
        onDelete: noop,
      }),
    );
    expect(html).toContain(t("prov.sub_not_connected"));
    expect(html).not.toContain("api.openai.com");
    expect(html).not.toContain(t("prov.unasked"));
    expect(html).not.toContain(t("prov.refresh"));
  });

  it("shows active email, model count, and refresh button when connected", () => {
    const html = renderToStaticMarkup(
      createElement(ProviderRow, {
        spec: { ...chatgptSpec, models: [sampleModel] },
        source: { kind: "not_needed" },
        status: "ready",
        now: Date.now(),
        muted: false,
        current: false,
        locked: false,
        subscription: { connected: true, subtitle: "user@example.com" },
        onOpen: noop,
        onAsk: noop,
        onEdit: noop,
        onDelete: noop,
      }),
    );
    expect(html).toContain("user@example.com");
    expect(html).not.toContain("api.openai.com");
    expect(html).toContain(tp("prov.models_count", 1));
    expect(html).toContain(t("prov.refresh"));
  });

  it("keeps API host and refresh button for standard API providers", () => {
    const html = renderToStaticMarkup(
      createElement(ProviderRow, {
        spec: openaiSpec,
        source: { kind: "keychain" },
        status: "unasked",
        now: Date.now(),
        muted: false,
        current: false,
        locked: false,
        onOpen: noop,
        onAsk: noop,
        onEdit: noop,
        onDelete: noop,
      }),
    );
    expect(html).toContain("api.openai.com");
    expect(html).toContain(t("prov.models_ask"));
  });
});

describe("Subscription ModelsList", () => {
  const noop = () => {};

  it("omits pricing column, no_price filter, and manual add button for subscriptions", () => {
    const html = renderToStaticMarkup(
      createElement(ModelsList, {
        providerId: CHATGPT_PROVIDER_ID,
        baseUrl: "https://api.openai.com",
        protocol: "openai",
        models: [sampleModel],
        busy: false,
        answered: true,
        error: null,
        subscription: true,
        onAsk: noop,
        onModelsChange: noop,
      }),
    );
    expect(html).toContain("prov-table-subscription");
    expect(html).not.toContain(t("prov.table_pricing"));
    expect(html).not.toContain(t("prov.filter_no_price"));
    expect(html).not.toContain(t("prov.add_model_manual"));
  });

  it("keeps pricing column, no_price filter, and manual add button for API providers", () => {
    const html = renderToStaticMarkup(
      createElement(ModelsList, {
        providerId: "openai",
        baseUrl: "https://api.openai.com",
        protocol: "openai",
        models: [sampleModel],
        busy: false,
        answered: true,
        error: null,
        subscription: false,
        onAsk: noop,
        onModelsChange: noop,
      }),
    );
    expect(html).not.toContain("prov-table-subscription");
    expect(html).toContain(t("prov.table_pricing"));
    expect(html).toContain(t("prov.filter_no_price"));
    expect(html).toContain(t("prov.add_model_manual"));
  });
});
