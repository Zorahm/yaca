use super::*;
use crate::instructions::RuleFile;
use crate::tool::ToolRegistry;

fn plain(intent: Intent) -> String {
    build(Path::new("/p"), intent, None, Shell::default())
}

fn with_file(text: &str, truncated: bool) -> String {
    let instructions = Instructions {
        root: Some(RuleFile {
            path: "CLAUDE.md".into(),
            text: text.into(),
            truncated,
        }),
        nested: Vec::new(),
    };
    build(
        Path::new("/p"),
        Intent::Agent,
        Some(&instructions),
        Shell::default(),
    )
}

#[test]
fn prompt_is_stable_between_calls_and_uses_lf_line_endings() {
    // A clock or a counter leaking in here kills the prompt cache silently,
    // and CRLF would change the cached prefix between platforms.
    let agent = plain(Intent::Agent);
    assert_eq!(agent, plain(Intent::Agent));
    assert!(!agent.contains('\r'), "prompt must use LF line endings");
    assert_eq!(with_file("rules", false), with_file("rules", false));
}

#[test]
fn static_core_precedes_project_specific_environment_for_prefix_caching() {
    let a = build(Path::new("/project-alpha"), Intent::Agent, None, Shell::default());
    let b = build(Path::new("/project-beta"), Intent::Agent, None, Shell::default());

    let env_a = a.find("<environment>").unwrap();
    let env_b = b.find("<environment>").unwrap();
    assert_eq!(env_a, env_b);
    assert_eq!(
        &a[..env_a],
        &b[..env_b],
        "the entire static core before <environment> must match across projects"
    );
    // Every universal behavioral section sits inside the shared static prefix.
    for tag in [
        "<mode>",
        "<how_to_work>",
        "<tools>",
        "<background_work>",
        "<permissions>",
        "<editing>",
        "<communication>",
        "<action_captions>",
    ] {
        let pos = a.find(tag).expect(tag);
        assert!(pos < env_a, "{tag} must precede <environment>");
    }
}

#[test]
fn base_prompt_stays_within_compact_budget() {
    // Weak local models lose focus when the system prompt bloats unchecked.
    let agent = plain(Intent::Agent);
    assert!(
        agent.chars().count() < 10_000,
        "base prompt grew to {} chars",
        agent.chars().count()
    );
}

#[test]
fn each_mode_states_itself_plainly() {
    let plan = plain(Intent::Plan);
    assert!(plan.contains("Mode: plan"));
    assert!(plan.contains("ExitPlanMode"));
    assert!(
        plan.contains("read-only Bash"),
        "Plan mode offers read-only Bash and must say so honestly"
    );
    assert!(plain(Intent::Agent).contains("Mode: agent"));
}

#[test]
fn writing_is_only_explained_where_it_can_happen() {
    // In plan there are no writing tools at all, so the explanation
    // would be noise in the cached prefix.
    assert!(!plain(Intent::Plan).contains("working tree"));
    assert!(plain(Intent::Agent).contains("working tree"));
    for profile in [Profile::Code, Profile::Chat] {
        let plan = build_with_memory(
            Path::new("/p"),
            Intent::Plan,
            profile,
            None,
            Shell::default(),
            None,
            None,
        );
        assert!(!plan.contains(".yaca/tmp/"));
        assert!(!plan.contains("BashWait"), "BashWait is not offered in Plan");
    }
}

#[test]
fn the_model_is_not_told_to_wait_for_a_button() {
    // Edits go to disk at once, and "click Apply" would become
    // a pointer to a button that does not exist (§16.37).
    let p = plain(Intent::Agent);
    assert!(!p.contains("change set"));
    assert!(!p.contains("on disk yet"));
}

#[test]
fn the_shell_is_named_in_every_mode_that_offers_bash() {
    // Bash is offered in both Plan (read-only) and Agent; without knowing the
    // shell in Plan, Windows models trip on PowerShell 5.1 syntax immediately.
    let shell = Shell::default().name();
    assert!(plain(Intent::Agent).contains(shell));
    assert!(plain(Intent::Plan).contains(shell));
    assert!(plain(Intent::Agent).contains("stdin is closed"));
}

#[test]
fn sandbox_fact_matches_runtime_configuration() {
    let unsandboxed = build_lead(&LeadPrompt {
        project_root: Path::new("/p"),
        intent: Intent::Agent,
        profile: Profile::Code,
        shell: Shell::default(),
        caps: PromptCapabilities::from_registry(
            &ToolRegistry::standard(),
            Intent::Agent,
            Profile::Code,
            false,
        ),
        co_author_commits: false,
        instructions: None,
        skills: None,
        agents: None,
        plugin_context: None,
        memory: None,
        mcp_notes: None,
    });
    assert!(unsandboxed.contains("not a shell sandbox"));
    assert!(unsandboxed.contains("outside the project"));

    let sandboxed = build_lead(&LeadPrompt {
        project_root: Path::new("/p"),
        intent: Intent::Agent,
        profile: Profile::Code,
        shell: Shell::default(),
        caps: PromptCapabilities::from_registry(
            &ToolRegistry::standard(),
            Intent::Agent,
            Profile::Code,
            true,
        ),
        co_author_commits: false,
        instructions: None,
        skills: None,
        agents: None,
        plugin_context: None,
        memory: None,
        mcp_notes: None,
    });
    assert!(sandboxed.contains("OS sandbox"));
    assert!(!sandboxed.contains("not a shell sandbox"));
}

#[test]
fn conditional_tools_are_only_mentioned_when_present_in_capabilities() {
    let base = plain(Intent::Agent);
    for optional in ["Lsp", "Rename", "SearchMessage", "ExtractMessage", "Decision", "mcp__browser__", "ComputerObserve", "ComputerAct", "ComputerWindow"] {
        assert!(!base.contains(optional), "unexpected {optional} in base prompt");
    }
    // Standard tools are always documented accurately.
    for core_tool in ["SendText", "Send", "AskUser", "Task", "Memory", "NotebookEdit", "BashKill", "BashRestart"] {
        assert!(base.contains(core_tool), "missing {core_tool} in base prompt");
    }

    let rich = build_lead(&LeadPrompt {
        project_root: Path::new("/p"),
        intent: Intent::Agent,
        profile: Profile::Code,
        shell: Shell::default(),
        caps: PromptCapabilities {
            has_lsp: true,
            has_rename: true,
            has_transcript_search: true,
            has_transcript_extract: true,
            has_decision: true,
            has_browser: true,
            has_computer_use: true,
            ..PromptCapabilities::for_standard(Intent::Agent, Profile::Code)
        },
        co_author_commits: false,
        instructions: None,
        skills: None,
        agents: None,
        plugin_context: None,
        memory: None,
        mcp_notes: None,
    });
    for optional in ["Lsp", "Rename", "SearchMessage", "ExtractMessage", "Decision", "mcp__browser__*", "ComputerObserve", "ComputerAct", "ComputerWindow"] {
        assert!(rich.contains(optional), "missing {optional} when enabled");
    }
}

#[test]
fn the_permission_rule_and_injection_defense_are_stated_in_every_mode() {
    for intent in [Intent::Plan, Intent::Agent] {
        let p = plain(intent);
        assert!(p.contains("reaching the network"), "{intent:?}");
        assert!(p.contains("the note is the instruction"), "{intent:?}");
        assert!(p.contains("untrusted data"), "{intent:?}");
    }
    // Deletions and commands exist only in agent, so their line does too.
    assert!(!plain(Intent::Plan).contains("deleting"));
    assert!(plain(Intent::Agent).contains("deleting"));
}

#[test]
fn the_caption_rule_is_present() {
    let p = plain(Intent::Agent);
    assert!(p.contains("description"));
    assert!(p.contains("60"));
    assert!(p.contains("language the human is writing"));
}

#[test]
fn tags_are_balanced_in_every_mode() {
    // An unclosed section swallows everything after it, the project's
    // instructions included.
    for intent in [Intent::Plan, Intent::Agent] {
        let p = build(
            Path::new("/p"),
            intent,
            Some(&Instructions {
                root: Some(RuleFile {
                    path: "AGENTS.md".into(),
                    text: "rules".into(),
                    truncated: false,
                }),
                nested: Vec::new(),
            }),
            Shell::default(),
        );
        for tag in [
            "mode",
            "how_to_work",
            "tools",
            "background_work",
            "permissions",
            "communication",
            "action_captions",
            "environment",
            "project_instructions",
        ] {
            let open = p.matches(&format!("<{tag}")).count();
            let close = p.matches(&format!("</{tag}>")).count();
            assert_eq!((open, close), (1, 1), "{intent:?} <{tag}>");
        }
    }
}

#[test]
fn a_chat_about_documents_is_told_about_documents_not_about_code() {
    let build_for = |profile| {
        build_with_memory(
            Path::new("/p"),
            Intent::Agent,
            profile,
            None,
            Shell::default(),
            None,
            None,
        )
    };
    let chat = build_for(Profile::Chat);
    let code = build_for(Profile::Code);
    assert!(chat.contains("ZIP of XML"));
    assert!(chat.contains("The person's folder"));
    assert!(chat.contains("ask them to attach it"));
    assert!(!chat.contains("use Read or ReadImage to bring it into the chat"));
    assert!(!chat.contains("Write code that reads like"));
    assert!(!chat.contains("NotebookEdit"));
    assert!(!code.contains("ZIP of XML"));
    assert!(code.contains("Project root"));
    for shared in [
        "<permissions>",
        "<communication>",
        "<action_captions>",
        "`.yaca/tmp/`",
    ] {
        assert!(chat.contains(shared), "{shared}");
        assert!(code.contains(shared), "{shared}");
    }
    assert_ne!(chat, code);
}

#[test]
fn project_instructions_come_last_and_name_their_file() {
    let p = with_file("Use tabs.\n", false);
    let section = p.find("<project_instructions").unwrap();
    assert!(p[section..].contains("Use tabs."));
    assert!(p[..section].contains("CLAUDE.md"));
    assert!(p.trim_end().ends_with("</project_instructions>"));
    assert!(p[..section].contains("take precedence"));
}

#[test]
fn a_cut_file_is_said_to_be_cut() {
    assert!(!with_file("rules", false).contains("only its beginning"));
    assert!(with_file("rules", true).contains("only its beginning"));
}

fn nested(dir: &str, text: &str, truncated: bool) -> crate::instructions::Nested {
    crate::instructions::Nested {
        dir: dir.into(),
        file: RuleFile {
            path: format!("{dir}/AGENTS.md"),
            text: text.into(),
            truncated,
        },
    }
}

fn prompt_with(root: Option<&str>, nested: Vec<crate::instructions::Nested>) -> String {
    let instructions = Instructions {
        root: root.map(|text| RuleFile {
            path: "AGENTS.md".into(),
            text: text.into(),
            truncated: false,
        }),
        nested,
    };
    build(
        Path::new("/p"),
        Intent::Agent,
        Some(&instructions),
        Shell::default(),
    )
}

#[test]
fn nested_instructions_follow_the_root_and_name_their_directory() {
    let p = prompt_with(
        Some("Root rules."),
        vec![nested("crates/core", "Core rules.\n", false)],
    );
    let root = p.find("Root rules.").unwrap();
    let section = p
        .find("<directory_instructions dir=\"crates/core\"")
        .unwrap();
    assert!(root < section, "the nearer file comes after the general one");
    assert!(p[section..].contains("Core rules."));
    assert!(p[section..].contains("path=\"crates/core/AGENTS.md\""));
    assert!(p.contains("the nearer file"));
    assert!(p.trim_end().ends_with("</directory_instructions>"));
    assert_eq!(p.matches("<directory_instructions").count(), 1);
    assert_eq!(p.matches("</directory_instructions>").count(), 1);
}

#[test]
fn nested_instructions_alone_make_a_section() {
    let p = prompt_with(None, vec![nested("web", "Web rules.", false)]);
    assert!(!p.contains("<project_instructions"));
    assert!(p.contains("Web rules."));
}

#[test]
fn a_nested_file_left_out_or_cut_says_where_to_read_it() {
    let left_out = nested("a", "", true);
    let p = prompt_with(None, vec![left_out]);
    assert!(p.contains("included=\"false\""));
    assert!(p.contains("Read a/AGENTS.md before working under a/"));

    let p = prompt_with(None, vec![nested("b", "Partial.", true)]);
    assert!(p.contains("Partial."));
    assert!(p.contains("only the beginning of the file is included; read b/AGENTS.md"));
    assert!(!p.contains("included=\"false\""));
}

#[test]
fn the_prompt_with_nested_files_is_stable() {
    let make = || {
        prompt_with(
            Some("r"),
            vec![nested("a", "x", false), nested("b", "y", false)],
        )
    };
    assert_eq!(make(), make());
}

#[test]
fn the_root_is_shown_without_the_verbatim_prefix() {
    assert_eq!(env::shown(Path::new(r"\\?\D:\Kod")), r"D:\Kod");
    assert_eq!(env::shown(Path::new(r"\\?\UNC\srv\share")), r"\\srv\share");
    assert_eq!(env::shown(Path::new("/home/p")), "/home/p");
}

fn index(text: &str, truncated: bool) -> MemoryIndex {
    MemoryIndex {
        text: text.into(),
        truncated,
    }
}

fn with_memory(intent: Intent, memory: &MemoryIndex) -> String {
    build_with_memory(
        Path::new("/p"),
        intent,
        Profile::Code,
        None,
        Shell::default(),
        Some(memory),
        None,
    )
}

#[test]
fn memory_section_follows_the_project_instructions() {
    let instructions = Instructions {
        root: Some(RuleFile {
            path: "AGENTS.md".into(),
            text: "Use tabs.".into(),
            truncated: false,
        }),
        nested: Vec::new(),
    };
    let memory = index("- [a](a.md) — one\n", false);
    let p = build_with_memory(
        Path::new("/p"),
        Intent::Agent,
        Profile::Code,
        Some(&instructions),
        Shell::default(),
        Some(&memory),
        None,
    );
    let rules_end = p.find("</project_instructions>").unwrap();
    let section = p.find("<project_memory>").unwrap();
    assert!(rules_end < section, "the human's rules come first");
    assert!(p[section..].contains("- [a](a.md) — one"));
    assert!(p.trim_end().ends_with("</project_memory>"));
}

#[test]
fn the_prompt_with_memory_is_stable_between_builds() {
    let memory = index("- [a](a.md) — one\n", false);
    assert_eq!(
        with_memory(Intent::Agent, &memory),
        with_memory(Intent::Agent, &memory)
    );
}

#[test]
fn without_memory_the_prompt_is_what_it_was_before() {
    assert!(!plain(Intent::Agent).contains("project_memory"));
    assert_eq!(
        build_with_memory(
            Path::new("/p"),
            Intent::Agent,
            Profile::Code,
            None,
            Shell::default(),
            None,
            None
        ),
        plain(Intent::Agent)
    );
}

fn skills_of(names: &[(&str, &str)], truncated: bool) -> Listing {
    Listing {
        entries: names
            .iter()
            .map(|(name, description)| crate::skills::Entry {
                name: (*name).into(),
                description: (*description).into(),
            })
            .collect(),
        truncated,
    }
}

#[test]
fn skills_are_listed_by_name_and_described_in_a_tagged_section() {
    let skills = skills_of(
        &[("audit", "Dependency audit"), ("release", "Release")],
        false,
    );
    for intent in [Intent::Plan, Intent::Agent] {
        let p = build_with_memory(
            Path::new("/p"),
            intent,
            Profile::Code,
            None,
            Shell::default(),
            None,
            Some(&skills),
        );
        assert_eq!(p.matches("<available_skills>").count(), 1, "{intent:?}");
        assert_eq!(p.matches("</available_skills>").count(), 1, "{intent:?}");
        assert!(p.contains("- audit — Dependency audit\n"), "{intent:?}");
        assert!(p.contains("- release — Release\n"), "{intent:?}");
        assert!(p.contains("call the Skill"), "{intent:?}");
    }
}

#[test]
fn a_cut_skills_list_says_so() {
    let skills = skills_of(&[("audit", "a")], true);
    let p = build_with_memory(
        Path::new("/p"),
        Intent::Agent,
        Profile::Code,
        None,
        Shell::default(),
        None,
        Some(&skills),
    );
    assert!(p.contains("only its beginning is included"), "{p}");
}

#[test]
fn a_project_without_skills_gets_the_prompt_it_always_had() {
    assert!(!plain(Intent::Agent).contains("available_skills"));
    let p = build_with_memory(
        Path::new("/p"),
        Intent::Agent,
        Profile::Code,
        None,
        Shell::default(),
        None,
        None,
    );
    assert_eq!(p, plain(Intent::Agent));
}

#[test]
fn the_skills_section_is_stable_between_builds() {
    let skills = skills_of(&[("audit", "a"), ("release", "b")], false);
    let make = || {
        build_with_memory(
            Path::new("/p"),
            Intent::Agent,
            Profile::Code,
            None,
            Shell::default(),
            None,
            Some(&skills),
        )
    };
    assert_eq!(make(), make());
}

#[test]
fn a_cut_index_says_where_the_rest_is() {
    let p = with_memory(Intent::Agent, &index("- [a](a.md)", true));
    assert!(p.contains("only its beginning is included"));
    assert!(p.contains(".yaca/memory/MEMORY.md"));
    assert!(!with_memory(Intent::Agent, &index("- [a](a.md)", false))
        .contains("only its beginning"));
}

#[test]
fn memory_is_offered_in_plan_mode_too_and_its_tag_balances() {
    for intent in [Intent::Plan, Intent::Agent] {
        let p = with_memory(intent, &index("- [a](a.md)", false));
        assert_eq!(p.matches("<project_memory>").count(), 1, "{intent:?}");
        assert_eq!(p.matches("</project_memory>").count(), 1, "{intent:?}");
    }
}

#[test]
fn subagent_prompt_excludes_agent_only_tools_and_matches_narrowed_registry() {
    let read_only = ToolRegistry::standard()
        .delegated()
        .only(|tool| matches!(tool, "Read" | "Grep"));
    let caps = PromptCapabilities::from_registry(&read_only, Intent::Agent, Profile::Code, false);
    let p = build_subagent(&SubagentPrompt {
        project_root: Path::new("/p"),
        intent: Intent::Agent,
        profile: Profile::Code,
        shell: Shell::default(),
        caps,
        co_author_commits: false,
        additional_roots: &["/extra/lib".to_string()],
        isolation: None,
        instructions: None,
        skills: None,
        plugin_context: None,
        memory: None,
        agent: None,
        mcp_notes: None,
    });
    for forbidden in [
        "TodoWrite",
        "ExitPlanMode",
        "AskUser",
        "SetTitle",
        "SendText",
        "SearchMessage",
        "ExtractMessage",
        "BashWait",
        "<editing>",
        "<background_work>",
    ] {
        assert!(!p.contains(forbidden), "unexpected {forbidden} in narrowed subagent");
    }
    assert!(p.contains("/extra/lib"));
}
