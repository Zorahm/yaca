//! On-demand schema loading for deferred tools (`ToolSearch`).
//!
//! Sending every secondary and MCP tool's full JSON schema on every turn burns
//! thousands of prompt tokens even when the task only needs core file and shell
//! operations. Instead, non-core tools are advertised by a compact one-line
//! catalog inside `ToolSearch`'s description and loaded into the active schema
//! list once the model searches for or selects them.
//!
//! Loaded tool schemas are appended in activation order after the core tools so
//! the prompt prefix before newly loaded tools remains byte-identical for
//! provider prefix caches.

use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use serde_json::{json, Value};

use super::{Narration, Tool, ToolCtx, ToolOutput, ToolRegistry};
use crate::error::ToolError;
use crate::intent::Intent;
use crate::profile::Profile;

/// Maximum number of deferred tools returned and activated per search query.
const DEFAULT_MAX_RESULTS: usize = 5;
const MAX_RESULTS_CAP: usize = 20;

/// Maximum number of deferred tools enumerated inline inside `ToolSearch`'s
/// description before collapsing the remainder behind keyword search.
const CATALOG_INLINE_CAP: usize = 60;

/// Maximum length of each one-line summary in `ToolSearch`'s catalog.
const SUMMARY_MAX_CHARS: usize = 84;

/// Session-scoped state allowing `ToolSearch` to inspect the active registry
/// and activate deferred tools for subsequent model steps.
#[derive(Clone)]
pub struct ToolSearchCatalog {
    pub registry: Arc<ToolRegistry>,
    pub intent: Intent,
    pub profile: Profile,
    pub loaded: Arc<Mutex<Vec<String>>>,
}

impl ToolSearchCatalog {
    pub fn new(
        registry: Arc<ToolRegistry>,
        intent: Intent,
        profile: Profile,
        loaded: Arc<Mutex<Vec<String>>>,
    ) -> Self {
        ToolSearchCatalog {
            registry,
            intent,
            profile,
            loaded,
        }
    }

    fn activate(&self, names: &[&str]) {
        let mut loaded = self.loaded.lock().unwrap();
        for name in names {
            if !loaded.iter().any(|existing| existing == name) {
                loaded.push((*name).to_string());
            }
        }
    }
}

pub struct ToolSearch;

impl ToolSearch {
    /// Builds the tool description dynamically for the deferred tools available
    /// in the current `(intent, profile)` so the model always sees the exact
    /// set of discoverable tools without paying for their JSON schemas up front.
    pub fn description_for(deferred: &[Arc<dyn Tool>]) -> String {
        let mut out = String::from(
            "Load full JSON schemas for deferred tools so you can call them. \
             Pass `select:ToolA,ToolB` for exact names, or space-separated keywords \
             (prefix `+word` to require a keyword). Available deferred tools:\n",
        );
        for tool in deferred.iter().take(CATALOG_INLINE_CAP) {
            out.push_str("- ");
            out.push_str(tool.name());
            let summary = brief_summary(tool.description());
            if !summary.is_empty() {
                out.push_str(": ");
                out.push_str(&summary);
            }
            out.push('\n');
        }
        if deferred.len() > CATALOG_INLINE_CAP {
            out.push_str(&format!(
                "... and {} more deferred tools; search by keyword to discover them.\n",
                deferred.len() - CATALOG_INLINE_CAP
            ));
        }
        out
    }
}

#[async_trait]
impl Tool for ToolSearch {
    fn name(&self) -> &'static str {
        "ToolSearch"
    }

    fn description(&self) -> &'static str {
        "Load full JSON schemas for deferred tools by exact name (`select:Name1,Name2`) or keyword search."
    }

    fn properties(&self) -> Value {
        json!({
            "query": {
                "type": "string",
                "description": "Either `select:Name1,Name2` to load specific tools by name, or keywords to search available deferred tools.",
            },
            "max_results": {
                "type": "integer",
                "minimum": 1,
                "maximum": MAX_RESULTS_CAP,
                "description": "Maximum number of matching tools to return (default 5).",
            },
        })
    }

    fn required(&self) -> &'static [&'static str] {
        &["query"]
    }

    fn narration(&self) -> Narration {
        Narration::Interface
    }

    fn intents(&self) -> &'static [Intent] {
        &[Intent::Plan, Intent::Agent]
    }

    fn profiles(&self) -> &'static [Profile] {
        Profile::ALL
    }

    fn deferred(&self) -> bool {
        false
    }

    fn concurrent(&self) -> bool {
        true
    }

    fn target(&self, input: &Value) -> Option<String> {
        input["query"].as_str().map(str::to_owned)
    }

    async fn run(&self, ctx: &ToolCtx, input: Value) -> Result<ToolOutput, ToolError> {
        let query = input["query"]
            .as_str()
            .map(str::trim)
            .filter(|q| !q.is_empty())
            .ok_or_else(|| ToolError::failed("query is required"))?;
        let max_results = input["max_results"]
            .as_u64()
            .map(|n| (n as usize).clamp(1, MAX_RESULTS_CAP))
            .unwrap_or(DEFAULT_MAX_RESULTS);

        let Some(catalog) = &ctx.tool_search else {
            return Ok(ToolOutput::new(
                "All available tools are already loaded in this session.\n".into(),
            ));
        };

        let deferred = catalog
            .registry
            .deferred_tools(catalog.intent, catalog.profile);
        if deferred.is_empty() {
            return Ok(ToolOutput::new(
                "No deferred tools are available in the current mode; all available tools are already loaded.\n".into(),
            ));
        }

        if let Some(raw_names) = strip_select_prefix(query) {
            return Ok(run_select(catalog, &deferred, raw_names));
        }

        let matched = search_deferred(&deferred, query, max_results);
        if matched.is_empty() {
            let names: Vec<&str> = deferred.iter().map(|t| t.name()).collect();
            return Ok(ToolOutput::new(format!(
                "No deferred tools matched \"{query}\". Available deferred tools: {}\n",
                names.join(", ")
            ))
            .items(0));
        }

        let names: Vec<&str> = matched.iter().map(|t| t.name()).collect();
        catalog.activate(&names);
        let text = format_loaded(&matched, &[]);
        Ok(ToolOutput::new(text).items(matched.len() as u32))
    }
}

fn strip_select_prefix(query: &str) -> Option<&str> {
    let prefix = "select:";
    if query.len() >= prefix.len() && query[..prefix.len()].eq_ignore_ascii_case(prefix) {
        Some(&query[prefix.len()..])
    } else {
        None
    }
}

fn run_select(
    catalog: &ToolSearchCatalog,
    deferred: &[Arc<dyn Tool>],
    raw_names: &str,
) -> ToolOutput {
    let requested: Vec<&str> = raw_names
        .split([',', '\n'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();

    if requested.is_empty() {
        return ToolOutput::new(
            "Provide one or more tool names after `select:`, e.g. `select:WebFetch,Delete`.\n"
                .into(),
        )
        .items(0);
    }

    let mut matched: Vec<Arc<dyn Tool>> = Vec::new();
    let mut notes: Vec<String> = Vec::new();

    for wanted in requested {
        if let Some(tool) = deferred
            .iter()
            .find(|t| t.name() == wanted)
            .or_else(|| deferred.iter().find(|t| t.name().eq_ignore_ascii_case(wanted)))
        {
            if !matched.iter().any(|m| m.name() == tool.name()) {
                matched.push(tool.clone());
            }
            continue;
        }
        if let Some(core) = catalog
            .registry
            .get(wanted, catalog.intent, catalog.profile)
            .filter(|t| !t.deferred() && t.name() != "ToolSearch")
        {
            notes.push(format!("`{}` is a core tool and is already loaded.", core.name()));
            continue;
        }
        notes.push(format!(
            "`{wanted}` is not an available deferred tool in the current mode."
        ));
    }

    let activate_names: Vec<&str> = matched.iter().map(|t| t.name()).collect();
    catalog.activate(&activate_names);

    if matched.is_empty() {
        let available: Vec<&str> = deferred.iter().map(|t| t.name()).collect();
        notes.push(format!("Available deferred tools: {}", available.join(", ")));
        return ToolOutput::new(format!("{}\n", notes.join("\n"))).items(0);
    }

    let text = format_loaded(&matched, &notes);
    ToolOutput::new(text).items(matched.len() as u32)
}

fn search_deferred(deferred: &[Arc<dyn Tool>], query: &str, max_results: usize) -> Vec<Arc<dyn Tool>> {
    let mut required = Vec::new();
    let mut optional = Vec::new();
    for raw in query.split_whitespace() {
        if let Some(rest) = raw.strip_prefix('+') {
            let token = rest.trim().to_ascii_lowercase();
            if !token.is_empty() {
                required.push(token);
            }
        } else {
            let token = raw.trim().to_ascii_lowercase();
            if !token.is_empty() {
                optional.push(token);
            }
        }
    }

    if required.is_empty() && optional.is_empty() {
        return Vec::new();
    }

    let query_lower = query.trim().to_ascii_lowercase();
    let mut scored: Vec<(u32, Arc<dyn Tool>)> = Vec::new();

    for tool in deferred {
        let name_lower = tool.name().to_ascii_lowercase();
        let desc_lower = tool.description().to_ascii_lowercase();
        let segments = split_identifier_segments(tool.name());

        if !required
            .iter()
            .all(|tok| name_lower.contains(tok) || desc_lower.contains(tok))
        {
            continue;
        }

        let mut score = 0u32;
        if name_lower == query_lower {
            score += 200;
        } else if name_lower.contains(&query_lower) {
            score += 80;
        }

        for tok in required.iter().chain(optional.iter()) {
            if name_lower == *tok {
                score += 100;
            } else if segments.iter().any(|seg| seg == tok) {
                score += 45;
            } else if name_lower.contains(tok) {
                score += 30;
            }
            if desc_lower.contains(tok) {
                score += 12;
            }
        }

        if score > 0 {
            scored.push((score, tool.clone()));
        }
    }

    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.name().cmp(b.1.name())));
    scored
        .into_iter()
        .take(max_results)
        .map(|(_, tool)| tool)
        .collect()
}

/// Splits CamelCase and `snake_case` / `mcp__server__tool` names into lowercase
/// searchable segments so queries like `bash kill` or `web fetch` match cleanly.
fn split_identifier_segments(name: &str) -> Vec<String> {
    let mut segments = Vec::new();
    let mut current = String::new();
    let mut prev_lower = false;

    for ch in name.chars() {
        if !ch.is_alphanumeric() {
            if !current.is_empty() {
                segments.push(std::mem::take(&mut current));
            }
            prev_lower = false;
            continue;
        }
        if ch.is_uppercase() && prev_lower && !current.is_empty() {
            segments.push(std::mem::take(&mut current));
        }
        current.push(ch.to_ascii_lowercase());
        prev_lower = ch.is_lowercase() || ch.is_ascii_digit();
    }
    if !current.is_empty() {
        segments.push(current);
    }
    segments
}

fn format_loaded(tools: &[Arc<dyn Tool>], notes: &[String]) -> String {
    let mut out = String::new();
    let names: Vec<&str> = tools.iter().map(|t| t.name()).collect();
    out.push_str(&format!(
        "Loaded {} tool schema(s): {}. You can call them now.\n",
        tools.len(),
        names.join(", ")
    ));
    for note in notes {
        out.push_str("Note: ");
        out.push_str(note);
        out.push('\n');
    }
    for tool in tools {
        let schema = ToolRegistry::schema_of(tool.as_ref());
        out.push_str("\n### ");
        out.push_str(&schema.name);
        out.push('\n');
        out.push_str(&schema.description);
        out.push_str("\nParameters: ");
        out.push_str(&schema.input_schema.to_string());
        out.push('\n');
    }
    out
}

fn brief_summary(description: &str) -> String {
    let first_line = description
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("");
    let sentence = first_line
        .split(". ")
        .next()
        .unwrap_or(first_line)
        .trim_end_matches('.');
    if sentence.chars().count() <= SUMMARY_MAX_CHARS {
        sentence.to_string()
    } else {
        let cut: String = sentence.chars().take(SUMMARY_MAX_CHARS - 1).collect();
        format!("{}…", cut.trim_end())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::TempDir;
    use crate::tool::tests_support::ctx_for;

    fn ctx_with_catalog(
        dir: &TempDir,
        intent: Intent,
        profile: Profile,
    ) -> (ToolCtx, Arc<Mutex<Vec<String>>>) {
        let (mut ctx, _ws) = ctx_for(dir);
        let loaded = Arc::new(Mutex::new(Vec::new()));
        ctx.tool_search = Some(ToolSearchCatalog::new(
            Arc::new(ToolRegistry::standard()),
            intent,
            profile,
            loaded.clone(),
        ));
        (ctx, loaded)
    }

    #[tokio::test]
    async fn select_loads_exact_deferred_tools_and_returns_schemas() {
        let dir = TempDir::new();
        let (ctx, loaded) = ctx_with_catalog(&dir, Intent::Agent, Profile::Code);

        let out = ToolSearch
            .run(&ctx, json!({ "query": "select:WebFetch,Delete" }))
            .await
            .unwrap();
        assert_eq!(out.meta.items, Some(2));
        assert!(out.text.contains("### WebFetch"), "{}", out.text);
        assert!(out.text.contains("### Delete"), "{}", out.text);
        assert!(out.text.contains("\"properties\""), "{}", out.text);
        assert_eq!(
            *loaded.lock().unwrap(),
            vec!["WebFetch".to_string(), "Delete".to_string()]
        );
    }

    #[tokio::test]
    async fn keyword_search_matches_camel_case_and_required_terms() {
        let dir = TempDir::new();
        let (ctx, loaded) = ctx_with_catalog(&dir, Intent::Agent, Profile::Code);

        let out = ToolSearch
            .run(&ctx, json!({ "query": "+bash kill" }))
            .await
            .unwrap();
        assert!(out.text.contains("### BashKill"), "{}", out.text);
        assert!(loaded.lock().unwrap().contains(&"BashKill".to_string()));
    }

    #[tokio::test]
    async fn plan_mode_never_discovers_writing_tools() {
        let dir = TempDir::new();
        let (ctx, loaded) = ctx_with_catalog(&dir, Intent::Plan, Profile::Code);

        let out = ToolSearch
            .run(&ctx, json!({ "query": "select:Delete,DeleteDir,Move" }))
            .await
            .unwrap();
        assert_eq!(out.meta.items, Some(0));
        assert!(loaded.lock().unwrap().is_empty());
        assert!(!out.text.contains("### Delete"), "{}", out.text);
    }

    #[tokio::test]
    async fn chat_profile_never_discovers_code_only_tools() {
        let dir = TempDir::new();
        let (ctx, loaded) = ctx_with_catalog(&dir, Intent::Agent, Profile::Chat);

        let out = ToolSearch
            .run(&ctx, json!({ "query": "select:NotebookEdit" }))
            .await
            .unwrap();
        assert_eq!(out.meta.items, Some(0));
        assert!(loaded.lock().unwrap().is_empty());
    }

    #[test]
    fn identifier_splitting_handles_camel_case_and_mcp_names() {
        assert_eq!(
            split_identifier_segments("BashWait"),
            vec!["bash".to_string(), "wait".to_string()]
        );
        assert_eq!(
            split_identifier_segments("mcp__browser__take_screenshot"),
            vec![
                "mcp".to_string(),
                "browser".to_string(),
                "take".to_string(),
                "screenshot".to_string(),
            ]
        );
    }
}
