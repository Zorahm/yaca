/**
 * Which grammar to use for a piece of code, and loading it from the bundle.
 *
 * Only the mapping here is synchronous; every parser is fetched with a
 * dynamic `import()` so Vite code-splits each grammar into its own chunk.
 * Nothing is fetched over the network — grammars load from the local bundle
 * that ships with the app, even fully offline.
 *
 * Until a parser arrives the caller renders plain text; when it lands, the
 * component re-renders with highlighting. A blocked render path is never
 * traded for earlier color: an awaited parser would postpone first paint of
 * every diff.
 */

import type { Parser } from "@lezer/common";

/** Language ids are internal keys; only `languageOf` and `fenceOf` mint them. */
export type LanguageId =
  | "javascript"
  | "javascript-jsx"
  | "typescript"
  | "typescript-tsx"
  | "rust"
  | "python"
  | "css"
  | "html"
  | "xml"
  | "json"
  | "markdown"
  | "toml"
  | "yaml"
  | "shell"
  | "powershell"
  | "sql"
  | "go"
  | "c"
  | "cpp"
  | "java"
  | "kotlin"
  | "csharp"
  | "ruby"
  | "dockerfile"
  | "diff"
  | "properties"
  | "swift"
  | "lua"
  | "protobuf";

/**
 * Extension → language, lowercase extension without the dot. Kept offline and
 * lazy-loaded per grammar chunk.
 */
const EXTENSIONS: ReadonlyMap<string, LanguageId> = new Map([
  ["js", "javascript"],
  ["mjs", "javascript"],
  ["cjs", "javascript"],
  ["jsx", "javascript-jsx"],
  ["ts", "typescript"],
  ["mts", "typescript"],
  ["cts", "typescript"],
  ["tsx", "typescript-tsx"],
  ["rs", "rust"],
  ["py", "python"],
  ["pyi", "python"],
  ["css", "css"],
  ["scss", "css"],
  ["less", "css"],
  ["html", "html"],
  ["htm", "html"],
  ["xhtml", "html"],
  ["xml", "xml"],
  ["svg", "xml"],
  ["xsl", "xml"],
  ["plist", "xml"],
  ["csproj", "xml"],
  ["json", "json"],
  ["jsonc", "json"],
  ["jsonl", "json"],
  ["ndjson", "json"],
  ["geojson", "json"],
  ["ipynb", "json"],
  ["md", "markdown"],
  ["markdown", "markdown"],
  ["mdown", "markdown"],
  ["mkd", "markdown"],
  ["mdx", "markdown"],
  ["toml", "toml"],
  ["yaml", "yaml"],
  ["yml", "yaml"],
  ["sh", "shell"],
  ["bash", "shell"],
  ["zsh", "shell"],
  ["ps1", "powershell"],
  ["psm1", "powershell"],
  ["psd1", "powershell"],
  ["sql", "sql"],
  ["go", "go"],
  ["c", "c"],
  ["h", "c"],
  ["cc", "cpp"],
  ["cpp", "cpp"],
  ["cxx", "cpp"],
  ["hpp", "cpp"],
  ["hh", "cpp"],
  ["java", "java"],
  ["kt", "kotlin"],
  ["kts", "kotlin"],
  ["cs", "csharp"],
  ["rb", "ruby"],
  ["dockerfile", "dockerfile"],
  ["diff", "diff"],
  ["patch", "diff"],
  ["ini", "properties"],
  ["conf", "properties"],
  ["cfg", "properties"],
  ["properties", "properties"],
  ["env", "properties"],
  ["swift", "swift"],
  ["lua", "lua"],
  ["proto", "protobuf"],
]);

/** Fenced-code info strings → language. Aliases a model actually writes. */
const FENCES: ReadonlyMap<string, LanguageId> = new Map([
  ["js", "javascript"],
  ["jsx", "javascript-jsx"],
  ["javascript", "javascript"],
  ["mjs", "javascript"],
  ["cjs", "javascript"],
  ["ts", "typescript"],
  ["tsx", "typescript-tsx"],
  ["typescript", "typescript"],
  ["rs", "rust"],
  ["rust", "rust"],
  ["py", "python"],
  ["python", "python"],
  ["css", "css"],
  ["scss", "css"],
  ["less", "css"],
  ["html", "html"],
  ["htm", "html"],
  ["xml", "xml"],
  ["svg", "xml"],
  ["json", "json"],
  ["jsonc", "json"],
  ["jsonl", "json"],
  ["md", "markdown"],
  ["markdown", "markdown"],
  ["toml", "toml"],
  ["yaml", "yaml"],
  ["yml", "yaml"],
  ["sh", "shell"],
  ["bash", "shell"],
  ["shell", "shell"],
  ["zsh", "shell"],
  ["ps1", "powershell"],
  ["pwsh", "powershell"],
  ["powershell", "powershell"],
  ["sql", "sql"],
  ["go", "go"],
  ["golang", "go"],
  ["c", "c"],
  ["cpp", "cpp"],
  ["c++", "cpp"],
  ["cxx", "cpp"],
  ["java", "java"],
  ["kt", "kotlin"],
  ["kotlin", "kotlin"],
  ["cs", "csharp"],
  ["csharp", "csharp"],
  ["c#", "csharp"],
  ["rb", "ruby"],
  ["ruby", "ruby"],
  ["dockerfile", "dockerfile"],
  ["docker", "dockerfile"],
  ["diff", "diff"],
  ["patch", "diff"],
  ["ini", "properties"],
  ["properties", "properties"],
  ["env", "properties"],
  ["swift", "swift"],
  ["lua", "lua"],
  ["proto", "protobuf"],
  ["protobuf", "protobuf"],
]);

/** Language for a file path, or `null` when no grammar is worth loading. */
export function languageOf(path: string): LanguageId | null {
  const name = path.split(/[\\/]/).pop() ?? "";
  const dot = name.lastIndexOf(".");
  if (dot < 1) return null;
  return EXTENSIONS.get(name.slice(dot + 1).toLowerCase()) ?? null;
}

/** Language for the info string after a ``` fence, or `null`. */
export function fenceOf(info: string): LanguageId | null {
  return FENCES.get(info.toLowerCase()) ?? null;
}

const legacy = (load: () => Promise<import("@codemirror/language").StreamParser<unknown>>) => () =>
  Promise.all([import("@codemirror/language"), load()]).then(
    ([language, parser]) => language.StreamLanguage.define(parser).parser,
  );

// Each loader resolves a Parser synchronously from the module it imports —
// Lezer parsers and `StreamLanguage.define(...).parser` parse without await.
const LOADERS: Readonly<Record<LanguageId, () => Promise<Parser>>> = {
  javascript: () => import("@lezer/javascript").then((m) => m.parser),
  "javascript-jsx": () =>
    import("@lezer/javascript").then((m) => m.parser.configure({ dialect: "jsx" })),
  typescript: () =>
    import("@lezer/javascript").then((m) => m.parser.configure({ dialect: "ts" })),
  "typescript-tsx": () =>
    import("@lezer/javascript").then((m) => m.parser.configure({ dialect: "ts,jsx" })),
  rust: () => import("@lezer/rust").then((m) => m.parser),
  python: () => import("@lezer/python").then((m) => m.parser),
  css: () => import("@lezer/css").then((m) => m.parser),
  html: () => import("@lezer/html").then((m) => m.parser),
  json: () => import("@lezer/json").then((m) => m.parser),
  markdown: () => import("@lezer/markdown").then((m) => m.parser),
  // Stream-derived languages: the legacy mode is wrapped the same way the
  // editor does it, and the resulting parser produces ordinary Lezer trees.
  xml: legacy(() => import("@codemirror/legacy-modes/mode/xml").then((m) => m.xml)),
  toml: legacy(() => import("@codemirror/legacy-modes/mode/toml").then((m) => m.toml)),
  yaml: legacy(() => import("@codemirror/legacy-modes/mode/yaml").then((m) => m.yaml)),
  shell: legacy(() => import("@codemirror/legacy-modes/mode/shell").then((m) => m.shell)),
  powershell: legacy(() =>
    import("@codemirror/legacy-modes/mode/powershell").then((m) => m.powerShell),
  ),
  sql: legacy(() => import("@codemirror/legacy-modes/mode/sql").then((m) => m.standardSQL)),
  go: legacy(() => import("@codemirror/legacy-modes/mode/go").then((m) => m.go)),
  c: legacy(() => import("@codemirror/legacy-modes/mode/clike").then((m) => m.c)),
  cpp: legacy(() => import("@codemirror/legacy-modes/mode/clike").then((m) => m.cpp)),
  java: legacy(() => import("@codemirror/legacy-modes/mode/clike").then((m) => m.java)),
  kotlin: legacy(() => import("@codemirror/legacy-modes/mode/clike").then((m) => m.kotlin)),
  csharp: legacy(() => import("@codemirror/legacy-modes/mode/clike").then((m) => m.csharp)),
  ruby: legacy(() => import("@codemirror/legacy-modes/mode/ruby").then((m) => m.ruby)),
  dockerfile: legacy(() =>
    import("@codemirror/legacy-modes/mode/dockerfile").then((m) => m.dockerFile),
  ),
  diff: legacy(() => import("@codemirror/legacy-modes/mode/diff").then((m) => m.diff)),
  properties: legacy(() =>
    import("@codemirror/legacy-modes/mode/properties").then((m) => m.properties),
  ),
  swift: legacy(() => import("@codemirror/legacy-modes/mode/swift").then((m) => m.swift)),
  lua: legacy(() => import("@codemirror/legacy-modes/mode/lua").then((m) => m.lua)),
  protobuf: legacy(() => import("@codemirror/legacy-modes/mode/protobuf").then((m) => m.protobuf)),
};

const resolved = new Map<LanguageId, Promise<Parser | null>>();

/**
 * Parser for a language, loaded once and reused. `null` means known to be
 * broken: the caller keeps rendering plain text instead of retrying forever.
 */
export function parserOf(language: LanguageId): Promise<Parser | null> {
  let promise = resolved.get(language);
  if (promise === undefined) {
    promise = LOADERS[language]().catch(() => null);
    resolved.set(language, promise);
  }
  return promise;
}
