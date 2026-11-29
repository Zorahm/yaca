# Working on Yaca

Yaca is a desktop coding agent: a headless Rust core (`yaca-core`) wrapped by a
Tauri 2 shell with a React 19 + TypeScript UI in `apps/desktop/`. The UI is a pure
function of the core's event stream. Current version: `1.0.9`.

The project was renamed from **edoC** to **Yaca**. The old name survives only in
the migration of data written by earlier builds: `crates/yaca-core/src/legacy.rs`
and `apps/desktop/src/core/legacy.ts`. Everything else says Yaca.

## Layout

```
apps/desktop/src-tauri/  Tauri shell: bridge, prefs, settings, providers, browser pane
apps/desktop/src/core/  frontend client, event reducer (feed.ts), generated bindings
apps/desktop/src/ui/    React components and CSS; design tokens in tokens.css
apps/desktop/src/i18n/  dictionaries: ru (source of keys), en, de, es, fr, ja, ko, pt, zh
apps/android/core/      Android client core, plain Kotlin/JVM: wire types, feed reducer, connection
apps/android/app/       Android app (Compose, Material 3); strings in res/values*/strings_*.xml
crates/yaca-core/       headless core: agent loop, tools, permissions, checkpoints,
                        model router, MCP, LSP, plugins, skills, hooks, store
crates/yaca-cli/        CLI over the core (anything the core does must run from here)
crates/yaca-evals/      evaluation runner
crates/yaca-remote/     the phone client's server (TLS + WebSocket), hosted by the shell and `yaca serve`
evals/                  evaluation tasks and Harbor integration
docs/                   design system (DESIGN.md), product intent (PRODUCT.md), screenshots
.scratch/               local logs and experiment output, ignored by Git
TODO.md                 open questions that wait for a human decision
```

## Commands

```bash
cargo test --workspace --no-fail-fast                          # also regenerates TypeScript bindings
cargo clippy --workspace --all-targets                         # must be warning-free
npm --prefix apps/desktop ci                                   # frontend deps
npm --prefix apps/desktop test                                 # vitest
npm --prefix apps/desktop run build                            # tsc + vite build
npm --prefix apps/desktop run tauri dev                        # dev window
npm --prefix apps/desktop run tauri -- build --bundles nsis    # installer in target/release/bundle/nsis/
(cd apps/android && ./gradlew -p core test)                     # no SDK needed (GRADLE_USER_HOME on D: here)
```

- `apps/desktop/src/core/bindings/*.ts` is generated from Rust by `ts-rs` during `cargo test`.
  Never edit it by hand; change the Rust type and rerun the tests.
- The disk (C:) runs low. Before a big build check free space; below ~5 GB do
  not start a workspace build. Use `CARGO_INCREMENTAL=0` and no debuginfo on the
  workspace crates (`--config "profile.dev.package.yaca-core.debug=0"`, same for
  `yaca-cli`, `yaca-evals`, `yaca-desktop`). Run integration tests in batches and
  delete `target/debug/deps/*.pdb` between them (safe, cargo does not rebuild
  for it). `cargo clean -p yaca-core -p yaca-cli -p yaca-evals -p yaca-desktop`
  frees ~17 GB and keeps compiled dependencies.
- Run the test suite more than once: tests run in parallel and temp directories
  need truly unique names (Windows clocks are coarse enough to repeat a nanosecond).

## Architecture rules

- `yaca-core` knows nothing about windows, webviews or Tauri. In: `Command`.
  Out: `AgentEvent`. If something in the core cannot be exercised from
  `yaca-cli`, UI leaked into it.
- State lives in the core and is sent out whole (`ChangeSetUpdated`,
  `ProcessesUpdated`); the UI never accumulates a second copy of it.
- The UI never lies about state: a running tool pulses, a finished one is
  ticked, irreversible actions ask first. A control that silently does nothing
  is not declared at all. No stubs; if something cannot be finished, record the
  gap in `README.md` and in a comment on the spot, and say so.
- Newtypes over bare `String` for distinct ids (`CallId`, `ProcessId`, `TurnId`).
- `unwrap`/`expect` only where an invariant is proven in an adjacent comment.
- One responsibility per file. Past ~500 lines, split before adding a third thing.
- No copy-paste: extract the second occurrence.
- Events added beyond the existing list are marked in the module header of
  `event.rs`; say so when you add one.

## Decision models

A decision model is not a chat model: it scores a statement and answers with
probabilities. A server that serves one may expose two routes on the same
address, and the core uses both:

- `POST {base_url}/v1/systemone` — the typed route. In:
  `{"model": "m", "state": "…", "questions": {"id": {"type": "noul", "instructions": "…"}}}`
  (or `"type": "choice"` with `"criteria": {key: description}`). Out:
  `{"answers": {"id": {"noul": 0.97}}}`, a choice with
  `{"choice": "key", "probabilities": {…}}`, and a `usage` block priced into
  the aside ledger.
- `POST {base_url}/v1/chat/completions` — ordinary chat, a fallback only.

`SystemOne` (`provider/systemone.rs`) is the client of the typed route. A
404/405/501 there means the server has no such route; that is remembered for the
session, and only then is the chat fallback used. A 400 is the server speaking
the protocol (Ollama's "not a decision model"), not an absent route, and a
failure on a route that exists is never retried in chat.

Which model answers: `routing.json` → `decisionModel`; without a router, the
first model of the `decision` provider preset (`router/attach.rs`).

Who asks it, and what a failure means:

- **Router signals** (`router/decision_model.rs`): every signal in one call,
  typed first. A timeout (the config's `timeoutMs`, 1000 by default), a refusal
  or an unreadable answer makes every signal `Unknown` and the turn goes to
  `default` — routing never loses a message.
- **Auto's reviewer** (`permission/review.rs`): a `noul` score ≥ 0.6 lets a
  command run unasked; the chat fallback answers `SAFE`/`UNSAFE`. Anything that
  is not a clear SAFE — a failure and a timeout included — asks the human.
- **The `Decision` tool** (`tool/decision.rs`): typed first, chat second, a 30 s
  deadline; a failure is an error telling the agent to decide itself.

Page summaries are not decision work: `web_fetch_setup` uses the router's
`default` route, else the session's own model. Never put a chat-shaped task (a
summary, a title) on `decisionModel`: a server that serves only the typed route
answers a chat request with **405 Method Not Allowed** — the page arrives and
its summary does not.

## Language

- Code, identifiers, comments, doc comments, test names, error codes: English.
  Anything an LLM reads (system prompt, tool descriptions, JSON Schema field
  descriptions, skills) is English too.
- No hardcoded Russian anywhere in code, comments or messages. The only Russian
  that stays is the `ru` dictionary, real locale data (language names, plural
  rules, the Russian keyboard layout) and tests of Cyrillic/unicode handling.
- Text a human sees in the feed (tool results in an expanded row, core errors)
  is English in the code. Where the UI can localize it, it is substituted from
  the dictionaries by key; never hardcode another language next to it.
- Every user-facing string goes through i18n keys, never hardcoded in JSX.
  Keys are typed from the Russian dictionary (`apps/desktop/src/i18n/ru`); a new key needs all
  nine locales, and the compiler catches a missing one.
- Comments explain *why* (the decision, a non-obvious constraint), never what
  the code already says.

## Tests

- The main instrument is golden tests of the event stream: `MockProvider`
  replays a recorded model answer and the test asserts the exact `AgentEvent`
  sequence. Model: `crates/yaca-core/tests/permissions.rs`.
- End-to-end tests go through the public API (`spawn`, `Command`, `AgentEvent`).
- Where a tool touches the filesystem or processes, the test touches them too;
  no filesystem mocks.
- The feed reducer and dictionaries are pure functions tested with vitest.
- Known flaky under load: `commands.rs::a_background_command_that_ends_mid_turn_...`
  (passes alone).

## Design

Read `docs/DESIGN.md` before touching UI. Short version: "graphite and teal" in
`apps/desktop/src/ui/tokens.css`; use tokens, never raw colours; one accent (teal) for what is
yours or needs you; motion only as state pulses and short layer transitions;
density is a principle; hover is never the only way to a control. The
theme values in code are `paper` (light, default), `night` (dark) and `system`;
these are legacy names, do not rename them without a data migration.

## Windows installer

- NSIS config is in `apps/desktop/src-tauri/tauri.conf.json`; Windows-only overrides
  (frameless window) in the adjacent `tauri.windows.conf.json`.
- `apps/desktop/src-tauri/windows/hooks.nsh` must stay UTF-8 **with BOM**, otherwise NSIS
  reads the Russian text in the ANSI code page.
- Installer art is produced by `apps/desktop/scripts/installer_art.py`.

## Release

`.github/workflows/release.yml` runs on a `v*` tag, checks that the tag equals
`apps/desktop/src-tauri/tauri.conf.json` `version`, runs `npm test`, builds and creates a
**draft** release. Tags with a suffix are marked as pre-releases.
Versions live in the root `Cargo.toml` and `Cargo.lock` and in the desktop
`package.json`, `package-lock.json` and `tauri.conf.json`; bump them together.
The matrix builds Windows (NSIS), macOS (dmg, Apple silicon and Intel, unsigned)
and Linux (deb, AppImage) into one draft release. Linux needs `libdbus-1-dev`
even for `yaca-core` (the keyring's Secret Service); the workflow installs it.
The update check picks the asset by file suffix and processor name
(`crates/yaca-core/src/update.rs`), so keep Tauri's default asset names.
Only the core was compiled and tested on Linux (Ubuntu 24.04); the macOS and
Linux bundles, and the Tauri shell off Windows, have never been built.

The app installs updates through `tauri-plugin-updater`, pinned to `~2.12` (the
last release on Tauri 2.11; 2.13 needs 2.12 and its wry breaks the browser
column). It reads `latest.json` of the release the check found, by tag, and
nothing else: a release published without that file is offered with its page
instead. The manifest and the `.sig` files come from
`apps/desktop/src-tauri/tauri.updater.conf.json` (`createUpdaterArtifacts`), which only CI
merges in. A local `npx tauri build` from `apps/desktop` needs no signing key. CI reads
`TAURI_SIGNING_PRIVATE_KEY` from the repository secrets (the key has no
password, so there is no password secret); its public half is
`plugins.updater.pubkey` in `tauri.conf.json`. Changing that key means no
installed build can verify anything published after it.

## Git

The owner's rules apply (load the `zowork:solo-git` skill before any git action):
commit only on an explicit command, push only on an explicit command, no PRs, no
branches. `AGENTS.md` is a symlink to this file; keep it so.

## Working style

- Design talk goes in chat, not files. Do not add plans, specs or reports to the
  repository. `TODO.md` is the exception: open questions that wait for a human.
- When code and a spec disagree, say so in a sentence and follow the user.
- Discuss deviations from the intended behaviour instead of deciding silently.
- Verify before claiming done: run the tests, build the thing, look at the
  result. Report failures with their output.
