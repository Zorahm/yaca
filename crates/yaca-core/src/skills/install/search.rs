//! Searching the public `skills.sh` directory (`npx skills find`).

use serde::Serialize;
use serde_json::Value;
use ts_rs::TS;

use crate::plugin::install::http;

const MAX_RESPONSE_BYTES: usize = 1024 * 1024;
const ENDPOINTS: [&str; 2] = [
    "https://skills.sh/api/search",
    "https://skills.sh/api/v1/skills/search",
];

/// One skill hit returned by `skills.sh`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct RemoteSkillHit {
    pub id: String,
    pub name: String,
    pub source: String,
    pub skill_id: String,
    pub description: Option<String>,
    #[ts(type = "number | null")]
    pub installs: Option<u64>,
    /// Ready-to-install specifier passed straight into the unified installer
    /// (`owner/repo@skill-id` or `owner/repo`).
    pub install_spec: String,
}

/// Queries `skills.sh` for skills matching `query`.
pub fn search_skills_sh(query: &str, limit: usize) -> Result<Vec<RemoteSkillHit>, String> {
    let q = query.trim();
    if q.len() < 2 {
        return Ok(Vec::new());
    }
    let limit = limit.clamp(1, 50);
    let encoded = percent_encode(q);
    let mut last_err = String::new();
    for base in ENDPOINTS {
        let url = format!("{base}?q={encoded}&limit={limit}");
        match http::get_text(&url, MAX_RESPONSE_BYTES) {
            Ok(body) => return parse_response(&body),
            Err(e) => last_err = e,
        }
    }
    Err(format!("skills.sh search failed: {last_err}"))
}

pub(crate) fn parse_response(body: &str) -> Result<Vec<RemoteSkillHit>, String> {
    let doc: Value = serde_json::from_str(body)
        .map_err(|e| format!("skills.sh returned invalid JSON: {e}"))?;
    let list = doc
        .get("skills")
        .or_else(|| doc.get("results"))
        .or_else(|| doc.get("data"))
        .and_then(Value::as_array)
        .ok_or_else(|| "skills.sh response had no skills list".to_string())?;
    let mut out = Vec::new();
    for item in list {
        let Some(obj) = item.as_object() else {
            continue;
        };
        let text = |key: &str| {
            obj.get(key)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        };
        let source = text("source").or_else(|| text("topSource"));
        let skill_id = text("skillId").or_else(|| text("name"));
        let (Some(source), Some(skill_id)) = (source, skill_id) else {
            continue;
        };
        let name = text("name").unwrap_or_else(|| skill_id.clone());
        let id = text("id").unwrap_or_else(|| format!("{source}/{skill_id}"));
        let description = text("description");
        let installs = obj.get("installs").and_then(Value::as_u64);
        let install_spec = format!("{source}@{skill_id}");
        out.push(RemoteSkillHit {
            id,
            name,
            source,
            skill_id,
            description,
            installs,
            install_spec,
        });
    }
    Ok(out)
}

fn percent_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len() * 2);
    for b in input.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_skills_sh_payload_with_source_or_top_source() {
        let body = r#"{
            "query": "design",
            "skills": [
                { "id": "Leonxlnx/taste-skill/design-taste-frontend", "source": "Leonxlnx/taste-skill", "skillId": "design-taste-frontend", "name": "design-taste-frontend", "installs": 12345 },
                { "topSource": "vercel-labs/agent-skills", "name": "web-design-guidelines", "description": "Web design rules", "installs": 999 }
            ]
        }"#;
        let hits = parse_response(body).unwrap();
        assert_eq!(hits.len(), 2);
        assert_eq!(
            hits[0].install_spec,
            "Leonxlnx/taste-skill@design-taste-frontend"
        );
        assert_eq!(hits[0].installs, Some(12345));
        assert_eq!(
            hits[1].install_spec,
            "vercel-labs/agent-skills@web-design-guidelines"
        );
        assert_eq!(hits[1].description.as_deref(), Some("Web design rules"));
    }
}
