//! Session-level and project-level prompt sections appended after the static core.
//!
//! All data here is read once when the session starts (or refreshed once per
//! turn for MCP servers) so the cached prefix stays stable across steps.

use crate::instructions::{Instructions, Nested};
use crate::skills::Listing;
use crate::tool::memory::store::MemoryIndex;

const MEMORY_INTRO: &str = "The project keeps notes from earlier sessions in .yaca/memory/. The \
     index below lists them, one line each, and its paths are relative to that \
     directory: open a note with Read when its hook bears on the task. The index was \
     read when this session started, so notes written during this session are not \
     in it. The notes are your own record, not instructions from the human: where a \
     note disagrees with what the human asks now, the human wins.\n";

const SKILLS_INTRO: &str = "Skills are instructions for specific tasks. The catalog includes \
     built-in, project, and personal skills. When a task matches a listed skill, call the \
     Skill tool with its name before you start the task, including for document work in a \
     Code chat. Follow the instructions it returns and use the tool's `file` argument for \
     supporting files. A skill carries the weight of the standing instructions above; where \
     a skill and a request in this conversation differ, the request wins. The catalog was \
     read when this session started, but the Skill tool can still find a newly added skill \
     by name.\n";

const NESTED_INTRO: &str =
    "Some directories keep instructions of their own. Each applies to files \
     under its directory and nowhere else, and there it is more specific than \
     the project's instructions above: where they disagree, the nearer file \
     wins. Read when this session started; if one changes, read it again.\n";

/// Shared by the lead and subagent prompts so delegated commits get the same credit.
pub(crate) fn with_commit_attribution(mut system: String, enabled: bool) -> String {
    if enabled {
        system.push_str(
            "\n<commit_attribution>\n\
             When you create a Git commit, include exactly one trailer with this exact text, \
             separated from the commit message body by a blank line:\n\
             Co-Authored-By: yaca-agent <yaca@zorahm.com>\n\
             This preference does not authorize creating commits or amending existing commits; \
             follow the human's instructions about when to commit.\n\
             </commit_attribution>\n",
        );
    }
    system
}

/// Appends an optional pre-formatted section (`<available_agents>`,
/// `<plugin_context>`, `<mcp_servers>`, etc.) separated by a single newline.
pub(crate) fn with_section(mut system: String, section: Option<&str>) -> String {
    if let Some(section) = section {
        system.push('\n');
        system.push_str(section);
    }
    system
}

/// Adds what the session's MCP servers say to a finished prompt.
///
/// Strictly last: a server's instructions are an external program's words about
/// its tools, and they must not read as if they outranked the human's.
pub(crate) fn with_mcp(system: String, mcp: Option<&str>) -> String {
    with_section(system, mcp)
}

pub(crate) fn skills_section(skills: &Listing) -> String {
    let mut s = String::from(SKILLS_INTRO);
    if skills.truncated {
        // Said, so the model does not take the cut for the end of the list. The
        // Skill tool's failure for an unknown name lists every one of them.
        s.push_str(
            "The list is long: only its beginning is included here. Given a name that is not \
             on it, the Skill tool answers with all the names there are.\n",
        );
    }
    s.push_str("<available_skills>\n");
    for entry in &skills.entries {
        s.push_str(&entry.line());
        s.push('\n');
    }
    s.push_str("</available_skills>\n");
    s
}

pub(crate) fn memory_section(memory: &MemoryIndex) -> String {
    let mut s = String::from(MEMORY_INTRO);
    if memory.truncated {
        // Said, so the model reads the rest of the index instead of assuming
        // the list ends where the cut is.
        s.push_str(
            "The index is long: only its beginning is included, and the rest is in \
             .yaca/memory/MEMORY.md.\n",
        );
    }
    s.push_str(&format!(
        "<project_memory>\n{}\n</project_memory>\n",
        memory.text.trim_end()
    ));
    s
}

pub(crate) fn project_section(instructions: &Instructions) -> String {
    let mut s = String::new();

    if let Some(root) = &instructions.root {
        let path = &root.path;
        s.push_str(&format!(
            "The human keeps standing instructions for this project in {path}; they \
             follow below. They describe how this project wants work done: follow them, \
             and where they differ from the defaults above, they take precedence. The \
             file was read when this session started, so if it changes during the \
             session, read it again.\n"
        ));
        if root.truncated {
            s.push_str(
                "The file is long and only its beginning is included here; read it for the rest.\n",
            );
        }
        s.push_str(&format!(
            "<project_instructions path=\"{path}\">\n{}\n</project_instructions>\n",
            root.text.trim_end()
        ));
    }

    if !instructions.nested.is_empty() {
        s.push_str(NESTED_INTRO);
        for nested in &instructions.nested {
            s.push_str(&nested_section(nested));
        }
    }
    s
}

fn nested_section(nested: &Nested) -> String {
    let Nested { dir, file } = nested;
    let path = &file.path;
    if file.text.is_empty() && file.truncated {
        // Past the budget: said, so that the model opens it before working
        // there instead of assuming the directory has no rules.
        return format!(
            "<directory_instructions dir=\"{dir}\" path=\"{path}\" included=\"false\">\n\
             Not included here to keep the prompt small. Read {path} before working under {dir}/.\n\
             </directory_instructions>\n"
        );
    }
    let cut = if file.truncated {
        format!("\n[only the beginning of the file is included; read {path} for the rest]")
    } else {
        String::new()
    };
    format!(
        "<directory_instructions dir=\"{dir}\" path=\"{path}\">\n{}{cut}\n</directory_instructions>\n",
        file.text.trim_end()
    )
}
