//! The system prompt for the lead agent and its subagents.
//!
//! Written in English regardless of the conversation language: models follow
//! English instructions more reliably, and what the human sees is governed by
//! the instructions inside, not by the language they are in.
//!
//! Prose lives in `crates/yaca-core/prompts/**/*.md` and is embedded at compile
//! time via `include_str!` (normalized to LF so bytes match across platforms).
//! Yaca talks to any model a provider serves, so nothing here leans on one
//! vendor's quirks: sections in XML tags, the reason next to each rule,
//! positive guidance at principles/heuristics altitude, and a calm tone without
//! aggressive capitalization. Length is spent carefully so weaker local models
//! stay on track.
//!
//! # Prompt caching layout
//!
//! Sections are ordered strictly from most static to most session-specific:
//!
//! 1. **Static core** — Yaca's universal rules for the `(intent, caps)`
//!    combination. Identical across projects, worktrees, and chats, maximizing
//!    prefix-cache hits on Anthropic, OpenAI, Gemini, DeepSeek, and local KV
//!    caches.
//! 2. **Session environment** — `<environment>` (root path, shell, sandbox) and
//!    `<commit_attribution>`. Fixed for the lifetime of the session.
//! 3. **Project & extension instructions** — `<project_instructions>`,
//!    `<available_skills>`, `<available_agents>`, `<plugin_context>`,
//!    `<project_memory>`, `<agent>` (for named subagents), and `<mcp_servers>`
//!    strictly last.
//!
//! Nothing volatile (no clocks, counters, or live file lists) may enter this
//! text. Date and initial git status ride in the first user message instead
//! (`session::environment`).

mod env;
mod sections;

use std::path::Path;

use crate::agents::AgentDef;
use crate::instructions::Instructions;
use crate::intent::Intent;
use crate::isolation::Isolation;
use crate::process::shell::Shell;
use crate::skills::Listing;
use crate::tool::memory::store::MemoryIndex;
use crate::tool::ToolRegistry;

pub(crate) use sections::{
    memory_section, project_section, skills_section, with_commit_attribution, with_mcp,
    with_section,
};

// Core lead-agent prose (embedded at compile time).
const CORE_INTRO: &str = include_str!("../../../prompts/core/intro_code.md");
const CORE_MODE_PLAN: &str = include_str!("../../../prompts/core/mode_plan.md");
const CORE_MODE_AGENT: &str = include_str!("../../../prompts/core/mode_agent.md");
const GROUNDING: &str = include_str!("../../../prompts/core/grounding_code.md");
const CORE_SCOPE: &str = include_str!("../../../prompts/core/scope.md");
const PROFILE_CODE: &str = include_str!("../../../prompts/core/profile_code.md");
const BATCHING: &str = include_str!("../../../prompts/core/batching.md");
const FOLLOW_THROUGH: &str = include_str!("../../../prompts/core/follow_through.md");
const TOOLS_READ: &str = include_str!("../../../prompts/core/tools_read.md");
const TOOLS_LEAD: &str = include_str!("../../../prompts/core/tools_lead.md");
const BACKGROUND_AGENT: &str = include_str!("../../../prompts/core/background_agent.md");
const BACKGROUND_PLAN: &str = include_str!("../../../prompts/core/background_plan.md");
const PERMISSIONS_TAIL: &str = include_str!("../../../prompts/core/permissions_tail.md");
const JUDGMENT: &str = include_str!("../../../prompts/core/judgment.md");
const EDITING_CODE: &str = include_str!("../../../prompts/core/editing_code.md");
const SCRATCH_FILES: &str = include_str!("../../../prompts/core/scratch_files.md");
const COMMUNICATION: &str = include_str!("../../../prompts/core/communication.md");
const ACTION_CAPTIONS: &str = include_str!("../../../prompts/core/action_captions.md");
const VERIFY_GUIDE: &str = include_str!("../../../prompts/core/verify.md");

// Subagent-specific prose (embedded at compile time).
const SUB_INTRO: &str = include_str!("../../../prompts/subagent/intro_code.md");
const SUB_MODE_PLAN: &str = include_str!("../../../prompts/subagent/mode_plan.md");
const SUB_MODE_AGENT: &str = include_str!("../../../prompts/subagent/mode_agent.md");
const SUB_SCOPE: &str = include_str!("../../../prompts/subagent/scope.md");
const SUB_BACKGROUND_AGENT: &str = include_str!("../../../prompts/subagent/background_agent.md");
const SUB_REPORT: &str = include_str!("../../../prompts/subagent/report.md");

const PERMISSION_BASE: &str = "Some actions wait for the human's permission before they run, \
     including reaching the network, reading sensitive files, and mutating calls to external \
     MCP servers.";

const PERMISSION_AGENT: &str = " Editing, deleting, or moving files and running mutating \
     commands wait for permission as well.";

/// `Copy` tag naming the shell resolved by `yaca-sandbox` for `<environment>`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SandboxShellKind {
    PwshMsi,
    GitBash,
    Cmd,
    UnixShell,
}

impl SandboxShellKind {
    pub fn from_shell(shell: &yaca_sandbox::SandboxShell) -> Self {
        match shell {
            yaca_sandbox::SandboxShell::PwshMsi(_) => SandboxShellKind::PwshMsi,
            yaca_sandbox::SandboxShell::GitBash(_) => SandboxShellKind::GitBash,
            yaca_sandbox::SandboxShell::Cmd(_) => SandboxShellKind::Cmd,
            yaca_sandbox::SandboxShell::UnixShell(_) => SandboxShellKind::UnixShell,
        }
    }
}

/// Which optional tools and runtime constraints are active for this request.
///
/// Derived directly from the active [`ToolRegistry`] so the prompt never names
/// a tool that is absent from the request's schema list.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PromptCapabilities {
    pub sandbox: bool,
    pub sandbox_shell: Option<SandboxShellKind>,
    pub sandbox_network: Option<yaca_sandbox::NetworkMode>,
    pub headless: bool,
    pub has_read_files: bool,
    pub has_bash: bool,
    pub has_bash_background: bool,
    pub has_file_edits: bool,
    pub has_notebook: bool,
    pub has_lsp: bool,
    pub has_rename: bool,
    pub has_memory: bool,
    pub has_transcript_search: bool,
    pub has_transcript_extract: bool,
    pub has_decision: bool,
    pub has_web_search: bool,
    pub has_web_fetch: bool,
    pub has_browser: bool,
    pub has_computer_use: bool,
    pub has_cua_driver: bool,
    pub has_verify: bool,
}

impl PromptCapabilities {
    /// Derives exact capabilities from the tool registry as filtered by `intent`.
    pub fn from_registry(
        registry: &ToolRegistry,
        intent: Intent,
        sandbox: bool,
    ) -> Self {
        let has = |name: &str| registry.get(name, intent).is_some();
        let has_browser = registry.names().any(|name| {
            name.starts_with("mcp__browser__") && registry.get(name, intent).is_some()
        });
        let has_cua_driver = registry.names().any(|name| {
            crate::computer::cua::is_cua_driver_tool_name(name)
                && registry.get(name, intent).is_some()
        });
        PromptCapabilities {
            sandbox,
            sandbox_shell: None,
            sandbox_network: None,
            headless: false,
            has_read_files: has("Read") || has("Glob") || has("Grep"),
            has_bash: has("Bash"),
            has_bash_background: has("Bash") && has("BashWait") && has("BashOutput"),
            has_file_edits: has("Edit") || has("Write"),
            has_notebook: has("NotebookEdit"),
            has_lsp: has("Lsp"),
            has_rename: has("Rename"),
            has_memory: has("Memory"),
            has_transcript_search: has("SearchMessage"),
            has_transcript_extract: has("ExtractMessage"),
            has_decision: has("Decision"),
            has_web_search: has("WebSearch"),
            has_web_fetch: has("WebFetch"),
            has_browser,
            has_computer_use: has("ComputerObserve") || has("ComputerAct") || has("ComputerWindow"),
            has_cua_driver,
            has_verify: has("verify_process"),
        }
    }

    /// Capabilities matching [`ToolRegistry::standard`] with sandboxing off.
    pub fn for_standard(intent: Intent) -> Self {
        Self::from_registry(&ToolRegistry::standard(), intent, false)
    }
}

/// Everything the lead agent's system prompt is built from.
pub struct LeadPrompt<'a> {
    pub project_root: &'a Path,
    pub intent: Intent,
    pub shell: Shell,
    pub caps: PromptCapabilities,
    pub co_author_commits: bool,
    pub instructions: Option<&'a Instructions>,
    pub skills: Option<&'a Listing>,
    pub agents: Option<&'a str>,
    pub plugin_context: Option<&'a str>,
    pub memory: Option<&'a MemoryIndex>,
    pub mcp_notes: Option<&'a str>,
}

/// Everything a subagent's system prompt is built from.
pub struct SubagentPrompt<'a> {
    pub project_root: &'a Path,
    pub intent: Intent,
    pub shell: Shell,
    pub caps: PromptCapabilities,
    pub co_author_commits: bool,
    pub additional_roots: &'a [String],
    pub isolation: Option<&'a Isolation>,
    pub instructions: Option<&'a Instructions>,
    pub skills: Option<&'a Listing>,
    pub plugin_context: Option<&'a str>,
    pub memory: Option<&'a MemoryIndex>,
    pub agent: Option<&'a AgentDef>,
    pub mcp_notes: Option<&'a str>,
}

/// Simple prompt builder without memory or skills.
pub fn build(
    project_root: &Path,
    intent: Intent,
    instructions: Option<&Instructions>,
    shell: Shell,
) -> String {
    build_with_memory(
        project_root,
        intent,
        instructions,
        shell,
        None,
        None,
    )
}

/// Builds the lead agent's prompt using the standard tool set.
pub fn build_with_memory(
    project_root: &Path,
    intent: Intent,
    instructions: Option<&Instructions>,
    shell: Shell,
    memory: Option<&MemoryIndex>,
    skills: Option<&Listing>,
) -> String {
    build_lead(&LeadPrompt {
        project_root,
        intent,
        shell,
        caps: PromptCapabilities::for_standard(intent),
        co_author_commits: false,
        instructions,
        skills,
        agents: None,
        plugin_context: None,
        memory,
        mcp_notes: None,
    })
}

/// Builds the full system prompt for the lead agent.
pub fn build_lead(input: &LeadPrompt<'_>) -> String {
    let agent = input.intent == Intent::Agent;
    let mut s = String::with_capacity(8_192);

    // 1. Static core (unchanging across projects and worktrees).
    push_md(&mut s, CORE_INTRO);
    s.push_str("\n\n");

    push_tag(
        &mut s,
        "mode",
        if agent {
            CORE_MODE_AGENT
        } else {
            CORE_MODE_PLAN
        },
    );

    s.push_str("<how_to_work>\n");
    push_md(&mut s, GROUNDING);
    s.push_str("\n\n");
    push_md(&mut s, CORE_SCOPE);
    if agent && (input.caps.has_file_edits || input.caps.has_bash) {
        s.push_str("\n\n");
        push_md(&mut s, PROFILE_CODE);
    }
    s.push_str("\n\n");
    push_md(&mut s, BATCHING);
    s.push_str("\n\n");
    push_md(&mut s, FOLLOW_THROUGH);
    s.push_str("\n</how_to_work>\n\n");

    push_tools(&mut s, input.intent, input.caps, true);

    push_tag(
        &mut s,
        "background_work",
        if agent && input.caps.has_bash_background {
            BACKGROUND_AGENT
        } else {
            BACKGROUND_PLAN
        },
    );

    push_permissions(&mut s, agent, input.caps);

    if agent && input.caps.has_file_edits {
        push_editing(&mut s);
    }

    push_tag(&mut s, "communication", COMMUNICATION);
    push_tag(&mut s, "action_captions", ACTION_CAPTIONS);

    // 2. Session environment & preferences (fixed at session start).
    env::push_environment(
        &mut s,
        &env::Environment {
            project_root: input.project_root,
            shell: input.shell,
            has_bash: input.caps.has_bash,
            sandbox: input.caps.sandbox,
            sandbox_shell: input.caps.sandbox_shell,
            sandbox_network: input.caps.sandbox_network,
            headless: input.caps.headless,
            additional_roots: &[],
            isolation: None,
        },
    );
    s = with_commit_attribution(s, input.co_author_commits);

    // 3. Project & extension sections, ordered by authority (external MCP last).
    if let Some(instructions) = input.instructions {
        s.push('\n');
        s.push_str(&project_section(instructions));
    }
    if let Some(skills) = input.skills {
        s.push('\n');
        s.push_str(&skills_section(skills));
    }
    s = with_section(s, input.agents);
    s = with_section(s, input.plugin_context);
    if let Some(memory) = input.memory {
        s.push('\n');
        s.push_str(&memory_section(memory));
    }
    with_mcp(s, input.mcp_notes)
}

/// Builds the full system prompt for a subagent.
pub fn build_subagent(input: &SubagentPrompt<'_>) -> String {
    let agent = input.intent == Intent::Agent;
    let mut s = String::with_capacity(6_144);

    // 1. Static core.
    push_md(&mut s, SUB_INTRO);
    s.push_str("\n\n");

    push_tag(
        &mut s,
        "mode",
        if agent { SUB_MODE_AGENT } else { SUB_MODE_PLAN },
    );

    s.push_str("<how_to_work>\n");
    push_md(&mut s, GROUNDING);
    s.push_str("\n\n");
    push_md(&mut s, SUB_SCOPE);
    if agent && (input.caps.has_file_edits || input.caps.has_bash) {
        s.push_str("\n\n");
        push_md(&mut s, PROFILE_CODE);
    }
    s.push_str("\n\n");
    push_md(&mut s, BATCHING);
    s.push_str("\n</how_to_work>\n\n");

    push_tools(&mut s, input.intent, input.caps, false);

    if agent && input.caps.has_bash_background {
        push_tag(&mut s, "background_work", SUB_BACKGROUND_AGENT);
    }

    push_permissions(&mut s, agent, input.caps);

    if agent && input.caps.has_file_edits {
        push_editing(&mut s);
    }

    push_tag(&mut s, "report", SUB_REPORT);
    push_tag(&mut s, "action_captions", ACTION_CAPTIONS);

    // 2. Session environment & preferences (fixed for the session).
    env::push_environment(
        &mut s,
        &env::Environment {
            project_root: input.project_root,
            shell: input.shell,
            has_bash: input.caps.has_bash,
            sandbox: input.caps.sandbox,
            sandbox_shell: input.caps.sandbox_shell,
            sandbox_network: input.caps.sandbox_network,
            headless: false,
            additional_roots: input.additional_roots,
            isolation: input.isolation,
        },
    );
    s = with_commit_attribution(s, input.co_author_commits);

    // 3. Project, skills, hooks, memory, named agent instructions, then external MCP.
    if let Some(instructions) = input.instructions {
        s.push('\n');
        s.push_str(&project_section(instructions));
    }
    if let Some(skills) = input.skills {
        s.push('\n');
        s.push_str(&skills_section(skills));
    }
    s = with_section(s, input.plugin_context);
    if let Some(memory) = input.memory {
        s.push('\n');
        s.push_str(&memory_section(memory));
    }
    if let Some(def) = input.agent {
        s.push_str(&format!(
            "\n<agent name=\"{}\">\nYou are working as the `{}` agent. Its instructions follow; \
             they shape how you do the task, and the task itself is the message you were \
             given.\n\n{}\n</agent>\n",
            def.name,
            def.name,
            def.prompt.trim_end()
        ));
    }
    with_mcp(s, input.mcp_notes)
}

fn push_tools(
    s: &mut String,
    intent: Intent,
    caps: PromptCapabilities,
    lead: bool,
) {
    let agent = intent == Intent::Agent;
    let mut body = String::new();

    if caps.has_read_files {
        push_md(&mut body, TOOLS_READ);
        body.push('\n');
    }

    if caps.has_lsp {
        if caps.has_rename {
            body.push_str(
                "- Code intelligence: prefer Lsp (`definition`, `references`, `hover`, `symbols`, \
                 `workspace_symbols`, `diagnostics`) over text search for exact definitions, \
                 callers, or types, and prefer Rename over Edit for cross-file symbol renames.\n",
            );
        } else {
            body.push_str(
                "- Code intelligence: prefer Lsp (`definition`, `references`, `hover`, `symbols`, \
                 `workspace_symbols`, `diagnostics`) over text search when you need exact \
                 definitions, callers, or types.\n",
            );
        }
    }

    if agent && caps.has_file_edits {
        if caps.has_notebook {
            body.push_str(
                "- File changes: prefer Edit (grouping multiple changes to one file in a single \
                 `edits` array), Write, NotebookEdit (for `.ipynb` cells), Move, Delete, and \
                 DeleteDir over shell commands (`sed`, `mv`, `rm`) so changes produce clean \
                 diffs, freshness checks, and checkpoints.\n",
            );
        } else {
            body.push_str(
                "- File changes: prefer Edit (grouping multiple changes to one file in a single \
                 `edits` array), Write, Move, Delete, and DeleteDir over shell commands (`sed`, \
                 `mv`, `rm`) so changes produce clean diffs, freshness checks, and checkpoints.\n",
            );
        }
    }

    if agent && caps.has_memory {
        body.push_str(
            "- Project memory: use Memory to save durable facts worth keeping across sessions \
             (architectural decisions, project conventions, user preferences) in `.yaca/memory/`; \
             skip ephemeral task details and anything already obvious in code or git.\n",
        );
    }

    if lead {
        push_md(&mut body, TOOLS_LEAD);
        body.push('\n');

        if caps.has_transcript_search {
            if agent && caps.has_transcript_extract {
                body.push_str(
                    "- Conversation history: use SearchMessage to retrieve exact wording from \
                     earlier messages (including turns before compaction). When asked to revise \
                     part of a long message in the conversation, use ExtractMessage, apply \
                     targeted edits with Edit, and show the result with SendText instead of \
                     retyping it whole.\n",
                );
            } else {
                body.push_str(
                    "- Conversation history: use SearchMessage to retrieve exact wording from \
                     earlier messages, including turns before compaction.\n",
                );
            }
        }
    }

    if caps.has_decision {
        body.push_str(
            "- Quick triage: Decision consults a fast side model for yes/no or multiple-choice \
             judgments from explicit context you supply; treat its answer as advice and verify \
             anything that matters.\n",
        );
    }

    let has_web = caps.has_web_search || caps.has_web_fetch;
    if has_web && caps.has_browser {
        if caps.has_web_search && caps.has_web_fetch {
            body.push_str(
                "- Web and browser: when looking up current or external information, first search \
                 with WebSearch, then open key pages with WebFetch to read full content, and cite \
                 source URLs in your answer. Use the connected browser tools (`mcp__browser__*`) \
                 for interactive pages, local UI checks, screenshots, and console or network logs.\n",
            );
        } else if caps.has_web_search {
            body.push_str(
                "- Web and browser: use WebSearch to find current information and URLs and cite \
                 source URLs in your answer, and use the connected browser tools \
                 (`mcp__browser__*`) for interactive pages, local UI checks, screenshots, and \
                 console or network logs.\n",
            );
        } else {
            body.push_str(
                "- Web and browser: use WebFetch to read static pages from known URLs, and the \
                 connected browser tools (`mcp__browser__*`) for interactive pages, local UI \
                 checks, screenshots, and console or network logs.\n",
            );
        }
    } else if caps.has_browser {
        body.push_str(
            "- Browser: use the connected browser tools (`mcp__browser__*`) for interactive pages, \
             local UI checks, screenshots, and console or network logs.\n",
        );
    } else if caps.has_web_search && caps.has_web_fetch {
        body.push_str(
            "- Web: when looking up current or external information, first search with WebSearch, \
             then open key pages with WebFetch to read full content, and cite source URLs in your \
             answer.\n",
        );
    } else if caps.has_web_search {
        body.push_str(
            "- Web: use WebSearch to find current information and URLs, and cite source URLs in \
             your answer.\n",
        );
    } else if caps.has_web_fetch {
        body.push_str("- Web: use WebFetch to read static pages from known URLs.\n");
    }

    if caps.has_computer_use {
        if agent {
            body.push_str(
                "- Desktop computer use: use `ComputerObserve` (`monitors`, `windows`, `snapshot`, \
                 `wait`), `ComputerWindow` (`launch`, `focus`, `move_resize`, `close`), and \
                 `ComputerAct` (`click`, `type`, `set_value`, `key`, `drag`, `scroll`, `batch`) \
                 for direct interaction with native OS applications. Prefer accessibility element \
                 refs (`ref` from `snapshot`) over raw pixel guesses; when passing pixel `x`/`y`, \
                 read them from the latest screenshot (`observation_id`) and let Yaca map them to \
                 the physical display automatically. Snapshots capture the target window together \
                 with any open dialogs, warnings, or confirmation popups (excluding the OS taskbar) \
                 and save full-resolution PNGs under `.yaca/cu/` (reported as `screenshot_path`, \
                 which you can inspect with `Read` or embed in reports). Combine predictable \
                 steps into a single `ComputerAct` `batch` (up to 10 steps). Every action returns \
                 the live foreground window — verify it before acting. If the human presses Esc to \
                 take back control, stop immediately and wait for instructions.\n",
            );
        } else {
            body.push_str(
                "- Desktop observation: use `ComputerObserve` (`monitors`, `windows`, `snapshot`, \
                 `wait`) to inspect open OS windows, accessibility trees, and screenshots without \
                 modifying the desktop.\n",
            );
        }
    }

    if caps.has_cua_driver {
        if agent {
            body.push_str(
                "- Desktop computer use (CUA Driver): use the connected `mcp__cua-driver__*` \
                 tools to inspect and operate native desktop applications (prefer background-first \
                 actions with accessibility element tokens and window states when supported, \
                 without unnecessarily stealing focus or moving the user's physical cursor). \
                 Follow the `cua-driver` server instructions under `<mcp_servers>` for exact \
                 action schemas. Screenshots returned by CUA Driver are saved under `.yaca/cu/` \
                 (reported as `screenshot_path`). If the human stops a step or denies permission, \
                 stop immediately and wait for instructions.\n",
            );
        } else {
            body.push_str(
                "- Desktop observation (CUA Driver): use the read-only `mcp__cua-driver__*` \
                 tools to inspect open applications, windows, accessibility trees, and screenshots \
                 without modifying the desktop.\n",
            );
        }
    }

    if caps.has_verify {
        body.push('\n');
        push_md(&mut body, VERIFY_GUIDE);
        body.push('\n');
    }

    if !body.is_empty() {
        s.push_str("<tools>\n");
        s.push_str(&body);
        s.push_str("</tools>\n\n");
    }
}

fn push_permissions(s: &mut String, agent: bool, caps: PromptCapabilities) {
    let mutating = agent && (caps.has_file_edits || caps.has_bash);
    s.push_str("<permissions>\n");
    s.push_str(PERMISSION_BASE);
    if mutating {
        s.push_str(PERMISSION_AGENT);
    }
    s.push(' ');
    push_md(s, PERMISSIONS_TAIL);
    if mutating {
        s.push_str("\n\n");
        push_md(s, JUDGMENT);
    }
    s.push_str("\n</permissions>\n\n");
}

fn push_editing(s: &mut String) {
    s.push_str("<editing>\n");
    push_md(s, EDITING_CODE);
    s.push_str("\n\n");
    push_md(s, SCRATCH_FILES);
    s.push_str("\n</editing>\n\n");
}

fn push_tag(s: &mut String, tag: &str, md: &str) {
    s.push('<');
    s.push_str(tag);
    s.push_str(">\n");
    push_md(s, md);
    s.push_str("\n</");
    s.push_str(tag);
    s.push_str(">\n\n");
}

/// Appends embedded markdown normalized to LF without trailing whitespace so
/// Windows checkouts produce the exact same bytes as Unix builds.
fn push_md(s: &mut String, raw: &str) {
    let trimmed = raw.trim();
    if trimmed.contains('\r') {
        s.push_str(&trimmed.replace("\r\n", "\n"));
    } else {
        s.push_str(trimmed);
    }
}

#[cfg(test)]
mod tests;
