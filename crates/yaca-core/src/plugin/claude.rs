//! Claude Code plugins: `.claude-plugin/plugin.json` and its components.
//!
//! Read leniently, as Claude Code reads them: only `name` is required, and a
//! component Yaca has no subsystem for is a note on the plugin rather than a
//! reason to drop it. Most plugins on a machine were written for Claude Code
//! and tested nowhere else; refusing one for a field Yaca does not use would
//! leave the human with nothing.
//!
//! The manifest may point a component at other paths. For skills, commands,
//! hooks and MCP servers those add to the default location rather than replace
//! it, which is Claude Code's rule; the same directory named twice is read once.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde_json::Value;

use super::hooks::{self, PluginHook};
use super::{contained, Contents};
use crate::lsp::LspServerSettings;
use crate::mcp::McpServerSettings;
use crate::slash::SlashCommand;
use crate::workspace::roots::plain;

pub const MANIFEST_DIR: &str = ".claude-plugin";
pub const MANIFEST: &str = "plugin.json";

/// Maximum nesting depth when walking `commands/` subdirectories.
const MAX_COMMAND_DEPTH: usize = 4;

/// Loads the plugin at `root` (canonical), or says why it cannot be.
///
/// The manifest is optional in Claude Code: without one, the components are
/// looked for in their default places and the plugin takes the name it was
/// installed under, `fallback_name`.
pub fn load(root: &Path, fallback_name: Option<&str>) -> Result<Contents, String> {
    let fields = match read_manifest(root)? {
        Some(fields) => fields,
        None => match fallback_name {
            Some(name) => {
                serde_json::Map::from_iter([("name".to_string(), Value::String(name.into()))])
            }
            None => return Err("no .claude-plugin/plugin.json".into()),
        },
    };
    let name = match fields.get("name").and_then(Value::as_str).map(str::trim) {
        Some(n) if is_namespace(n) => n.to_string(),
        Some(n) => return Err(format!("name «{n}» cannot be typed after a slash: only Latin letters, digits, - _ . are allowed")),
        None => return Err("plugin.json has no name".into()),
    };
    // Marketplace entries with `strict: false` declare their own component list
    // (often selecting a subset from `"source": "./"`). In that mode an explicit
    // component field replaces the default directory instead of adding to it.
    let strict = fields
        .get("strict")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let text_field = |key: &str| fields.get(key).and_then(Value::as_str).map(str::to_string);
    let mut c = Contents::named(name, text_field("version"), text_field("description"));

    for dir in paths(root, "skills", fields.get("skills"), strict, &mut c.notes) {
        if dir.is_dir() {
            push_unique(&mut c.skill_dirs, dir);
        }
    }

    for path in paths(root, "agents", fields.get("agents"), strict, &mut c.notes) {
        if path.is_dir() || (path.is_file() && path.extension().is_some_and(|e| e == "md")) {
            push_unique(&mut c.agent_dirs, path);
        }
    }

    let mut command_files = Vec::new();
    for path in paths(
        root,
        "commands",
        fields.get("commands"),
        strict,
        &mut c.notes,
    ) {
        command_files.extend(markdown_files(&path));
    }
    command_files.sort_by(|a, b| a.1.cmp(&b.1));
    command_files.dedup_by(|a, b| a.1 == b.1);
    c.commands = commands(root, &c.name, &command_files);

    c.mcp_servers = mcp(root, fields.get("mcpServers"), strict, &mut c.notes);
    c.lsp_servers = lsp(root, fields.get("lspServers"), strict, &mut c.notes);
    c.hooks = hooks_of(root, fields.get("hooks"), strict, &mut c.notes);

    let empty = c.skill_dirs.is_empty()
        && c.agent_dirs.is_empty()
        && c.commands.is_empty()
        && c.mcp_servers.is_empty()
        && c.lsp_servers.is_empty()
        && c.hooks.is_empty();
    for (key, default, what) in [("outputStyles", "output-styles", "output styles")] {
        if fields.contains_key(key) || root.join(default).exists() {
            c.notes
                .push(format!("{what} of the plugin are not supported in Yaca"));
        }
    }
    if empty && c.notes.is_empty() {
        c.notes
            .push("the plugin has nothing that Yaca can load".into());
    }
    Ok(c)
}

fn read_manifest(root: &Path) -> Result<Option<serde_json::Map<String, Value>>, String> {
    let path = root.join(MANIFEST_DIR).join(MANIFEST);
    if !path.exists() {
        return Ok(None);
    }
    let manifest =
        contained(root, &path).ok_or(".claude-plugin/plugin.json points outside the plugin")?;
    let text =
        std::fs::read_to_string(&manifest).map_err(|e| format!("cannot read plugin.json: {e}"))?;
    match serde_json::from_str(&text).map_err(|e| format!("plugin.json is not JSON: {e}"))? {
        Value::Object(fields) => Ok(Some(fields)),
        _ => Err("plugin.json is not an object".into()),
    }
}

/// What a component's name may be prefixed with: it is typed after a slash.
pub fn is_namespace(name: &str) -> bool {
    (1..=64).contains(&name.len())
        && !name.starts_with('.')
        && !name.ends_with('.')
        && !name.contains("..")
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_' || b == b'.')
}

/// The default location of a component and whatever the manifest adds, each
/// checked to stay inside the plugin. Paths that do not exist are left out.
///
/// When `strict` is `false` and the manifest explicitly lists paths, only those
/// declared paths are read so non-strict marketplace subsets do not pull in
/// sibling components from the repository root.
fn paths(
    root: &Path,
    default: &str,
    declared: Option<&Value>,
    strict: bool,
    notes: &mut Vec<String>,
) -> Vec<PathBuf> {
    let mut raw = Vec::new();
    if strict || declared.is_none() {
        raw.push(default.to_string());
    }
    match declared {
        None => {}
        Some(Value::String(s)) => raw.push(s.clone()),
        Some(Value::Array(items)) => {
            raw.extend(items.iter().filter_map(Value::as_str).map(str::to_string))
        }
        Some(_) => notes.push(format!(
            "{default}: the manifest has neither a path nor a list of paths"
        )),
    }
    let mut out = Vec::new();
    for path in raw {
        let full = root.join(path.trim_start_matches("./"));
        if !full.exists() {
            continue;
        }
        match contained(root, &full) {
            Some(p) => push_unique(&mut out, p),
            None => notes.push(format!("{path} points outside the plugin and was skipped")),
        }
    }
    out
}

fn push_unique(list: &mut Vec<PathBuf>, path: PathBuf) {
    if !list.contains(&path) {
        list.push(path);
    }
}

/// The `.md` files a command path stands for: `(command_stem, file_path)`.
/// Subdirectories under `commands/` become colon-separated segments
/// (`commands/git/pr.md` → `git:pr`).
fn markdown_files(path: &Path) -> Vec<(String, PathBuf)> {
    let is_md = |p: &Path| p.extension().is_some_and(|e| e == "md");
    if path.is_file() {
        return if is_md(path) {
            match path.file_stem().and_then(|s| s.to_str()) {
                Some(stem) => vec![(stem.to_string(), path.to_path_buf())],
                None => Vec::new(),
            }
        } else {
            Vec::new()
        };
    }
    let mut out = Vec::new();
    walk_commands(path, path, 0, &mut out);
    out
}

fn walk_commands(base: &Path, dir: &Path, depth: usize, out: &mut Vec<(String, PathBuf)>) {
    let Ok(read) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<_> = read.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let name = entry.file_name();
        if name.to_string_lossy().starts_with('.') {
            continue;
        }
        let path = entry.path();
        if path.is_dir() {
            if depth + 1 < MAX_COMMAND_DEPTH {
                walk_commands(base, &path, depth + 1, out);
            }
        } else if path.is_file() && path.extension().is_some_and(|e| e == "md") {
            let Ok(rel) = path.strip_prefix(base) else {
                continue;
            };
            let rel_no_ext = rel.with_extension("");
            let segments: Vec<&str> = rel_no_ext
                .components()
                .filter_map(|c| c.as_os_str().to_str())
                .collect();
            if !segments.is_empty() {
                out.push((segments.join(":"), path));
            }
        }
    }
}

/// Commands under the plugin's name: `commands/review.md` of `tools` is
/// `/tools:review`. The plugin's root is put where the body names it, since
/// that is how a command reaches the scripts it ships with.
fn commands(root: &Path, namespace: &str, files: &[(String, PathBuf)]) -> Vec<SlashCommand> {
    let root_text = plain(root);
    let mut out: Vec<SlashCommand> = files
        .iter()
        .filter_map(|(stem, file)| {
            let safe_file = contained(root, file)?;
            let text = std::fs::read_to_string(&safe_file).ok()?;
            let mut command = crate::slash::parse(format!("{namespace}:{stem}"), &text);
            command.body = substitute(&command.body, &root_text);
            crate::slash::is_command_name(&command.name).then_some(command)
        })
        .collect();
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

/// `${CLAUDE_PLUGIN_ROOT}` and `${PLUGIN_ROOT}` in text a plugin ships.
pub fn substitute(text: &str, root: &str) -> String {
    text.replace("${CLAUDE_PLUGIN_ROOT}", root)
        .replace("${PLUGIN_ROOT}", root)
}

/// `.mcp.json` at the root and whatever `mcpServers` adds: a path to such a
/// file, a list of paths, or the servers written inline.
fn mcp(
    root: &Path,
    declared: Option<&Value>,
    strict: bool,
    notes: &mut Vec<String>,
) -> BTreeMap<String, McpServerSettings> {
    let mut servers = BTreeMap::new();
    let files = match declared {
        Some(Value::Object(inline)) => {
            let map = inline
                .get("mcpServers")
                .and_then(Value::as_object)
                .unwrap_or(inline);
            add_servers(map, &mut servers, notes);
            if strict {
                paths(root, ".mcp.json", None, true, notes)
            } else {
                Vec::new()
            }
        }
        other => paths(root, ".mcp.json", other, strict, notes),
    };
    for file in files.into_iter().filter(|f| f.is_file()) {
        let parsed = std::fs::read_to_string(&file)
            .ok()
            .and_then(|t| serde_json::from_str::<Value>(&t).ok());
        let Some(Value::Object(doc)) = parsed else {
            notes.push(format!(
                "{} is not JSON, its servers were not loaded",
                plain(&file)
            ));
            continue;
        };
        let map = doc
            .get("mcpServers")
            .and_then(Value::as_object)
            .unwrap_or(&doc);
        add_servers(map, &mut servers, notes);
    }
    servers
}

fn add_servers(
    map: &serde_json::Map<String, Value>,
    servers: &mut BTreeMap<String, McpServerSettings>,
    notes: &mut Vec<String>,
) {
    for (name, entry) in map {
        if entry.get("type").and_then(Value::as_str) == Some("sse") {
            notes.push(format!(
                "server «{name}»: the sse transport is not supported in Yaca"
            ));
            continue;
        }
        match serde_json::from_value::<McpServerSettings>(entry.clone()) {
            Ok(settings) => {
                servers.insert(name.clone(), settings);
            }
            Err(e) => notes.push(format!("server «{name}» could not be parsed: {e}")),
        }
    }
}

/// `.lsp.json` at the root and whatever `lspServers` adds: a path to such a
/// file, a list of paths, or the servers written inline.
fn lsp(
    root: &Path,
    declared: Option<&Value>,
    strict: bool,
    notes: &mut Vec<String>,
) -> BTreeMap<String, LspServerSettings> {
    let mut servers = BTreeMap::new();
    let files = match declared {
        Some(Value::Object(inline)) => {
            let map = inline
                .get("lspServers")
                .and_then(Value::as_object)
                .unwrap_or(inline);
            add_lsp_servers(map, &mut servers, notes);
            if strict {
                paths(root, ".lsp.json", None, true, notes)
            } else {
                Vec::new()
            }
        }
        other => paths(root, ".lsp.json", other, strict, notes),
    };
    for file in files.into_iter().filter(|f| f.is_file()) {
        let parsed = std::fs::read_to_string(&file)
            .ok()
            .and_then(|t| serde_json::from_str::<Value>(&t).ok());
        let Some(Value::Object(doc)) = parsed else {
            notes.push(format!(
                "{} is not JSON, its language servers were not loaded",
                plain(&file)
            ));
            continue;
        };
        let map = doc
            .get("lspServers")
            .and_then(Value::as_object)
            .unwrap_or(&doc);
        add_lsp_servers(map, &mut servers, notes);
    }
    servers
}

fn add_lsp_servers(
    map: &serde_json::Map<String, Value>,
    servers: &mut BTreeMap<String, LspServerSettings>,
    notes: &mut Vec<String>,
) {
    for (name, entry) in map {
        let Some(obj) = entry.as_object() else {
            notes.push(format!(
                "language server «{name}»: an object was expected"
            ));
            continue;
        };
        if let Some(transport) = obj.get("transport").and_then(Value::as_str) {
            if !transport.eq_ignore_ascii_case("stdio") {
                notes.push(format!(
                    "language server «{name}»: transport «{transport}» is not supported in Yaca"
                ));
                continue;
            }
        }
        let Some(command) = obj
            .get("command")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            notes.push(format!("language server «{name}» has no command"));
            continue;
        };
        let args: Vec<String> = obj
            .get("args")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        let env: BTreeMap<String, String> = obj
            .get("env")
            .and_then(Value::as_object)
            .map(|m| {
                m.iter()
                    .filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_string())))
                    .collect()
            })
            .unwrap_or_default();
        let mut extensions: Vec<String> = Vec::new();
        if let Some(ext_map) = obj.get("extensionToLanguage").and_then(Value::as_object) {
            for ext in ext_map.keys() {
                let clean = ext.trim().trim_start_matches('.').to_ascii_lowercase();
                if !clean.is_empty() && !extensions.contains(&clean) {
                    extensions.push(clean);
                }
            }
        }
        if let Some(ext_arr) = obj.get("extensions").and_then(Value::as_array) {
            for ext in ext_arr.iter().filter_map(Value::as_str) {
                let clean = ext.trim().trim_start_matches('.').to_ascii_lowercase();
                if !clean.is_empty() && !extensions.contains(&clean) {
                    extensions.push(clean);
                }
            }
        }
        if extensions.is_empty() {
            notes.push(format!(
                "language server «{name}» has no extensionToLanguage or extensions"
            ));
            continue;
        }
        let disabled = obj
            .get("disabled")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        servers.insert(
            name.clone(),
            LspServerSettings {
                command: command.to_string(),
                args,
                env,
                extensions,
                disabled,
            },
        );
    }
}

/// `hooks/hooks.json` and whatever `hooks` adds: a path, a list of paths, or
/// the hooks written inline.
fn hooks_of(
    root: &Path,
    declared: Option<&Value>,
    strict: bool,
    notes: &mut Vec<String>,
) -> Vec<PluginHook> {
    let mut out = Vec::new();
    let files = match declared {
        Some(inline @ Value::Object(_)) => {
            out.extend(hooks::parse(inline, notes));
            if strict {
                paths(root, "hooks/hooks.json", None, true, notes)
            } else {
                Vec::new()
            }
        }
        other => paths(root, "hooks/hooks.json", other, strict, notes),
    };
    for file in files.into_iter().filter(|f| f.is_file()) {
        match std::fs::read_to_string(&file)
            .ok()
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        {
            Some(doc) => out.extend(hooks::parse(&doc, notes)),
            None => notes.push(format!(
                "{} is not JSON, its hooks were not loaded",
                plain(&file)
            )),
        }
    }
    out
}
