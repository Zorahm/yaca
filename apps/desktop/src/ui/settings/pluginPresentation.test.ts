import { describe, expect, it } from "vitest";
import {
  catalogEntryRepoUrl,
  categoryIconKind,
  compactPluginPath,
  detectInstallSourceKind,
  hasExecutableComponents,
  marketplaceSourceTarget,
  newerPluginVersion,
  pluginMonogram,
  showMarketplaceSource,
  showPluginSourceBadge,
} from "./pluginPresentation";

describe("plugin presentation", () => {
  it("abbreviates the home directory and keeps the plugin name", () => {
    expect(compactPluginPath("C:/Users/test/.claude/plugins/marketplaces/local-desktop-app-uploads/plugins/zowork"))
      .toBe("~/.claude/plugins/…/zowork");
    expect(compactPluginPath("C:\\Users\\test\\plugins\\short")).toBe("~/plugins/short");
  });
  it("does not advertise downgrades or opaque revisions as updates", () => {
    expect(newerPluginVersion("0.6.0", "0.7.0")).toBe(true);
    expect(newerPluginVersion("0.7.0", "0.6.0")).toBe(false);
    expect(newerPluginVersion("1.0.0-beta", "1.0.0")).toBe(true);
    expect(newerPluginVersion("1.0.0+build-1", "1.0.0")).toBe(false);
    expect(newerPluginVersion("1.0.0-alpha.1", "1.0.0-alpha.2")).toBe(true);
    expect(newerPluginVersion("abcdef", "123456")).toBe(false);
  });
  it("uses browser URLs for repositories and paths for local sources", () => {
    expect(marketplaceSourceTarget("anthropics/claude-plugins-official")).toEqual({ kind: "url", value: "https://github.com/anthropics/claude-plugins-official" });
    expect(marketplaceSourceTarget("git@github.com:owner/repo.git")).toEqual({ kind: "url", value: "https://github.com/owner/repo" });
    expect(marketplaceSourceTarget("C:/plugins/local")).toEqual({ kind: "path", value: "C:/plugins/local" });
    expect(marketplaceSourceTarget("javascript:alert(1)")).toBeNull();
  });
  it("hides a repository source that repeats the marketplace name", () => {
    expect(showMarketplaceSource("claude-plugins-official", "anthropics/claude-plugins-official")).toBe(false);
    expect(showMarketplaceSource("impeccable", "https://github.com/owner/another.git")).toBe(true);
    expect(showMarketplaceSource("impeccable", "https://github.com/owner/impeccable.git")).toBe(true);
  });
  it("detects omni-input source kinds live", () => {
    expect(detectInstallSourceKind("")).toBeNull();
    expect(detectInstallSourceKind("owner/repo")).toBe("github");
    expect(detectInstallSourceKind("https://github.com/anthropics/skills")).toBe("github");
    expect(detectInstallSourceKind("git@github.com:owner/repo.git")).toBe("github");
    expect(detectInstallSourceKind("npx skills add vercel-labs/agent-skills")).toBe("skills");
    expect(detectInstallSourceKind("npx -y skills add https://github.com/a/b")).toBe("skills");
    expect(detectInstallSourceKind("https://skills.sh/foo/bar")).toBe("skills");
    expect(detectInstallSourceKind("/plugin install foo@bar")).toBe("cli");
    expect(detectInstallSourceKind("/plugin marketplace add owner/repo")).toBe("cli");
    expect(detectInstallSourceKind("claude plugin install foo")).toBe("cli");
    expect(detectInstallSourceKind("C:\\Plugins\\demo")).toBe("local");
    expect(detectInstallSourceKind("~/plugins/demo")).toBe("local");
    expect(detectInstallSourceKind("./local-plugin")).toBe("local");
    expect(detectInstallSourceKind("/home/user/plugins/demo")).toBe("local");
    expect(detectInstallSourceKind("https://example.com/marketplace.json")).toBe("url");
    expect(detectInstallSourceKind("just-a-word")).toBeNull();
  });
  it("suppresses redundant source badges that match the plugin name", () => {
    expect(showPluginSourceBadge("impeccable", "impeccable")).toBe(false);
    expect(showPluginSourceBadge("zowork", "owner/zowork")).toBe(false);
    expect(showPluginSourceBadge("zowork", "owner/zowork.git")).toBe(false);
    expect(showPluginSourceBadge("zowork", "claude-plugins-official")).toBe(true);
    expect(showPluginSourceBadge("zowork", null)).toBe(false);
  });
  it("resolves catalog entry repository links and executable component checks", () => {
    expect(
      catalogEntryRepoUrl(
        { homepage: "https://example.com/plugin", source: "./plugin", marketplace: "mkt" },
        [{ name: "mkt", source: "anthropics/mkt" }],
      ),
    ).toBe("https://example.com/plugin");
    expect(
      catalogEntryRepoUrl(
        { homepage: null, source: "./plugin", marketplace: "mkt" },
        [{ name: "mkt", source: "anthropics/mkt" }],
      ),
    ).toBe("https://github.com/anthropics/mkt");
    expect(hasExecutableComponents({ hooks: [], mcpServers: [], lspServers: [] })).toBe(false);
    expect(hasExecutableComponents({ hooks: [{}], mcpServers: [], lspServers: [] })).toBe(true);
    expect(categoryIconKind("Security")).toBe("security");
    expect(categoryIconKind("UI Design")).toBe("design");
    expect(categoryIconKind("CustomStuff")).toBe("monogram");
    expect(pluginMonogram("superpowers")).toBe("S");
  });
});
