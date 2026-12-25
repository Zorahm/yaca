//! Universal parser for plugin, marketplace, and `npx skills add` inputs.
//!
//! Accepts bare addresses (`owner/repo`, GitHub/GitLab URLs including `/tree/`
//! subpaths, git SSH URLs, local folders, direct `marketplace.json` URLs, and
//! well-known skill hosts) as well as full commands pasted straight from a
//! README (`npx skills add ...`, `/plugin marketplace add ...`, `/plugin install ...`).

use std::path::{Path, PathBuf};

use crate::plugin::claude::is_namespace;
use crate::plugin::install::http::check_http_url;
use crate::plugin::install::marketplace::is_github_shorthand;

/// What kind of installation the user asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Intent {
    /// Auto-detect from repository contents (single plugin, marketplace, or skills).
    Auto,
    /// Explicitly requested skills (`npx skills add ...`, `owner/repo@skill`, `--skill`).
    Skills,
    /// Explicitly requested a marketplace (`/plugin marketplace add ...`).
    Marketplace,
    /// Explicitly requested a plugin (`/plugin install ...`).
    Plugin,
}

/// Where the target lives before fetching.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SourceLocation {
    /// `plugin@marketplace` referencing an entry in a known marketplace.
    CatalogEntry { plugin: String, marketplace: String },
    /// An existing directory on the local filesystem.
    LocalDir { path: PathBuf },
    /// A git repository, optionally pinned to a branch/tag/commit and a subdirectory.
    Git {
        url: String,
        display: String,
        reference: Option<String>,
        subpath: Option<String>,
    },
    /// A direct HTTP(S) URL serving a `marketplace.json` document.
    MarketplaceJson { url: String },
    /// An HTTP(S) host serving `/.well-known/agent-skills/index.json` or `/.well-known/skills/index.json`.
    WellKnown { url: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedInput {
    pub intent: Intent,
    pub location: SourceLocation,
    /// Explicit skill names (`--skill <name>` or `owner/repo@<skill>`).
    pub skills: Vec<String>,
    /// `Some(true)` for `-g`/`--global`, `None` when not specified.
    pub global: Option<bool>,
    /// `true` when `--all` or `--skill *` was given.
    pub select_all: bool,
}

/// Parses a pasted command, URL, shorthand, `plugin@marketplace`, or local folder.
pub fn parse_input(raw: &str) -> Result<ParsedInput, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("enter a repository, URL, folder, or install command".into());
    }
    // Check direct local directory before shell tokenization so Windows paths
    // containing spaces (`C:\My Plugins\foo`) work without quotes.
    let direct_path = expand_tilde(trimmed);
    if direct_path.is_dir() {
        let path = std::fs::canonicalize(&direct_path).map_err(|e| format!("{trimmed}: {e}"))?;
        return Ok(ParsedInput {
            intent: Intent::Auto,
            location: SourceLocation::LocalDir { path },
            skills: Vec::new(),
            global: None,
            select_all: false,
        });
    }

    let tokens = split_shell_tokens(trimmed)?;
    if tokens.is_empty() {
        return Err("enter a repository, URL, folder, or install command".into());
    }

    let (mut intent, rest) = strip_command_prefix(&tokens);
    let mut skills: Vec<String> = Vec::new();
    let mut global: Option<bool> = None;
    let mut select_all = false;
    let mut positional: Vec<String> = Vec::new();

    let mut i = 0;
    while i < rest.len() {
        let tok = rest[i].as_str();
        match tok {
            "--skill" | "-s" => {
                i += 1;
                let Some(val) = rest.get(i) else {
                    return Err("--skill requires a skill name".into());
                };
                for part in val.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                    if part == "*" {
                        select_all = true;
                    } else {
                        skills.push(part.to_string());
                    }
                }
                if intent == Intent::Auto {
                    intent = Intent::Skills;
                }
            }
            "--global" | "-g" => {
                global = Some(true);
            }
            "--all" => {
                select_all = true;
                if intent == Intent::Auto {
                    intent = Intent::Skills;
                }
            }
            "--yes" | "-y" | "--copy" | "--list" | "-l" => {}
            "--agent" | "-a" | "--scope" => {
                // Skip the argument of agent/scope flags from pasted CLI snippets.
                if tok == "--scope" {
                    if let Some(val) = rest.get(i + 1) {
                        if val.eq_ignore_ascii_case("user") || val.eq_ignore_ascii_case("global") {
                            global = Some(true);
                        } else if val.eq_ignore_ascii_case("project")
                            || val.eq_ignore_ascii_case("local")
                        {
                            global = Some(false);
                        }
                    }
                }
                i += 1;
            }
            other if other.starts_with("--skill=") => {
                let val = &other["--skill=".len()..];
                for part in val.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                    if part == "*" {
                        select_all = true;
                    } else {
                        skills.push(part.to_string());
                    }
                }
                if intent == Intent::Auto {
                    intent = Intent::Skills;
                }
            }
            other if other.starts_with("--scope=") => {
                let val = &other["--scope=".len()..];
                if val.eq_ignore_ascii_case("user") || val.eq_ignore_ascii_case("global") {
                    global = Some(true);
                } else if val.eq_ignore_ascii_case("project") || val.eq_ignore_ascii_case("local") {
                    global = Some(false);
                }
            }
            other if other.starts_with("--agent=") => {}
            other if other.starts_with('-') => {
                return Err(format!("unsupported option «{other}»"));
            }
            other => positional.push(other.to_string()),
        }
        i += 1;
    }

    let Some(target) = positional.first().map(String::as_str) else {
        return Err("missing source address".into());
    };

    let (location, inline_skill) = parse_location(target)?;
    if let Some(skill) = inline_skill {
        if skill == "*" {
            select_all = true;
        } else if !skills.contains(&skill) {
            skills.push(skill);
        }
        if intent == Intent::Auto {
            intent = Intent::Skills;
        }
    }
    if matches!(location, SourceLocation::WellKnown { .. }) && intent == Intent::Auto {
        intent = Intent::Skills;
    }

    Ok(ParsedInput {
        intent,
        location,
        skills,
        global,
        select_all,
    })
}

fn strip_command_prefix(tokens: &[String]) -> (Intent, &[String]) {
    let lower: Vec<String> = tokens.iter().map(|t| t.to_ascii_lowercase()).collect();
    let s: Vec<&str> = lower.iter().map(String::as_str).collect();
    match s.as_slice() {
        // `npx skills add ...`, `npx -y skills add ...`, `pnpx skills add ...`, `bunx skills add ...`
        ["npx" | "pnpx" | "bunx", "-y" | "--yes", "skills", "add" | "install", ..] => {
            (Intent::Skills, &tokens[4..])
        }
        ["npx" | "pnpx" | "bunx", "skills", "add" | "install", ..] => {
            (Intent::Skills, &tokens[3..])
        }
        ["skills", "add" | "install", ..] => (Intent::Skills, &tokens[2..]),
        ["yaca", "skills", "add" | "install", ..] => (Intent::Skills, &tokens[3..]),
        // `/plugin marketplace add ...`, `claude plugin marketplace add ...`, `codex plugin marketplace add ...`
        ["/plugin" | "/plugins", "marketplace", "add", ..] => (Intent::Marketplace, &tokens[3..]),
        ["claude" | "codex" | "yaca", "plugin" | "plugins", "marketplace", "add", ..] => {
            (Intent::Marketplace, &tokens[4..])
        }
        // `/plugin install ...`, `claude plugin install ...`, `codex plugin add ...`
        ["/plugin" | "/plugins", "install" | "add", ..] => (Intent::Plugin, &tokens[2..]),
        ["claude" | "codex" | "yaca", "plugin" | "plugins", "install" | "add", ..] => {
            (Intent::Plugin, &tokens[3..])
        }
        _ => (Intent::Auto, tokens),
    }
}

/// Parses one source token into a [`SourceLocation`] plus an optional `@skill` suffix.
fn parse_location(raw: &str) -> Result<(SourceLocation, Option<String>), String> {
    let raw = raw.trim();
    let lower = raw.to_ascii_lowercase();
    if raw.is_empty()
        || raw.starts_with('-')
        || lower.starts_with("ext::")
        || lower.starts_with("fd::")
    {
        return Err(format!("invalid source «{raw}»"));
    }

    let local = expand_tilde(raw);
    if local.is_dir() {
        let path = std::fs::canonicalize(&local).map_err(|e| format!("{raw}: {e}"))?;
        return Ok((SourceLocation::LocalDir { path }, None));
    }

    // SSH git URL (`git@host:owner/repo.git`)
    if raw.starts_with("git@") {
        return Ok((
            SourceLocation::Git {
                url: raw.to_string(),
                display: raw.to_string(),
                reference: None,
                subpath: None,
            },
            None,
        ));
    }

    // `file://`, `ssh://`, `git://`
    if lower.starts_with("file://") || lower.starts_with("ssh://") || lower.starts_with("git://") {
        return Ok((
            SourceLocation::Git {
                url: raw.to_string(),
                display: raw.to_string(),
                reference: None,
                subpath: None,
            },
            None,
        ));
    }

    // HTTP / HTTPS URLs
    if lower.starts_with("https://") || lower.starts_with("http://") {
        return parse_http_url(raw);
    }

    // `plugin@marketplace` vs `owner/repo[@skill][#ref]`
    if !raw.contains('/') {
        if let Some((plugin, market)) = raw.split_once('@') {
            if is_namespace(plugin) && is_namespace(market) {
                return Ok((
                    SourceLocation::CatalogEntry {
                        plugin: plugin.to_string(),
                        marketplace: market.to_string(),
                    },
                    None,
                ));
            }
        }
        // Bare domain like `example.com` (for `npx skills add example.com`)
        if is_bare_domain(raw) {
            let url = format!("https://{raw}");
            check_http_url(&url)?;
            return Ok((SourceLocation::WellKnown { url }, None));
        }
        return Err(format!(
            "«{raw}» is neither a folder, owner/repo, URL, nor plugin@marketplace"
        ));
    }

    // Domain with path (`example.com/docs`) — check before GitHub shorthand so
    // dotted host segments are never mistaken for a GitHub username.
    if let Some((host, _)) = raw.split_once('/') {
        if is_bare_domain(host) {
            let url = format!("https://{raw}");
            check_http_url(&url)?;
            return Ok((SourceLocation::WellKnown { url }, None));
        }
    }

    // GitHub shorthand with optional `@skill` and/or `#ref`:
    // `owner/repo`, `owner/repo@skill`, `owner/repo#ref`, `owner/repo#ref@skill`,
    // `owner/repo@skill#ref`, or `owner/repo/subpath`.
    // Extract `@skill` either before or after `#ref`.
    let (path_part, reference, skill) = split_ref_and_skill(raw);
    let segments: Vec<&str> = path_part.split('/').filter(|s| !s.is_empty()).collect();
    if segments.len() >= 2
        && is_namespace(segments[0])
        && !is_bare_domain(segments[0])
        && is_namespace(segments[1])
    {
        let owner = segments[0];
        let repo = segments[1].trim_end_matches(".git");
        let subpath = if segments.len() > 2 {
            Some(segments[2..].join("/"))
        } else {
            None
        };
        let slug = format!("{owner}/{repo}");
        let display = match (&subpath, &reference) {
            (Some(sub), Some(r)) => format!("{slug}/{sub}#{r}"),
            (Some(sub), None) => format!("{slug}/{sub}"),
            (None, Some(r)) => format!("{slug}#{r}"),
            (None, None) => slug.clone(),
        };
        return Ok((
            SourceLocation::Git {
                url: format!("https://github.com/{slug}.git"),
                display,
                reference,
                subpath,
            },
            skill,
        ));
    }

    Err(format!(
        "«{raw}» is neither a folder, owner/repo, URL, nor plugin@marketplace"
    ))
}

fn split_ref_and_skill(raw: &str) -> (&str, Option<String>, Option<String>) {
    fn take_skill(s: &str) -> (&str, Option<String>) {
        match s.rsplit_once('@') {
            Some((left, right)) if !right.trim().is_empty() && !right.contains('/') => {
                (left.trim(), Some(right.trim().to_string()))
            }
            _ => (s.trim(), None),
        }
    }
    if let Some((before_hash, after_hash)) = raw.split_once('#') {
        let (path_part, skill_before) = take_skill(before_hash);
        let (ref_raw, skill_after) = if skill_before.is_none() {
            take_skill(after_hash)
        } else {
            (after_hash.trim(), None)
        };
        let reference = (!ref_raw.is_empty()).then(|| ref_raw.to_string());
        (path_part, reference, skill_before.or(skill_after))
    } else {
        let (path_part, skill) = take_skill(raw);
        (path_part, None, skill)
    }
}

fn parse_http_url(raw: &str) -> Result<(SourceLocation, Option<String>), String> {
    let raw_clean = raw.trim_end_matches('/');
    let without_query = raw_clean.split(['?', '#']).next().unwrap_or(raw_clean);
    let lower_path = without_query.to_ascii_lowercase();

    // Direct marketplace JSON URL (not a well-known skills index).
    if lower_path.ends_with(".json")
        && !lower_path.contains("/.well-known/agent-skills/")
        && !lower_path.contains("/.well-known/skills/")
    {
        check_http_url(raw_clean)?;
        return Ok((
            SourceLocation::MarketplaceJson {
                url: raw_clean.to_string(),
            },
            None,
        ));
    }

    // Well-known index URL directly.
    if lower_path.contains("/.well-known/agent-skills/")
        || lower_path.contains("/.well-known/skills/")
    {
        check_http_url(raw_clean)?;
        return Ok((
            SourceLocation::WellKnown {
                url: raw_clean.to_string(),
            },
            None,
        ));
    }

    let (scheme, rest) = without_query
        .split_once("://")
        .ok_or_else(|| format!("invalid URL «{raw}»"))?;
    let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
    let host_lower = host.to_ascii_lowercase();
    let segments: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();

    // GitHub URLs: `github.com/owner/repo`, `/tree/<ref>[/<subpath>]`, `/blob/<ref>/<subpath>`
    if (host_lower == "github.com" || host_lower == "www.github.com") && segments.len() >= 2 {
        let owner = segments[0];
        let repo = segments[1].trim_end_matches(".git");
        let slug = format!("{owner}/{repo}");
        if is_github_shorthand(&slug) {
            let (reference, subpath) = if segments.len() >= 4
                && (segments[2] == "tree" || segments[2] == "blob")
            {
                let reference = Some(segments[3].to_string());
                let mut sub: Vec<&str> = segments[4..].to_vec();
                if segments[2] == "blob"
                    && sub
                        .last()
                        .is_some_and(|f| f.eq_ignore_ascii_case("SKILL.md"))
                {
                    sub.pop();
                }
                let subpath = (!sub.is_empty()).then(|| sub.join("/"));
                (reference, subpath)
            } else {
                (None, None)
            };
            let display = match (&subpath, &reference) {
                (Some(sub), _) => format!("{slug}/{sub}"),
                (None, Some(r)) => format!("{slug}#{r}"),
                (None, None) => slug.clone(),
            };
            return Ok((
                SourceLocation::Git {
                    url: format!("https://github.com/{slug}.git"),
                    display,
                    reference,
                    subpath,
                },
                None,
            ));
        }
    }

    // GitLab URLs: `gitlab.com/group/.../repo[/-/tree/<ref>[/<subpath>]]`
    if (host_lower == "gitlab.com" || host_lower == "www.gitlab.com") && segments.len() >= 2 {
        if let Some(dash) = segments.iter().position(|s| *s == "-") {
            let repo_path = segments[..dash].join("/");
            let tail = &segments[dash + 1..];
            let (reference, subpath) =
                if tail.len() >= 2 && (tail[0] == "tree" || tail[0] == "blob") {
                    let reference = Some(tail[1].to_string());
                    let mut sub: Vec<&str> = tail[2..].to_vec();
                    if tail[0] == "blob"
                        && sub
                            .last()
                            .is_some_and(|f| f.eq_ignore_ascii_case("SKILL.md"))
                    {
                        sub.pop();
                    }
                    let subpath = (!sub.is_empty()).then(|| sub.join("/"));
                    (reference, subpath)
                } else {
                    (None, None)
                };
            return Ok((
                SourceLocation::Git {
                    url: format!("{scheme}://{host}/{repo_path}.git"),
                    display: format!("{host}/{repo_path}"),
                    reference,
                    subpath,
                },
                None,
            ));
        }
        let repo_path = segments.join("/");
        let repo_clean = repo_path.trim_end_matches(".git");
        return Ok((
            SourceLocation::Git {
                url: format!("{scheme}://{host}/{repo_clean}.git"),
                display: format!("{host}/{repo_clean}"),
                reference: None,
                subpath: None,
            },
            None,
        ));
    }

    // Explicit `.git` URL on any host (supports optional `#ref` fragment).
    if lower_path.ends_with(".git") {
        let reference = raw_clean
            .split_once('#')
            .map(|(_, r)| r.trim().to_string())
            .filter(|r| !r.is_empty());
        return Ok((
            SourceLocation::Git {
                url: without_query.to_string(),
                display: raw_clean.to_string(),
                reference,
                subpath: None,
            },
            None,
        ));
    }

    // Any other HTTPS/loopback-HTTP URL: treat as well-known host (or fallback to git if needed).
    check_http_url(raw_clean)?;
    Ok((
        SourceLocation::WellKnown {
            url: raw_clean.to_string(),
        },
        None,
    ))
}

fn is_bare_domain(s: &str) -> bool {
    if !s.contains('.') || s.starts_with('.') || s.ends_with('.') || s.contains("..") {
        return false;
    }
    let parts: Vec<&str> = s.split('.').collect();
    parts.len() >= 2
        && parts.last().is_some_and(|tld| {
            tld.len() >= 2 && tld.bytes().all(|b| b.is_ascii_alphabetic())
        })
        && parts.iter().all(|p| {
            !p.is_empty()
                && p.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
}

fn expand_tilde(raw: &str) -> PathBuf {
    if let Some(rest) = raw.strip_prefix("~/").or_else(|| raw.strip_prefix("~\\")) {
        let var = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
        if let Some(home) = std::env::var_os(var) {
            return PathBuf::from(home).join(rest);
        }
    }
    Path::new(raw).to_path_buf()
}

/// Minimal shell-style tokenizer handling single and double quotes so pasted
/// commands like `npx skills add https://github.com/a/b --skill "my skill"`
/// preserve quoted arguments without needing a shell.
fn split_shell_tokens(input: &str) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    let mut chars = input.chars().peekable();
    while let Some(c) = chars.next() {
        match (quote, c) {
            (None, '\'' | '"') => quote = Some(c),
            (Some(q), c) if c == q => quote = None,
            (Some('"'), '\\') => {
                if let Some(&next) = chars.peek() {
                    if matches!(next, '"' | '\\') {
                        cur.push(chars.next().unwrap_or(next));
                    } else {
                        cur.push('\\');
                    }
                } else {
                    cur.push('\\');
                }
            }
            (None, c) if c.is_whitespace() => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            (_, c) => cur.push(c),
        }
    }
    if quote.is_some() {
        return Err("unclosed quote in command".into());
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_npx_skills_add_with_skill_and_global_flags() {
        let p = parse_input(
            r#"npx skills add https://github.com/Leonxlnx/taste-skill --skill "design-taste-frontend" -g"#,
        )
        .unwrap();
        assert_eq!(p.intent, Intent::Skills);
        assert_eq!(p.skills, ["design-taste-frontend"]);
        assert_eq!(p.global, Some(true));
        assert_eq!(
            p.location,
            SourceLocation::Git {
                url: "https://github.com/Leonxlnx/taste-skill.git".into(),
                display: "Leonxlnx/taste-skill".into(),
                reference: None,
                subpath: None,
            }
        );
    }

    #[test]
    fn parses_github_tree_url_and_shorthand_at_skill() {
        let p = parse_input(
            "https://github.com/vercel-labs/agent-skills/tree/main/skills/web-design-guidelines",
        )
        .unwrap();
        assert_eq!(
            p.location,
            SourceLocation::Git {
                url: "https://github.com/vercel-labs/agent-skills.git".into(),
                display: "vercel-labs/agent-skills/skills/web-design-guidelines".into(),
                reference: Some("main".into()),
                subpath: Some("skills/web-design-guidelines".into()),
            }
        );

        let p2 = parse_input("vercel-labs/agent-skills@web-design-guidelines").unwrap();
        assert_eq!(p2.intent, Intent::Skills);
        assert_eq!(p2.skills, ["web-design-guidelines"]);
    }

    #[test]
    fn parses_claude_slash_commands_and_catalog_entries() {
        let m = parse_input("/plugin marketplace add Leonxlnx/taste-skill").unwrap();
        assert_eq!(m.intent, Intent::Marketplace);
        assert!(matches!(m.location, SourceLocation::Git { .. }));

        let c = parse_input("/plugin install taste-skill@taste-skill").unwrap();
        assert_eq!(c.intent, Intent::Plugin);
        assert_eq!(
            c.location,
            SourceLocation::CatalogEntry {
                plugin: "taste-skill".into(),
                marketplace: "taste-skill".into(),
            }
        );
    }

    #[test]
    fn parses_well_known_domains_and_json_marketplace_urls() {
        let wk = parse_input("npx skills add example.com").unwrap();
        assert_eq!(wk.intent, Intent::Skills);
        assert_eq!(
            wk.location,
            SourceLocation::WellKnown {
                url: "https://example.com".into()
            }
        );

        let mj = parse_input("https://example.com/plugins/marketplace.json").unwrap();
        assert_eq!(
            mj.location,
            SourceLocation::MarketplaceJson {
                url: "https://example.com/plugins/marketplace.json".into()
            }
        );
    }
}
