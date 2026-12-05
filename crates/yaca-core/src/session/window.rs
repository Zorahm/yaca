//! What the context window is filled with (§7.1).
//!
//! The provider answers with one number for the whole request. The interface
//! shows what that number is made of, and the only thing known about the parts
//! is their text — so the measured total is shared out by the size of each
//! part's text. The total stays a fact and the split is an estimate; the parts
//! always add up to the total, so the two cannot disagree on screen.
//!
//! Requests and usage snapshots share the same prepared prompt and schemas.
//! The conversation's weight is still measured on every snapshot.

use std::collections::HashSet;

use crate::intent::Intent;
use crate::mcp::TOOL_PREFIX;
use crate::message::{ContentBlock, Message};
use crate::profile::Profile;
use crate::provider::ToolSchema;
use crate::usage::{ContextBreakdown, UsageSnapshot};

use super::binding::{self, Fingerprint};
use super::turn::Worker;
use super::prompt;

/// The size of each part of a request, in characters.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Weights {
    system_prompt: usize,
    instructions: usize,
    memory: usize,
    skills: usize,
    tools: usize,
    mcp_tools: usize,
    mcp_notes: usize,
    subagents: usize,
    decision: usize,
    messages: usize,
}

pub(super) struct RequestHead {
    intent: Intent,
    profile: Profile,
    loaded_len: usize,
    pub(super) system: String,
    pub(super) tools: Vec<ToolSchema>,
    pub(super) fingerprint: Fingerprint,
    weights: Weights,
}

impl Worker {
    /// The session context is fixed after startup. A refreshed registry and
    /// its MCP notes invalidate this slot together in `take_mcp`, and activating
    /// deferred tools via `ToolSearch` grows `loaded_len`.
    pub(super) fn head(&mut self, intent: Intent, profile: Profile) -> &RequestHead {
        let loaded_len = self.loaded_tools.lock().unwrap().len();
        if self.request_head.as_ref().is_none_or(|head| {
            (head.intent, head.profile, head.loaded_len) != (intent, profile, loaded_len)
        }) {
            self.request_head = Some(self.build_head(intent, profile));
        }
        // The slot was either current or filled above.
        self.request_head.as_ref().unwrap()
    }

    fn build_head(&self, intent: Intent, profile: Profile) -> RequestHead {
        let loaded = self.loaded_tools.lock().unwrap().clone();
        let mut caps = prompt::PromptCapabilities::from_registry_with_defer(
            &self.registry,
            intent,
            profile,
            self.shared.sandbox,
            self.shared.defer_tools,
        );
        caps.headless = self.shared.headless;
        let system = prompt::build_lead(&prompt::LeadPrompt {
            project_root: self.ws.root(),
            intent,
            profile,
            shell: self.shared.shell,
            caps,
            co_author_commits: self.shared.co_author_commits,
            instructions: self.instructions.as_deref(),
            skills: self.skills.as_deref(),
            agents: self.agents_section.as_deref(),
            plugin_context: self.plugin_context.as_deref(),
            memory: self.memory.as_deref(),
            mcp_notes: self.mcp_notes.as_deref(),
        });
        let tools =
            self.registry
                .schemas_for(intent, profile, &loaded, self.shared.defer_tools);
        let fingerprint = binding::fingerprint(&system, &tools);
        let weights = self.head_weights(&system, &tools);
        RequestHead {
            intent,
            profile,
            loaded_len: loaded.len(),
            system,
            tools,
            fingerprint,
            weights,
        }
    }

    /// The meter's snapshot with the window taken apart.
    pub(super) fn usage_snapshot(&mut self) -> UsageSnapshot {
        let context_max = self.context_max();
        let mut usage = self.usage.snapshot(context_max);
        let (intent, profile) = {
            let state = self.shared.state.lock().unwrap();
            (state.mode.intent(), state.profile)
        };
        let mut weights = self.head(intent, profile).weights;
        let (messages, hist_subagents, hist_decision) = history_weights(&self.history);
        weights.messages = messages;
        weights.subagents += hist_subagents;
        weights.decision += hist_decision;
        usage.breakdown = ContextBreakdown {
            reserved: self
                .compact_limit()
                .map_or(0, |limit| context_max.saturating_sub(limit)),
            ..split(usage.context_used, weights)
        };
        usage
    }

    fn head_weights(&self, system: &str, tools: &[ToolSchema]) -> Weights {
        // Each section goes into the prompt after a newline of its own
        // (`prompt::build_lead`), and that newline is the section's.
        let section = |text: Option<String>| text.map_or(0, |s| s.chars().count() + 1);
        // The plugins' start-up context is standing instructions too.
        let instructions = section(self.instructions.as_deref().map(prompt::project_section))
            + section(self.plugin_context.as_deref().map(str::to_string));
        let memory = section(self.memory.as_deref().map(prompt::memory_section));
        let skills = section(self.skills.as_deref().map(prompt::skills_section));
        let agents_section = section(self.agents_section.as_deref().map(str::to_string));
        let mcp_notes = section(self.mcp_notes.as_deref().map(str::to_string));

        let mut weights = Weights {
            system_prompt: system
                .chars()
                .count()
                .saturating_sub(instructions + memory + skills + agents_section + mcp_notes),
            instructions,
            memory,
            skills,
            subagents: agents_section,
            mcp_notes,
            ..Weights::default()
        };
        for tool in tools {
            let size = tool.name.chars().count()
                + tool.description.chars().count()
                + tool.input_schema.to_string().chars().count();
            if tool.name == "Task" {
                weights.subagents += size;
            } else if tool.name == "Decision" {
                weights.decision += size;
            } else if tool.name.starts_with(TOOL_PREFIX) {
                weights.mcp_tools += size;
            } else {
                weights.tools += size;
            }
        }
        weights
    }
}

/// Splits conversation history weight into ordinary messages, `Task` (subagent)
/// calls/reports, and `Decision` calls/answers.
fn history_weights(messages: &[Message]) -> (usize, usize, usize) {
    let mut task_ids: HashSet<&str> = HashSet::new();
    let mut decision_ids: HashSet<&str> = HashSet::new();
    let mut msg_weight = 0usize;
    let mut subagent_weight = 0usize;
    let mut decision_weight = 0usize;

    for message in messages {
        for block in &message.content {
            match block {
                ContentBlock::ToolUse { id, name, input } => {
                    let size = input.to_string().chars().count();
                    if name == "Task" {
                        task_ids.insert(id.as_str());
                        subagent_weight += size;
                    } else if name == "Decision" {
                        decision_ids.insert(id.as_str());
                        decision_weight += size;
                    } else {
                        msg_weight += size;
                    }
                }
                ContentBlock::ToolResult {
                    tool_use_id,
                    content,
                    ..
                } => {
                    let size = content.chars().count();
                    if task_ids.contains(tool_use_id.as_str()) {
                        subagent_weight += size;
                    } else if decision_ids.contains(tool_use_id.as_str()) {
                        decision_weight += size;
                    } else {
                        msg_weight += size;
                    }
                }
                ContentBlock::Text { text } => msg_weight += text.chars().count(),
                ContentBlock::Thinking { thinking, .. } => msg_weight += thinking.chars().count(),
                ContentBlock::RedactedThinking { data } => msg_weight += data.chars().count(),
                ContentBlock::Image { width, height, .. } => {
                    // Same pixel-to-char ratio as `compact::weight`.
                    msg_weight += crate::picture::tokens(*width, *height) as usize * 4;
                }
            }
        }
    }
    (msg_weight, subagent_weight, decision_weight)
}

/// Shares `used` tokens out by weight.
///
/// The head's parts are rounded down and the conversation takes the rest: it
/// is the part that grows, and a few tokens of rounding are lost in it.
fn split(used: u32, w: Weights) -> ContextBreakdown {
    let total = w.system_prompt
        + w.instructions
        + w.memory
        + w.skills
        + w.tools
        + w.mcp_tools
        + w.mcp_notes
        + w.subagents
        + w.decision
        + w.messages;
    if used == 0 || total == 0 {
        return ContextBreakdown::default();
    }
    // `part <= total`, so the share is at most `used` and fits back in `u32`.
    let share = |part: usize| (used as u128 * part as u128 / total as u128) as u32;

    let mut out = ContextBreakdown {
        system_prompt: share(w.system_prompt),
        instructions: share(w.instructions),
        memory: share(w.memory),
        skills: share(w.skills),
        tools: share(w.tools),
        mcp_tools: share(w.mcp_tools),
        mcp_notes: share(w.mcp_notes),
        subagents: share(w.subagents),
        decision: share(w.decision),
        ..Default::default()
    };
    let head = out.system_prompt
        + out.instructions
        + out.memory
        + out.skills
        + out.tools
        + out.mcp_tools
        + out.mcp_notes
        + out.subagents
        + out.decision;
    out.messages = used - head;
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn occupied(b: &ContextBreakdown) -> u32 {
        b.system_prompt
            + b.instructions
            + b.memory
            + b.skills
            + b.tools
            + b.mcp_tools
            + b.mcp_notes
            + b.subagents
            + b.decision
            + b.messages
    }

    #[test]
    fn the_parts_add_up_to_the_measured_total() {
        let weights = Weights {
            system_prompt: 7_001,
            instructions: 2_333,
            memory: 97,
            skills: 311,
            tools: 19_013,
            mcp_tools: 12_007,
            mcp_notes: 3_301,
            subagents: 4_200,
            decision: 1_150,
            messages: 335_917,
        };
        for used in [1, 999, 24_800, 388_901] {
            assert_eq!(occupied(&split(used, weights)), used);
        }
    }

    #[test]
    fn task_and_decision_history_blocks_are_split_from_plain_messages() {
        let history = vec![
            Message::user_text("inspect"),
            Message::assistant(vec![
                ContentBlock::ToolUse {
                    id: "t1".into(),
                    name: "Task".into(),
                    input: serde_json::json!({"prompt": "find parsers"}),
                },
                ContentBlock::ToolUse {
                    id: "d1".into(),
                    name: "Decision".into(),
                    input: serde_json::json!({"question": "safe?"}),
                },
            ]),
            Message::tool_results(vec![
                ContentBlock::ToolResult {
                    tool_use_id: "t1".into(),
                    content: "Found in dates.rs".into(),
                    is_error: false,
                },
                ContentBlock::ToolResult {
                    tool_use_id: "d1".into(),
                    content: "yes".into(),
                    is_error: false,
                },
            ]),
        ];
        let (msg, sub, dec) = history_weights(&history);
        assert_eq!(msg, "inspect".len());
        assert!(sub > "Found in dates.rs".len());
        assert!(dec > "yes".len());
    }

    #[test]
    fn a_part_is_as_large_as_its_share_of_the_text() {
        let b = split(
            10_000,
            Weights {
                system_prompt: 100,
                tools: 300,
                messages: 600,
                ..Default::default()
            },
        );
        assert_eq!(b.system_prompt, 1_000);
        assert_eq!(b.tools, 3_000);
        assert_eq!(b.messages, 6_000);
        assert_eq!(b.mcp_tools, 0);
    }

    #[test]
    fn nothing_measured_is_nothing_split() {
        let weights = Weights {
            system_prompt: 100,
            ..Default::default()
        };
        assert_eq!(split(0, weights), ContextBreakdown::default());
        assert_eq!(split(500, Weights::default()), ContextBreakdown::default());
    }
}
