# Acknowledgments

Yaca stands on the work of the open-source community, open protocol authors, tool builders, and AI ecosystems. Thank you to everyone who created, maintains, and documents the projects listed below.

---

## Core & Desktop Shell (Rust)

- **[Tauri](https://tauri.app/)** (`tauri`, `tauri-build`, `tauri-plugin-dialog`, `tauri-plugin-opener`, `tauri-plugin-updater`, `tauri-plugin-window-state`) — Application shell, multi-webview windowing, system tray, window state persistence, and signed auto-updates.
- **[Tokio](https://tokio.rs/)** (`tokio`, `tokio-stream`, `tokio-util`, `futures-util`) — Asynchronous runtime, channels, timers, process control, and cancellation.
- **[Serde](https://serde.rs/)** (`serde`, `serde_json`) & **[ts-rs](https://github.com/Aleph-Alpha/ts-rs)** — JSON/wire serialization and automatic Rust-to-TypeScript type generation (`apps/desktop/src/core/bindings/`).
- **[reqwest](https://github.com/seanmonstar/reqwest)**, **[rustls](https://github.com/rustls/rustls)** (`tokio-rustls`, `rcgen`), & **[tokio-tungstenite](https://github.com/snapview/tokio-tungstenite)** — Streaming HTTP/TLS provider requests, WebSocket remote server, and self-signed pairing certificates.
- **[clap](https://github.com/clap-rs/clap)**, **[anyhow](https://github.com/dtolnay/anyhow)**, **[thiserror](https://github.com/dtolnay/thiserror)**, & **[tracing](https://github.com/tokio-rs/tracing)** (`tracing-subscriber`) — Command-line parsing (`yaca`), structured errors, and diagnostics.
- **[ignore](https://github.com/BurntSushi/ripgrep/tree/master/crates/ignore)**, **[globset](https://github.com/BurntSushi/ripgrep/tree/master/crates/globset)**, **[regex](https://github.com/rust-lang/regex)**, & **[similar](https://github.com/mitsuhiko/similar)** — `.gitignore`-aware project traversal, glob matching, text search, and inline diffs.
- **[htmd](https://github.com/letmutex/htmd)**, **[pdf-extract](https://github.com/jrmuizel/pdf-extract)**, **[quick-xml](https://github.com/tafia/quick-xml)**, **[zip](https://github.com/zip-rs/zip-next)**, **[yaml-rust2](https://github.com/Ethiraric/yaml-rust2)**, **[encoding_rs](https://github.com/hsivonen/encoding_rs)**, & **[image](https://github.com/image-rs/image)** — HTML-to-Markdown conversion (`WebFetch` & browser reading), pure-Rust PDF and Office Open XML (`.docx`, `.xlsx`, `.pptx`) extraction, YAML frontmatter parsing, legacy Windows OEM codepage decoding, and image handling.
- **[keyring](https://github.com/hwchen/keyring-rs)**, **[blake3](https://github.com/BLAKE3-team/BLAKE3)**, **[sha2](https://github.com/RustCrypto/hashes)**, **[qrcode](https://github.com/kennytm/qrcode-rust)**, **[if-addrs](https://github.com/messense/if-addrs)**, & **[notify-rust](https://github.com/hoodie/notify-rust)** — System credential storage, hashing and OAuth PKCE, phone pairing QR codes and LAN discovery, and desktop notifications.
- **[windows](https://github.com/microsoft/windows-rs)** / **[windows-sys](https://github.com/microsoft/windows-rs)** & **[webview2-com](https://github.com/tauri-apps/webview2-rs)** — Direct Win32/COM access for Windows UI Automation, Direct2D overlays, Job Object process isolation, and the embedded WebView2 browser column.

## Desktop Interface & Typography (TypeScript / React)

- **[React](https://react.dev/)**, **[TypeScript](https://www.typescriptlang.org/)**, **[Vite](https://vite.dev/)**, & **[Vitest](https://vitest.dev/)** — Desktop frontend stack and unit test runner.
- **[Radix UI](https://www.radix-ui.com/)** (`radix-ui`) — Accessible dialogs, menus, and select primitives.
- **[Virtua](https://github.com/inokawa/virtua)** — Virtualized scrolling for long conversation feeds.
- **[Lezer](https://lezer.codemirror.net/)** (`@lezer/common`, `@lezer/highlight`, and built-in Lezer grammars) & **[CodeMirror](https://codemirror.net/)** (`@codemirror/language`, `@codemirror/legacy-modes`) — Bundled offline syntax highlighting across code blocks and file diffs (using Lezer parsers together with CodeMirror's `StreamLanguage` and legacy modes rather than the CodeMirror editor component).
- **[Fontsource](https://fontsource.org/)** — Self-hosted typography packages for **[Onest](https://fontsource.org/fonts/onest)** (interface and prose) and **[JetBrains Mono](https://fontsource.org/fonts/jetbrains-mono)** (code, diffs, and terminal output).

## Icons & Brand Artwork

- **[Phosphor Icons](https://phosphoricons.com/)** (`@phosphor-icons/react`) — Primary interface icon set across the desktop application. Yaca's custom panel toggle icons (`apps/desktop/src/ui/yaca-icons/`) are drawn to match Phosphor's stroke geometry.
- **[Devicons](https://github.com/vorillaz/devicons)** (`@dev.icons/react`) — Monochrome brand marks for AI providers (OpenAI, Anthropic, Google AI Studio, OpenRouter, DeepSeek, z.ai) and the MCP protocol.
- **[Material Icons](https://fonts.google.com/icons)** (`material-icons-extended`) — Iconography in the Android companion app.
- **Yaca Brand & Installer Artwork** — Custom Yaca emblem, wordmark, and animated mascot (`apps/desktop/public/Yaca/`), with NSIS installer bitmaps generated via **[Pillow](https://python-pillow.org/)** (`apps/desktop/scripts/installer_art.py`).

## Android Companion Client (Kotlin)

- **[Kotlin](https://kotlinlang.org/)**, **[kotlinx.coroutines](https://github.com/Kotlin/kotlinx.coroutines)**, & **[kotlinx.serialization](https://github.com/Kotlin/kotlinx.serialization)** — Shared JVM core (`apps/android/core/`) and async wire client.
- **[Jetpack Compose](https://developer.android.com/compose)** & **Material 3** (`androidx.compose.*`, Navigation, Lifecycle, DataStore) — Mobile UI and local preferences.
- **[OkHttp](https://square.github.io/okhttp/)** — TLS + WebSocket transport with certificate pinning.
- **[CameraX](https://developer.android.com/training/camerax)** & **[Google ML Kit Barcode Scanning](https://developers.google.com/ml-kit/vision/barcode-scanning)** — Camera preview and pairing QR code scanning.

## Computer Use, Browser & Platform Drivers

- **[Antigravity Computer Use](https://github.com/shayann07/antigravity-computer-use)** — Conceptual inspiration for desktop automation that observes the screen and accessibility tree, then drives real applications. Yaca rewrites this approach for the Rust `yaca-core` engine and its native Windows, macOS, and Linux backends; licensed under MIT.
- **[CUA Driver (`trycua/cua`)](https://github.com/trycua/cua)** — `cua-driver` (`cua-driver mcp`) integrated over stdio as an optional Computer Use backend for background-first desktop automation across macOS, Windows, and Linux without taking over the user's cursor.
- **Platform Native Backends & Sandboxing** — Microsoft **WebView2** and **Windows UI Automation (`IUIAutomation`) / Direct2D** on Windows; `osascript`, `screencapture`, and `sandbox-exec` on macOS; `xdotool`, `wmctrl`, `xrandr`, `scrot`, `grim`, and `bubblewrap` (`bwrap`) on Linux.

## Protocols, Standards, Skills & Ecosystem

- **[Model Context Protocol (MCP)](https://modelcontextprotocol.io/)** — Open standard for external tool servers (stdio, Streamable HTTP, and OAuth).
- **[Language Server Protocol (LSP)](https://microsoft.github.io/language-server-protocol/)** & Language Servers — Standard code intelligence backed by `rust-analyzer`, `typescript-language-server`, `pyright`, and `gopls`.
- **[Agent Skills](https://agentskills.io/)** & **[Anthropic's Skills](https://github.com/anthropics/skills)** — Yaca's bundled `docx`, `xlsx`, `pptx`, and `pdf` document skills adapt material from Anthropic's `skills` repository (licensed under Apache-2.0; see [ANTHROPIC-LICENSE.txt](crates/yaca-core/bundled/skills/ANTHROPIC-LICENSE.txt)) alongside workflows from **[AgentChat](https://github.com/Zorahm/AgentChat)** and compatibility with **Claude Code**, **[Agent Plugins](https://agent-plugins.org/)**, and **`skills.sh`**.
- **[models.dev](https://models.dev/)** (`https://models.dev/api.json`) — Public model metadata and pricing catalog used to enrich discovered provider models (context windows, output limits, token/cache pricing, reasoning/tool capabilities, and input modalities) when a provider's API omits them, and as the fallback catalog in standalone preview mode (supplemented by OpenRouter's public models list).
- **AI Providers & Web Search** — Protocol and ecosystem support for Anthropic, OpenAI, Google AI Studio, OpenRouter, DeepSeek, z.ai, local inference servers (such as Ollama, llama.cpp, and vLLM), and search engines used by `WebSearch` (DuckDuckGo, Startpage, Wikipedia, Brave Search, Yandex, and Tavily).

---

*If you notice a missing attribution or an outdated credit, please open an issue or pull request.*
