//! Session environment facts for `<environment>`.
//!
//! Kept separate from the static core so the unchanging Yaca instructions stay
//! at the very start of the prompt (maximizing prefix-cache hits across
//! projects, worktrees, and chats). Every fact placed here is fixed when the
//! session opens—never clocks, counters, or mutable tree state.

use std::path::Path;

use crate::isolation::Isolation;
use crate::process::shell::Shell;
use crate::profile::Profile;

/// Which shell the `Bash` tool runs commands through.
///
/// Included whenever `Bash` is offered—in Plan mode as well as Agent mode—so
/// the model never loses a turn to a shell syntax error (such as `&&` in
/// Windows PowerShell 5.1) or hangs on an interactive prompt.
#[cfg(windows)]
pub(crate) fn shell_fact(shell: Shell) -> &'static str {
    use crate::process::shell::PowerShell;

    match shell.powershell() {
        PowerShell::Windows => {
            "Commands run non-interactively (stdin is closed, no TTY) through Windows \
             PowerShell 5.1 (powershell.exe), not cmd and not a POSIX shell. Write \
             PowerShell: `Get-ChildItem`, `$env:NAME`, single quotes around literal \
             arguments, and pass non-interactive flags (e.g. `-y`, `--no-pager`). This \
             version has no `&&` or `||`: chain with `;`, or `a; if ($?) { b }` when the \
             second depends on the first. Programs such as git, cargo, and npm are called \
             as usual.\n"
        }
        PowerShell::Core => {
            "Commands run non-interactively (stdin is closed, no TTY) through PowerShell 7 \
             (pwsh.exe), not cmd and not a POSIX shell. Write PowerShell: `Get-ChildItem`, \
             `$env:NAME`, single quotes around literal arguments, and pass non-interactive \
             flags (e.g. `-y`, `--no-pager`); `&&` and `||` work. Programs such as git, \
             cargo, and npm are called as usual.\n"
        }
    }
}

#[cfg(unix)]
pub(crate) fn shell_fact(shell: Shell) -> &'static str {
    use crate::process::shell::UnixShell;

    match shell.unix() {
        UnixShell::BinBash => {
            "Commands run non-interactively (stdin is closed, no TTY) through /bin/bash -c; pass \
             non-interactive flags (e.g. `-y`, `--no-pager`) so commands do not hang waiting for \
             input.\n"
        }
        UnixShell::UsrBinBash => {
            "Commands run non-interactively (stdin is closed, no TTY) through /usr/bin/bash -c; \
             pass non-interactive flags (e.g. `-y`, `--no-pager`) so commands do not hang waiting \
             for input.\n"
        }
        UnixShell::Sh => {
            "Commands run non-interactively (stdin is closed, no TTY) through /bin/sh -c; pass \
             non-interactive flags (e.g. `-y`, `--no-pager`) so commands do not hang waiting for \
             input.\n"
        }
    }
}

/// Session-fixed environment facts rendered inside `<environment>`.
pub(super) struct Environment<'a> {
    pub(super) project_root: &'a Path,
    pub(super) profile: Profile,
    pub(super) shell: Shell,
    pub(super) has_bash: bool,
    pub(super) sandbox: bool,
    pub(super) headless: bool,
    pub(super) additional_roots: &'a [String],
    pub(super) isolation: Option<&'a Isolation>,
}

/// Appends the `<environment>` section.
pub(super) fn push_environment(s: &mut String, env: &Environment<'_>) {
    let chat = env.profile == Profile::Chat;
    s.push_str("<environment>\n");
    s.push_str(&format!(
        "{}: {}. Use it as the default base for relative paths.\n",
        if chat {
            "The person's folder"
        } else {
            "Project root"
        },
        shown(env.project_root)
    ));

    if env.has_bash {
        s.push_str(shell_fact(env.shell));
    }

    if chat {
        s.push_str(
            "Keep all work inside this chat's folder. Files the user attaches are copied \
             into this folder automatically (under `attachments/`). If the user refers to \
             an external file path without attaching it, ask them to attach it—file tools \
             cannot reach paths outside this folder, and do not use shell commands to read \
             or modify external files directly.",
        );
        if env.has_bash {
            s.push_str(if env.sandbox {
                " Shell commands run inside an OS sandbox restricting writes to this folder \
                 and temporary directories.\n"
            } else {
                " The shell is not a sandbox.\n"
            });
        } else {
            s.push('\n');
        }
    } else if env.has_bash {
        if env.sandbox {
            s.push_str(
                "Shell commands run inside an OS sandbox: writes are restricted to the \
                 session's workspace folders and temporary directories, and sensitive home \
                 credential directories are hidden.\n",
            );
        } else {
            s.push_str(
                "The project is a starting directory, not a shell sandbox. File tools and Bash \
                 can address absolute paths outside the project when needed (relative paths \
                 resolve from the project root), and Bash can run installed programs such as \
                 Python with any existing directory as cwd.\n",
            );
        }
    }

    if env.headless && env.has_bash {
        s.push_str(
            "This is a non-interactive one-shot run: the session exits as soon as you finish \
             without tool calls. Wait for any finite background command (including one moved to \
             background on timeout) with BashWait before giving your final answer; only leave \
             long-running servers or daemons running in the background when the task requires \
             them to stay up.\n",
        );
    }

    if !env.additional_roots.is_empty() {
        s.push_str(
            "Additional folders in this session. Address files in them by their absolute \
             path: a relative path always means the project root. A rollback does not \
             cover them.\n",
        );
        for root in env.additional_roots {
            s.push_str(&format!("- {root}\n"));
        }
    }

    if let Some(isolation) = env.isolation {
        s.push_str(&isolation.note());
    }

    s.push_str("</environment>\n");
}

/// The root as a person would write it.
///
/// `canonicalize` gives Windows paths a verbatim prefix, `\\?\D:\Kod`, which
/// a shell refuses as a working directory and which the model would copy into
/// its commands.
pub(crate) fn shown(root: &Path) -> String {
    let s = root.display().to_string();
    if let Some(share) = s.strip_prefix(r"\\?\UNC\") {
        return format!(r"\\{share}");
    }
    match s.strip_prefix(r"\\?\") {
        Some(rest) => rest.to_string(),
        None => s,
    }
}
