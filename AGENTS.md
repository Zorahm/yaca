# AGENTS.md

Yaca is a desktop coding agent: a headless Rust core (`yaca-core`) wrapped by a Tauri 2 shell with a React 19 + TypeScript UI in `apps/desktop/`. The UI is a pure projection of the core's `AgentEvent` stream.

The project was renamed from **edoC** to **Yaca**. The old name survives only in data migration (`crates/yaca-core/src/legacy.rs`, `apps/desktop/src/core/legacy.ts`).

## Commands

```bash
cargo test --workspace --no-fail-fast                        # also regenerates TS bindings
cargo test -p yaca-core --test permissions                   # run a single integration suite
cargo clippy --workspace --all-targets                       # must be warning-free
npm --prefix apps/desktop ci                                 # install frontend deps
npm --prefix apps/desktop test                               # vitest
npm --prefix apps/desktop run build                          # tsc + vite build
npm --prefix apps/desktop run tauri dev                      # dev window
npm --prefix apps/desktop run tauri -- build --bundles nsis  # installer in target/release/bundle/nsis/
(cd apps/android && ./gradlew -p core test)                  # Android core only; no SDK needed
```

- **Generated bindings:** `cargo test` exports `apps/desktop/src/core/bindings/*.ts` via `ts-rs` (configured in `.cargo/config.toml`). Never edit bindings by hand; update the Rust type and rerun `cargo test`.
- **Disk space (`C:`):** Check free space before big builds; below ~5 GB do not start a workspace build. Use `CARGO_INCREMENTAL=0` and disable debuginfo on workspace crates (`--config "profile.dev.package.yaca-core.debug=0"`, same for `yaca-cli`, `yaca-evals`, `yaca-remote`, `yaca-desktop`). Run integration tests in batches and delete `target/debug/deps/*.pdb` between runs (safe; cargo does not rebuild). `cargo clean -p yaca-core -p yaca-cli -p yaca-evals -p yaca-remote -p yaca-desktop` frees ~17 GB while keeping compiled deps.
- **Windows temp dirs:** Tests run in parallel and Windows clocks are coarse; temp directories must use truly unique names.

## Repository Layout

```text
crates/yaca-core/          Headless core: agent loop, tools, permissions, checkpoints,
                           router, MCP, LSP, plugins, skills, hooks, store, computer/
crates/yaca-core/prompts/  System, subagent, and compaction prompt templates
crates/yaca-cli/           Headless CLI & `yaca serve` (core parity target)
crates/yaca-remote/        Phone TLS + WebSocket server (shared by desktop & `yaca serve`)
crates/yaca-evals/         Evaluation runner (`evals/` holds tasks & Harbor integration)
apps/desktop/src-tauri/    Tauri shell: bridge, prefs, settings, providers, browser/, computer_overlay/
apps/desktop/src/          Frontend client & reducer (`core/`), components & CSS (`ui/`), locales (`i18n/`)
apps/android/              Kotlin/JVM `core/` + Compose Material 3 `app/` (`res/values*/strings_*.xml`)
docs/                      Design system (`DESIGN.md`), product intent (`PRODUCT.md`), System One guide (`SYSTEM_ONE.md`), screenshots
.scratch/                  Local logs and experiment output (gitignored)
```

## Architecture & Code Rules

- **Headless core:** `yaca-core` knows nothing about windows, webviews, or Tauri (`Command` in, `AgentEvent` out). Anything in the core must be exercisable from `yaca-cli`.
- **Single source of truth:** State lives in the core and is emitted as whole snapshots (`ChangeSetUpdated`, `ProcessesUpdated`, `McpUpdated`, `LspUpdated`, `QueueUpdated`); never accumulate a second copy in the UI.
- **Honest UI & no stubs:** Running tools pulse, finished tools tick, irreversible actions ask first, and controls that silently do nothing are never declared. If something cannot be finished, document the gap in `README.md` and an inline comment, and report it.
- **Rust conventions:**
  - Use newtypes over bare `String` for distinct IDs (`CallId`, `ProcessId`, `TurnId`).
  - Use `unwrap`/`expect` only where the invariant is proven in an adjacent comment.
  - Keep one responsibility per file; past ~500 lines, split before adding a third concern.
  - Extract duplicated logic on the second occurrence.
  - Document any new `AgentEvent` variant in the module header of `crates/yaca-core/src/event.rs` and mention it when reporting changes.

## Language & i18n

- Code, identifiers, comments, doc comments, tests, error codes, and anything an LLM reads (system prompts, tool descriptions, JSON Schema descriptions, skills) must be English.
- Core feed strings and errors are English in Rust; localized UI text is mapped from i18n keys.
- No hardcoded Russian anywhere in code, comments, or JSX—only `apps/desktop/src/i18n/ru/`, real locale metadata (language names, plural rules, Russian keyboard layout), and Cyrillic/Unicode tests.
- `apps/desktop/src/i18n/ru/` is the typed source of keys across all 9 locales (`ru`, `en`, `de`, `es`, `fr`, `ja`, `ko`, `pt`, `zh`); every new key must be added to all nine so TypeScript compiles.
- Follow per-language style and terminology rules in `apps/desktop/src/i18n/<locale>/RULES.md` (starting with `ru/RULES.md`) when adding or editing UI strings across Desktop, Android, and the installer.
- Comments explain *why* (constraints, decisions), never *what*.

## UI & Design

- Read `docs/DESIGN.md` before modifying UI.
- Follow the graphite-and-teal token system in `apps/desktop/src/ui/tokens.css`; never hardcode raw colors. Teal marks what is yours or needs your attention.
- Preserve density, avoid hover-only controls, and restrict motion to state pulses and short layer transitions.
- Theme values `paper` (light, default), `night` (dark), and `system` are legacy persisted names—do not rename them without a data migration.

## Subsystem Gotchas

- **Decision models (`SystemOne` vs chat) — see [`docs/SYSTEM_ONE.md`](docs/SYSTEM_ONE.md):**
  - `crates/yaca-core/src/provider/systemone.rs` tries `POST {base_url}/v1/systemone` first; `POST {base_url}/v1/chat/completions` is fallback-only (gated by `decision.json` `allowChatFallback`). Only `404`/`405`/`501` on non-`Protocol::Decision` providers marks the typed route absent for the session; `Protocol::Decision` never falls back to chat, and `400` is a protocol rejection never retried in chat.
  - Model selection (`crates/yaca-core/src/decision.rs` `resolve_model`): disabled -> `decision.json` `model` (strict, no silent substitution) -> `routing.json` `decisionModel` -> `decision` preset -> other `Protocol::Decision` providers -> `decision: true` models on mixed providers.
  - Callers: **Router signals** (`router/decision_model.rs`, `timeoutMs` default `1000`) -> `Unknown` / `default` on any failure; **Auto reviewer** (`permission/review.rs`, `noul >= 0.6`, 15 s timeout) -> ask human on anything not clearly safe; **`Decision` tool** (`tool/decision.rs`, 30 s timeout) -> tool error telling the agent to decide itself.
  - Never send chat-shaped tasks (`web_fetch_setup`, summaries, titles) to `decisionModel` (typed-only servers return `405 Method Not Allowed`).
- **Windows-only & platform surfaces:** Browser column uses WebView2 (Windows-only). Computer Use (`crates/yaca-core/src/computer/`, `apps/desktop/src-tauri/src/computer_overlay/`) has Windows UIA and overlay support while macOS/Linux backends are untested; actions run through the Decision/session safety auto-reviewer even in `Mode::Manual` (escalating ambiguous or risky actions to human confirmation; see `crates/yaca-core/src/session/asking.rs`), and the `Esc` / `Ctrl+Alt+F12` emergency stop is preserved.
- **Windows installer & releases:**
  - Config lives in `apps/desktop/src-tauri/tauri.conf.json`, Windows overrides in `tauri.windows.conf.json`, CI updater flags in `tauri.updater.conf.json`, art via `apps/desktop/scripts/installer_art.py`.
  - `apps/desktop/src-tauri/windows/hooks.nsh` **must** stay UTF-8 **with BOM** so NSIS reads Russian installer strings properly.
  - Keep `tauri-plugin-updater` pinned to `~2.12` and `tauri-plugin-window-state` to `~2.4.1` (newer `wry` breaks the WebView2 browser column).
  - Keep Tauri's default release asset names (`crates/yaca-core/src/update.rs` matches by suffix and arch). Linux builds need `libdbus-1-dev` (keyring Secret Service).
  - Bump versions together in `Cargo.toml`, `Cargo.lock`, `apps/desktop/package.json`, `apps/desktop/package-lock.json`, `apps/desktop/src-tauri/tauri.conf.json`, and `apps/android/app/build.gradle.kts`. Pushing a matching `v*` tag triggers `.github/workflows/release.yml` (creates a draft release; `TAURI_SIGNING_PRIVATE_KEY` has no password; macOS/Linux bundles are untested).

## Testing

- Prefer golden event-stream tests using `MockProvider` asserting exact `AgentEvent` sequences (model: `crates/yaca-core/tests/permissions.rs`).
- Write end-to-end core tests through the public API (`spawn`, `Command`, `AgentEvent`); touch real files and processes with no filesystem mocks.
- Test pure TS reducers and i18n helpers with `vitest`. Android core tests validate JSONL fixture roundtrips in `apps/android/core/src/test/resources/fixtures/`.
- Known flaky under load (passes standalone): `commands.rs::a_background_command_that_ends_mid_turn_is_reported_with_the_next_step`.

## Git & Working Style

- Solo git rules: commit only on an explicit command, push only on an explicit command, no PRs, no branches (load `zowork:solo-git` if available).
- `CLAUDE.md` is a symlink to this file; keep `AGENTS.md` as the single source of truth.
- Keep design discussion in chat; do not add plans, specs, or reports to the repository.
- If code and a spec disagree, note it in one sentence and follow the user; discuss deviations instead of deciding silently.
- Verify before claiming done: run the relevant tests/builds and report any failures with their output.
