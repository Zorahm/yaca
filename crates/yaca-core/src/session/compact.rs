//! Compacting history (§5.11).
//!
//! Our own summarizing pass rather than the provider's. §5.11 requires the
//! summary to be readable and editable before the conversation continues, and a
//! summary the provider keeps to itself is neither. It also has to work with
//! any model (§8), including a local one that has no such feature at all.
//!
//! The history being dropped is rendered to plain text and summarized as text.
//! That side-steps every shape constraint at once: a `tool_use` block whose
//! `tool_result` was cut off, a thinking block whose signature the summarizing
//! model has no business seeing, a cheap model asked to accept a conversation
//! it cannot parse. What goes out is a transcript and a question about it.
//!
//! What comes back replaces the history, and the tail is kept verbatim: an
//! agent that has just lost the last thing it was told is worse company than an
//! agent with a slightly longer prompt. The tail is the last two exchanges with
//! the human, or — when those are most of the conversation, as one long turn of
//! calls is — the model's last two steps. Verbatim except for its reasoning: the
//! kept turns thought with the whole history before them, and a thinking block
//! replayed after a summary in its place is bound to a conversation that no
//! longer exists (`session::binding`).

use crate::message::{strip_thinking, ContentBlock, Message, Role};

/// How full the context has to be before the core compacts without being
/// asked. §6.1.1 warns at 80% and says it will happen on its own; this is where
/// "on its own" is — a share of what the window leaves for input once the
/// answer has its room (`session::compaction`).
pub const AUTO_RATIO: f32 = 0.9;

/// Exchanges kept word for word after the summary.
const KEEP_RECENT: usize = 2;

/// Below this there is nothing worth summarizing, and a summary of two
/// messages is longer than the two messages.
const MIN_EXCHANGES: usize = KEEP_RECENT + 2;

/// The model's steps — a response and the results of its calls — kept word for
/// word when the cut goes inside a turn. The last one is what the agent is
/// about to act on; the one before is why.
const KEEP_RECENT_STEPS: usize = 2;

/// Two steps summarized is the least worth a summarizing request. It also
/// means every compaction takes at least two steps away, so compacting again
/// and again cannot go on without end.
const MIN_STEPS: usize = KEEP_RECENT_STEPS + 2;

/// How much of one tool result survives into the transcript. The middle of a
/// build log is a list of files, and paying for it twice — once in the
/// conversation, once in the summary — buys nothing.
const RESULT_MAX_CHARS: usize = 800;

/// Marks the summary in the history, so the model reads it as a record of what
/// came before rather than as something the human just said.
pub const SUMMARY_HEADER: &str =
    "[Summary of the earlier part of this conversation, which has been compacted \
     to free context. Treat it as your own memory of what happened.]";

/// System prompt for the history-compaction pass, embedded from markdown.
pub const SYSTEM: &str = include_str!("../../prompts/compact.md");

/// Normalized compaction prompt (LF line endings, trimmed) sent on the wire.
pub fn system() -> String {
    let trimmed = SYSTEM.trim();
    if trimmed.contains('\r') {
        trimmed.replace("\r\n", "\n")
    } else {
        trimmed.to_string()
    }
}

/// Is this message the summary a compaction left behind?
///
/// Asked when a session is reopened: §5.11 lets the summary be edited, and to
/// edit it the worker has to know it is there.
pub fn is_summary(message: Option<&Message>) -> bool {
    let Some(message) = message else {
        return false;
    };
    message.role == Role::User
        && matches!(
            message.content.first(),
            Some(ContentBlock::Text { text }) if text.starts_with(SUMMARY_HEADER)
        )
}

/// A history split for compaction.
pub struct Plan {
    /// Rendered for the summarizer.
    pub transcript: String,
    /// Kept word for word after the summary.
    pub tail: Vec<Message>,
    /// Characters dropped, against the whole, for estimating what was freed.
    pub dropped_chars: usize,
    pub total_chars: usize,
    /// Skills whose instructions are in the part being dropped and not in the
    /// tail, in the order they were first loaded. Their text goes back in after
    /// the summary: a summary keeps what happened, not the instructions the
    /// agent was following.
    pub skills: Vec<String>,
}

/// Splits the history, or `None` when there is not enough of it to be worth
/// splitting.
pub fn plan(history: &[Message]) -> Option<Plan> {
    let at = cut(history)?;
    let (head, tail) = history.split_at(at);

    let dropped_chars = weight(head);
    let total_chars = dropped_chars + weight(tail);

    let in_tail: Vec<String> = activated(tail);
    let skills = activated(head)
        .into_iter()
        .filter(|name| !in_tail.contains(name))
        .collect();

    Some(Plan {
        transcript: transcript(head),
        tail: tail.to_vec(),
        dropped_chars,
        total_chars,
        skills,
    })
}

/// The skills whose content appears in `messages`, each once, first seen first.
fn activated(messages: &[Message]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for block in messages.iter().flat_map(|m| &m.content) {
        let text = match block {
            ContentBlock::Text { text } => text,
            ContentBlock::ToolResult { content, .. } => content,
            _ => continue,
        };
        for name in crate::skills::activate::activated_in(text) {
            if !out.iter().any(|n| n == name) {
                out.push(name.to_string());
            }
        }
    }
    out
}

/// Opens the block of skills kept through a compaction, after the summary.
pub const KEPT_SKILLS_HEADER: &str =
    "[Instructions of the skills loaded earlier in this conversation, kept through the \
     compaction. Go on following them where they apply.]";

/// Opens the current task list block kept through a compaction, after the summary.
pub const KEPT_TODOS_HEADER: &str =
    "[Current task list, kept through the compaction. Continue tracking progress with TodoWrite.]";

/// Opens the active task contract block kept through a compaction, after the summary.
pub const KEPT_CONTRACT_HEADER: &str =
    "[Active task contract, kept through the compaction. Continue obeying scope, never, and done_when rules.]";

/// The kept skills of a compacted history: the text blocks after the summary in
/// its first message. What an edited summary has to carry over.
pub fn kept_skills(history: &[Message]) -> Vec<String> {
    if !is_summary(history.first()) {
        return Vec::new();
    }
    history[0]
        .content
        .iter()
        .skip(1)
        .filter_map(|b| match b {
            ContentBlock::Text { text }
                if !text.starts_with(KEPT_TODOS_HEADER)
                    && !text.starts_with(KEPT_CONTRACT_HEADER) =>
            {
                Some(text.clone())
            }
            _ => None,
        })
        .collect()
}

/// Where to cut, in messages.
///
/// By whole turns where that frees the context: the last two exchanges with
/// the human stay as they were, which is the better record. But an agent
/// working through a task spends one turn on dozens of calls, and then the
/// last two turns are most of the conversation — keeping them frees nothing,
/// and a single turn has no second boundary to cut at at all. Then the cut goes
/// inside, between the model's steps.
fn cut(history: &[Message]) -> Option<usize> {
    let by_turns = cut_by_turns(history);
    if let Some(at) = by_turns {
        if weight(&history[at..]) * 2 <= weight(history) {
            return Some(at);
        }
    }
    cut_by_steps(history)
        .filter(|at| by_turns.is_none_or(|turns| *at > turns))
        .or(by_turns)
}

/// Only at a plain user message — one the human sent, not a carrier of tool
/// results. Anywhere else and a `tool_use` block loses the `tool_result` that
/// answers it, which the API rejects the whole conversation for.
fn cut_by_turns(history: &[Message]) -> Option<usize> {
    let boundaries: Vec<usize> = history
        .iter()
        .enumerate()
        .filter(|(_, m)| is_human_turn(m))
        .map(|(i, _)| i)
        .collect();

    if boundaries.len() < MIN_EXCHANGES {
        return None;
    }
    let at = boundaries[boundaries.len() - KEEP_RECENT];
    (at > 0).then_some(at)
}

/// Before one of the model's responses, keeping the last few with their
/// results.
///
/// A response is where a step begins: its calls, then the message carrying
/// their results. Cutting in front of it leaves every call in the head answered
/// in the head and every call in the tail answered in the tail.
fn cut_by_steps(history: &[Message]) -> Option<usize> {
    let steps: Vec<usize> = history
        .iter()
        .enumerate()
        .filter(|(i, m)| *i > 0 && m.role == Role::Assistant)
        .map(|(i, _)| i)
        .collect();

    if steps.len() < MIN_STEPS {
        return None;
    }
    Some(steps[steps.len() - KEEP_RECENT_STEPS])
}

/// A user message the human sent, as opposed to one carrying tool results.
fn is_human_turn(message: &Message) -> bool {
    message.role == Role::User
        && !message
            .content
            .iter()
            .any(|b| matches!(b, ContentBlock::ToolResult { .. }))
}

/// What the summarizing model reads.
fn transcript(messages: &[Message]) -> String {
    let mut out = String::new();
    for message in messages {
        for block in &message.content {
            match block {
                ContentBlock::Text { text } => {
                    let who = if message.role == Role::User {
                        "Human"
                    } else {
                        "Agent"
                    };
                    out.push_str(&format!("{who}: {}\n\n", text.trim()));
                }
                ContentBlock::ToolUse { name, input, .. } => {
                    out.push_str(&format!(
                        "Agent used {name}: {}\n",
                        clip(&input.to_string())
                    ));
                }
                ContentBlock::ToolResult {
                    content, is_error, ..
                } => {
                    let label = if *is_error { "failed" } else { "result" };
                    out.push_str(&format!("({label}) {}\n\n", clip(content)));
                }
                // Thinking is the model's scratch paper, and a signature means
                // nothing to a different model. Neither belongs in a summary.
                ContentBlock::Thinking { .. } | ContentBlock::RedactedThinking { .. } => {}
                // The summarizer reads text and may be a model that sees
                // nothing; the line naming the image stands right before it.
                ContentBlock::Image { width, height, .. } => {
                    out.push_str(&format!("(an image, {width}×{height})\n\n"));
                }
            }
        }
    }
    out
}

/// The history a compacted session continues with.
///
/// Also what an edited summary (§5.11) rebuilds with, and the reasoning goes
/// there for the same reason: every turn after the summary thought with the
/// old one in front of it.
///
/// `skills` are the kept skills' blocks: a [`KEPT_SKILLS_HEADER`] and the
/// `<skill_content>` of each, as [`kept_skills`] gives them back. Blocks of the
/// summary's own message rather than messages of their own, so the history
/// keeps its alternation and an edited summary keeps them by position.
pub fn rebuilt(summary: &str, skills: &[String], tail: Vec<Message>) -> Vec<Message> {
    rebuilt_with_todos(summary, skills, &[], tail)
}

/// [`rebuilt`] with the session's active task list preserved across compaction.
pub fn rebuilt_with_todos(
    summary: &str,
    skills: &[String],
    todos: &[crate::event::TodoItem],
    tail: Vec<Message>,
) -> Vec<Message> {
    rebuilt_with_state(summary, skills, todos, None, tail)
}

/// [`rebuilt`] with both the active task list and active task contract preserved
/// across compaction.
pub fn rebuilt_with_state(
    summary: &str,
    skills: &[String],
    todos: &[crate::event::TodoItem],
    contract: Option<&crate::contract::TaskContract>,
    tail: Vec<Message>,
) -> Vec<Message> {
    let mut out = Vec::with_capacity(tail.len() + 1);
    let mut first = Message::user_text(format!("{SUMMARY_HEADER}\n\n{}", summary.trim()));
    first.content.extend(
        skills
            .iter()
            .map(|text| ContentBlock::Text { text: text.clone() }),
    );
    if !todos.is_empty() {
        first.content.push(ContentBlock::Text {
            text: format!(
                "{KEPT_TODOS_HEADER}\n{}",
                super::todos::format_summary(todos)
            ),
        });
    }
    if let Some(contract) = contract {
        first.content.push(ContentBlock::Text {
            text: format!(
                "{KEPT_CONTRACT_HEADER}\n{}",
                crate::contract::format_summary(contract)
            ),
        });
    }
    out.push(first);
    out.extend(tail);
    strip_thinking(&mut out);
    out
}

/// How many tokens the compaction freed.
///
/// An estimate, and openly one. The exact number is a fact only the provider
/// holds, and it holds it one response later — by which time the divider §5.11
/// asks for has been on screen for a minute. Characters are the honest
/// proportion available now: the share of the conversation that went away,
/// applied to the context the provider last measured.
pub fn freed(context_used: u32, plan: &Plan, summary_chars: usize) -> u32 {
    if plan.total_chars == 0 {
        return 0;
    }
    let share = plan.dropped_chars.saturating_sub(summary_chars) as f64 / plan.total_chars as f64;
    (context_used as f64 * share.max(0.0)) as u32
}

/// What `weight` counts for one token of an image, so that it comes out in
/// the same unit as text. The same figure the worker divides by.
const IMAGE_CHARS_PER_TOKEN: usize = 3;

/// Characters, not bytes: the summary is measured in characters too, and in a
/// Russian conversation the two differ by a factor of two.
pub(super) fn weight(messages: &[Message]) -> usize {
    messages
        .iter()
        .flat_map(|m| &m.content)
        .map(|b| match b {
            ContentBlock::Text { text } => text.chars().count(),
            ContentBlock::Thinking { thinking, .. } => thinking.chars().count(),
            ContentBlock::RedactedThinking { data } => data.chars().count(),
            ContentBlock::ToolUse { input, .. } => input.to_string().chars().count(),
            ContentBlock::ToolResult { content, .. } => content.chars().count(),
            // Not its base64: an image costs by its pixels, and a megabyte of
            // base64 counted as text would compact the conversation the
            // moment a screenshot entered it.
            ContentBlock::Image { width, height, .. } => {
                crate::picture::tokens(*width, *height) as usize * IMAGE_CHARS_PER_TOKEN
            }
        })
        .sum()
}

fn clip(text: &str) -> String {
    let trimmed = text.trim();
    let count = trimmed.chars().count();
    if count <= RESULT_MAX_CHARS {
        return trimmed.to_string();
    }
    // Keep both head and tail so compiler/test errors at the end of a long
    // command output survive into the compaction summary.
    let half = RESULT_MAX_CHARS / 2;
    let head: String = trimmed.chars().take(half).collect();
    let tail: String = trimmed.chars().skip(count - half).collect();
    format!("{head}\n… (truncated)\n{tail}")
}

#[cfg(test)]
mod tests;
