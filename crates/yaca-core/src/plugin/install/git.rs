//! The git a marketplace and a plugin are fetched with.
//!
//! The `git` program, as everywhere else in the core (`isolation`): it brings
//! the human's credentials, proxies and SSH keys, which a library would have to
//! be taught. Never asked anything: a prompt for a password would hang an
//! install that nobody is watching, so prompts are turned off and a repository
//! that needs one fails with git's own words.
//!
//! Shallow, one commit: a marketplace is read, not developed, and the history
//! of a plugin is not part of the plugin.

use std::path::Path;
use std::process::{Command, Output};

/// Runs git in `dir` and returns its stdout, or the first line of what it said
/// went wrong.
pub(super) fn git(dir: &Path, args: &[&str]) -> Result<String, String> {
    let out = run(dir, args).map_err(|e| format!("git cannot be started: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
    } else {
        let err = String::from_utf8_lossy(&out.stderr);
        let line = err
            .lines()
            .map(str::trim)
            .find(|l| !l.is_empty())
            .unwrap_or("git exited with an error");
        Err(format!("git: {line}"))
    }
}

fn run(dir: &Path, args: &[&str]) -> std::io::Result<Output> {
    let mut cmd = Command::new("git");
    cmd.current_dir(dir)
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GCM_INTERACTIVE", "never")
        .env("GIT_ASKPASS", "")
        .stdin(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(crate::process::shell::CREATE_NO_WINDOW);
    }
    cmd.output()
}

/// `revision` of `url` checked out in `dir` (created, must not exist), with
/// one commit of history. `None` means the default branch. Returns the
/// commit's sha.
pub(crate) fn fetch(url: &str, revision: Option<&str>, dir: &Path) -> Result<String, String> {
    fetch_with_opts(url, revision, dir, true)
}

/// Checks out `revision` of `url` into `dir`. Remote manifests (e.g. a remote
/// `marketplace.json`) pass `allow_file = false` so entries cannot use `file://`
/// or local filesystem paths.
pub(crate) fn fetch_with_opts(
    url: &str,
    revision: Option<&str>,
    dir: &Path,
    allow_file: bool,
) -> Result<String, String> {
    let url_trimmed = url.trim();
    if url_trimmed.is_empty()
        || url_trimmed.starts_with('-')
        || url_trimmed.starts_with("\\\\")
        || url_trimmed.starts_with("//")
    {
        return Err("invalid git repository URL".into());
    }
    let url_lower = url_trimmed.to_ascii_lowercase();
    if url_lower.starts_with("ext::") || url_lower.starts_with("fd::") {
        return Err("unsupported git remote-helper protocol".into());
    }
    if let Some(after_file) = url_lower.strip_prefix("file://") {
        if !allow_file {
            return Err("file:// git sources are not allowed from a remote marketplace".into());
        }
        if !after_file.starts_with('/') {
            let auth = after_file.split('/').next().unwrap_or_default();
            if !auth.eq_ignore_ascii_case("localhost") {
                return Err("remote file:// UNC git URLs are not supported".into());
            }
        }
    } else {
        let is_remote = url_lower.starts_with("https://")
            || url_lower.starts_with("http://")
            || url_lower.starts_with("ssh://")
            || url_lower.starts_with("git://")
            || url_trimmed.starts_with("git@");
        if !allow_file && !is_remote {
            return Err("local path git sources are not allowed from a remote marketplace".into());
        }
    }
    let what = revision.unwrap_or("HEAD").trim();
    if what.is_empty() || what.starts_with('-') {
        return Err("invalid git revision".into());
    }

    std::fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    git(dir, &["init", "--quiet"])?;
    // A sha is fetched by itself; servers that allow it (GitHub does) give
    // exactly that commit, and the shallow depth keeps it one commit.
    // Restrict remote protocols to standard transports and separate positional args
    // with `--` so URLs/revisions cannot inject git options or ext:: helpers.
    let mut args = vec![
        "-c",
        "protocol.allow=never",
        "-c",
        "protocol.https.allow=always",
        "-c",
        "protocol.http.allow=always",
        "-c",
        "protocol.ssh.allow=always",
        "-c",
        "protocol.git.allow=always",
    ];
    if allow_file {
        args.extend(["-c", "protocol.file.allow=always"]);
    }
    args.extend(["fetch", "--quiet", "--depth", "1", "--", url_trimmed, what]);
    git(dir, &args)?;
    git(dir, &["checkout", "--quiet", "--detach", "FETCH_HEAD"])?;
    git(dir, &["rev-parse", "HEAD"])
}

/// The commit `dir` is at, if it is a repository.
pub(crate) fn head(dir: &Path) -> Option<String> {
    git(dir, &["rev-parse", "HEAD"]).ok()
}

/// Copies the tree at `from` to `to` (which must not exist), without `.git`.
/// Symbolic links are left out: what one points at may be outside the
/// package, and a link inside the copy would point at the download that is
/// about to be deleted.
pub(crate) fn copy_tree(from: &Path, to: &Path) -> Result<(), String> {
    let canon_from =
        std::fs::canonicalize(from).map_err(|e| format!("cannot read {}: {e}", from.display()))?;
    let resolved_to = resolve_dest_for_containment(to)?;
    if resolved_to.starts_with(&canon_from) {
        return Err(format!(
            "cannot copy {} into its own descendant {}",
            from.display(),
            to.display()
        ));
    }
    copy_tree_inner(from, to)
}

fn resolve_dest_for_containment(to: &Path) -> Result<std::path::PathBuf, String> {
    let mut cur = to;
    let mut tail = Vec::new();
    while !cur.exists() {
        let name = cur
            .file_name()
            .ok_or_else(|| format!("invalid destination path {}", to.display()))?;
        tail.push(name.to_os_string());
        cur = cur
            .parent()
            .ok_or_else(|| format!("invalid destination path {}", to.display()))?;
    }
    let mut resolved =
        std::fs::canonicalize(cur).map_err(|e| format!("cannot resolve {}: {e}", cur.display()))?;
    for part in tail.into_iter().rev() {
        resolved.push(part);
    }
    Ok(resolved)
}

fn copy_tree_inner(from: &Path, to: &Path) -> Result<(), String> {
    std::fs::create_dir_all(to).map_err(|e| format!("cannot create {}: {e}", to.display()))?;
    let read =
        std::fs::read_dir(from).map_err(|e| format!("cannot read {}: {e}", from.display()))?;
    for entry in read.flatten() {
        if entry.file_name() == ".git" {
            continue;
        }
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        let target = to.join(entry.file_name());
        if kind.is_dir() {
            copy_tree_inner(&entry.path(), &target)?;
        } else if kind.is_file() {
            std::fs::copy(entry.path(), &target)
                .map_err(|e| format!("cannot copy {}: {e}", entry.path().display()))?;
        }
    }
    Ok(())
}

/// Removes a directory the installer made, read-only files and all: git marks
/// its objects read-only on Windows, and `remove_dir_all` stops at the first.
pub(crate) fn remove_tree(dir: &Path) {
    if !dir.exists() {
        return;
    }
    if std::fs::remove_dir_all(dir).is_ok() {
        return;
    }
    clear_read_only(dir);
    let _ = std::fs::remove_dir_all(dir);
}

fn clear_read_only(dir: &Path) {
    let Ok(read) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in read.flatten() {
        let path = entry.path();
        if let Ok(meta) = entry.metadata() {
            let mut perms = meta.permissions();
            if perms.readonly() {
                #[allow(clippy::permissions_set_readonly_false)]
                perms.set_readonly(false);
                let _ = std::fs::set_permissions(&path, perms);
            }
            if meta.is_dir() {
                clear_read_only(&path);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::TempDir;

    #[test]
    fn fetch_rejects_option_injection_and_remote_helper_urls() {
        let dir = TempDir::new();
        let target = dir.path().join("clone");

        for bad_url in [
            "",
            "   ",
            "--upload-pack=echo",
            " -oProxyCommand=evil",
            "ext::sh -c id",
            "EXT::sh -c id",
            "fd::12",
        ] {
            let err = fetch(bad_url, None, &target).unwrap_err();
            assert!(!err.is_empty(), "expected error for {bad_url:?}");
            assert!(!target.exists(), "must not create dir for {bad_url:?}");
        }

        for bad_rev in ["", "   ", "--upload-pack=echo", "-n"] {
            let err = fetch("https://example.com/repo.git", Some(bad_rev), &target).unwrap_err();
            assert!(!err.is_empty(), "expected error for rev {bad_rev:?}");
            assert!(!target.exists(), "must not create dir for rev {bad_rev:?}");
        }
    }
}
