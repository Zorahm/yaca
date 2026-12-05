use std::path::Path;

use super::store::SubagentSession;
use super::*;
use crate::instructions::Instructions;
use crate::process::shell::Shell;
use crate::skills::Listing;
use crate::tool::memory::store::MemoryIndex;
use crate::tool::ToolRegistry;
use crate::workspace::Workspace;

#[test]
fn a_report_is_the_text_and_nothing_else_of_the_answer() {
    let blocks = vec![
        ContentBlock::Thinking {
            thinking: "hm".into(),
            signature: None,
        },
        ContentBlock::Text {
            text: "first\n".into(),
        },
        ContentBlock::Text {
            text: "second".into(),
        },
    ];
    assert_eq!(text_of(&blocks), "first\n\nsecond");
}

#[test]
fn an_empty_report_is_a_failure_not_an_empty_result() {
    // The agent would read an empty result as "nothing found".
    assert!(matches!(
        report(String::new()),
        Err(ToolError::Failed { .. })
    ));
}

#[test]
fn a_long_report_is_cut_on_a_character_and_says_so() {
    let cut = report("é".repeat(REPORT_MAX_BYTES)).unwrap();
    assert!(cut.len() < REPORT_MAX_BYTES + 100);
    assert!(cut.ends_with("bytes]"));
    assert_eq!(report("short".into()).unwrap(), "short");
}

#[test]
fn lead_messages_are_framed_for_the_subagent_model() {
    let framed = format_lead_message("Check dates.rs");
    assert!(framed.starts_with(LEAD_MESSAGE_PREFIX));
    assert!(framed.ends_with("Check dates.rs"));
}

#[test]
fn balanced_history_drops_trailing_unmatched_tool_use() {
    let dir = crate::testutil::TempDir::new();
    let ws = Arc::new(Workspace::open(dir.path()).unwrap());
    let mut session = SubagentSession::new(
        SubagentId::from("sub_test"),
        None,
        ModelPick::Default,
        None,
        ws,
    );
    session.history.push(Message::user_text("task"));
    session.history.push(Message::assistant(vec![ContentBlock::ToolUse {
        id: "c1".into(),
        name: "Read".into(),
        input: serde_json::json!({"path": "a.rs"}),
    }]));
    session.ensure_balanced_history();
    assert_eq!(session.history.len(), 1);
}

fn build_for(
    intent: Intent,
    instructions: Option<&Instructions>,
    skills: Option<&Listing>,
    memory: Option<&MemoryIndex>,
) -> String {
    let reg = ToolRegistry::standard().delegated();
    let caps = prompt::PromptCapabilities::from_registry(&reg, intent, Profile::Code, false);
    prompt::build_subagent(&prompt::SubagentPrompt {
        project_root: Path::new("/p"),
        intent,
        profile: Profile::Code,
        shell: Shell::default(),
        caps,
        co_author_commits: false,
        additional_roots: &[],
        isolation: None,
        instructions,
        skills,
        plugin_context: None,
        memory,
        agent: None,
        mcp_notes: None,
    })
}

fn plain(intent: Intent) -> String {
    build_for(intent, None, None, None)
}

fn notes() -> MemoryIndex {
    MemoryIndex {
        text: "- [build](build.md) — how the release is cut\n".into(),
        truncated: false,
    }
}

#[test]
fn a_subagent_is_given_the_memory_index_the_agent_has() {
    // Subagents carry the Memory tool; without the index they would not
    // know there is anything in it to read.
    let memory = notes();
    let with = build_for(Intent::Agent, None, None, Some(&memory));
    assert!(with.contains("<project_memory>"));
    assert!(with.contains("how the release is cut"));
    assert!(!plain(Intent::Agent).contains("project_memory"));
}

#[test]
fn the_memory_section_is_stable_between_builds() {
    // Same rule as the agent's: a prefix that moves on every request throws
    // away the cache between the subagent's steps.
    let memory = notes();
    let build = || build_for(Intent::Agent, None, None, Some(&memory));
    assert_eq!(build(), build());
}

#[test]
fn the_skills_listing_is_given_to_a_subagent_too() {
    let skills = Listing {
        entries: vec![crate::skills::Entry {
            name: "audit".into(),
            description: "Dependency audit".into(),
        }],
        truncated: false,
    };
    let with = build_for(Intent::Plan, None, Some(&skills), None);
    assert_eq!(with.matches("<available_skills>").count(), 1);
    assert!(with.contains("audit"));
}

#[test]
fn the_prompt_is_stable_and_carries_the_project_rules() {
    let rules = Instructions {
        root: Some(crate::instructions::RuleFile {
            path: "AGENTS.md".into(),
            text: "Use tabs.".into(),
            truncated: false,
        }),
        nested: Vec::new(),
    };
    // The prefix of every request the subagent makes; a clock in here
    // would void the cache between its steps.
    assert_eq!(plain(Intent::Agent), plain(Intent::Agent));
    let with = build_for(Intent::Agent, Some(&rules), None, None);
    assert!(with.contains("Use tabs."));
    assert!(with.trim_end().ends_with("</project_instructions>"));
    assert!(!plain(Intent::Agent).contains("project_instructions"));
}

#[test]
fn writing_is_only_explained_where_it_can_happen() {
    // The mode binds a subagent as it binds the agent (§7.1), and telling
    // it how edits work in plan would be telling it they do. Read-only Bash
    // IS available in plan mode, so the shell fact stays in both modes.
    let plan = plain(Intent::Plan);
    assert!(plan.contains("Mode: plan"));
    assert!(!plan.contains("working tree"));
    assert!(!plan.contains("<editing>"));
    assert!(!plan.contains("<background_work>"));
    assert!(plan.contains(Shell::default().name()));

    let agent = plain(Intent::Agent);
    assert!(agent.contains("Mode: agent"));
    assert!(agent.contains("working tree"));
    assert!(agent.contains("<editing>"));
    assert!(agent.contains("<background_work>"));
    assert!(agent.contains(Shell::default().name()));
}

#[test]
fn it_is_not_told_about_what_only_the_agent_has() {
    // None of these are among a subagent's tools, so naming them would send
    // it looking.
    for intent in [Intent::Plan, Intent::Agent] {
        let p = plain(intent);
        for forbidden in [
            "TodoWrite",
            "ExitPlanMode",
            "AskUser",
            "SendText",
            "SetTitle",
            "SearchMessage",
            "ExtractMessage",
        ] {
            assert!(!p.contains(forbidden), "{intent:?} mentioned {forbidden}");
        }
    }
}

#[test]
fn tags_are_balanced_in_every_mode() {
    for intent in [Intent::Plan, Intent::Agent] {
        let p = plain(intent);
        for tag in [
            "environment",
            "mode",
            "how_to_work",
            "tools",
            "permissions",
            "report",
            "action_captions",
        ] {
            let open = p.matches(&format!("<{tag}>")).count();
            let close = p.matches(&format!("</{tag}>")).count();
            assert_eq!((open, close), (1, 1), "{intent:?} <{tag}>");
        }
    }
}
