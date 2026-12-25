//! Accessibility tree parsing into compact `[eN]` element refs and DOM delta
//! diffing for post-action telemetry.

use serde_json::Value;

/// Roles exposed in the compact A11y snapshot with ephemeral `[eN]` IDs.
const INTERACTIVE_ROLES: &[&str] = &[
    "button",
    "link",
    "textbox",
    "searchbox",
    "combobox",
    "checkbox",
    "radio",
    "switch",
    "tab",
    "menuitem",
    "option",
    "slider",
    "spinbutton",
    "listbox",
];

const SEMANTIC_ROLES: &[&str] = &[
    "heading",
    "alert",
    "status",
    "dialog",
    "img",
    "navigation",
    "main",
    "banner",
    "contentinfo",
];

#[derive(Debug, Clone, PartialEq)]
pub struct ElementRef {
    pub ref_id: String,
    pub backend_dom_node_id: Option<i64>,
    pub role: String,
    pub name: String,
    pub value: Option<String>,
    pub disabled: bool,
    pub interactive: bool,
    /// Bounding box `[x, y, width, height]` in CSS viewport pixels.
    pub bbox: Option<[f64; 4]>,
}

impl ElementRef {
    pub fn center(&self) -> Option<(f64, f64)> {
        let [x, y, w, h] = self.bbox?;
        if w <= 0.0 || h <= 0.0 {
            return None;
        }
        Some((x + w / 2.0, y + h / 2.0))
    }

    pub fn label(&self) -> String {
        if self.name.is_empty() {
            self.role.clone()
        } else {
            format!("{} \"{}\"", self.role, truncate(&self.name, 48))
        }
    }
}

/// Converts CDP `Accessibility.getFullAXTree` JSON into indexed [`ElementRef`]s.
pub fn parse_ax_tree(tree_result: &Value, max_items: usize) -> Vec<ElementRef> {
    let Some(nodes) = tree_result.get("nodes").and_then(|v| v.as_array()) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut next_idx = 1usize;

    for node in nodes {
        if node
            .get("ignored")
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
        {
            continue;
        }
        let role = ax_str(node.get("role")).to_ascii_lowercase();
        if role.is_empty() || role == "none" || role == "generic" || role == "rootwebarea" {
            continue;
        }
        let interactive = INTERACTIVE_ROLES.contains(&role.as_str());
        let semantic = SEMANTIC_ROLES.contains(&role.as_str());
        if !interactive && !semantic {
            continue;
        }
        let name = ax_str(node.get("name")).trim().to_string();
        if name.is_empty() && !interactive && role != "img" && role != "alert" {
            continue;
        }
        let value = {
            let v = ax_str(node.get("value"));
            (!v.is_empty()).then_some(v)
        };
        let disabled = node
            .get("properties")
            .and_then(|p| p.as_array())
            .is_some_and(|props| {
                props.iter().any(|prop| {
                    prop.get("name").and_then(|n| n.as_str()) == Some("disabled")
                        && prop
                            .pointer("/value/value")
                            .and_then(|v| v.as_bool())
                            .unwrap_or(false)
                })
            });
        let backend_dom_node_id = node.get("backendDOMNodeId").and_then(|v| v.as_i64());

        out.push(ElementRef {
            ref_id: format!("e{next_idx}"),
            backend_dom_node_id,
            role,
            name,
            value,
            disabled,
            interactive,
            bbox: None,
        });
        next_idx += 1;
        if out.len() >= max_items {
            break;
        }
    }
    out
}

/// Converts a CDP `DOM.getBoxModel` quad (`content` or `border`) into `[x, y, w, h]`.
pub fn bbox_from_box_model(result: &Value) -> Option<[f64; 4]> {
    let quad = result
        .pointer("/model/border")
        .or_else(|| result.pointer("/model/content"))
        .and_then(|v| v.as_array())?;
    if quad.len() < 8 {
        return None;
    }
    let xs = [
        quad[0].as_f64()?,
        quad[2].as_f64()?,
        quad[4].as_f64()?,
        quad[6].as_f64()?,
    ];
    let ys = [
        quad[1].as_f64()?,
        quad[3].as_f64()?,
        quad[5].as_f64()?,
        quad[7].as_f64()?,
    ];
    let min_x = xs.into_iter().fold(f64::INFINITY, f64::min);
    let max_x = xs.into_iter().fold(f64::NEG_INFINITY, f64::max);
    let min_y = ys.into_iter().fold(f64::INFINITY, f64::min);
    let max_y = ys.into_iter().fold(f64::NEG_INFINITY, f64::max);
    let w = (max_x - min_x).max(0.0);
    let h = (max_y - min_y).max(0.0);
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    Some([min_x, min_y, w, h])
}

/// Formats element refs into a compact LLM-friendly accessibility snapshot.
pub fn format_snapshot(url: &str, title: &str, refs: &[ElementRef]) -> String {
    let mut s = format!("URL: {url}\n");
    if !title.is_empty() {
        s.push_str(&format!("Title: {title}\n"));
    }
    if refs.is_empty() {
        s.push_str("(no interactive or semantic elements found)\n");
        return s;
    }
    for el in refs {
        let state = if el.disabled { " (disabled)" } else { "" };
        let val = el
            .value
            .as_deref()
            .map(|v| format!(" value=\"{}\"", truncate(v, 32)))
            .unwrap_or_default();
        let coords = el
            .bbox
            .map(|[x, y, w, h]| format!(" @ {:.0},{:.0} {:.0}x{:.0}", x, y, w, h))
            .unwrap_or_default();
        if el.name.is_empty() {
            s.push_str(&format!("[{}] {}{state}{val}{coords}\n", el.ref_id, el.role));
        } else {
            s.push_str(&format!(
                "[{}] {} \"{}\"{state}{val}{coords}\n",
                el.ref_id,
                el.role,
                truncate(&el.name, 64)
            ));
        }
    }
    s
}

/// Produces a concise DOM delta summary comparing pre- and post-action refs.
pub fn dom_delta(before: &[ElementRef], after: &[ElementRef]) -> String {
    let sig = |e: &ElementRef| format!("{}:{}", e.role, e.name);
    let before_set: std::collections::HashSet<String> = before.iter().map(sig).collect();
    let after_set: std::collections::HashSet<String> = after.iter().map(sig).collect();

    let mut notes = Vec::new();
    for el in after {
        if !before_set.contains(&sig(el))
            && (el.role == "alert" || el.role == "status" || el.role == "dialog" || el.role == "heading" || el.interactive)
        {
            notes.push(format!("+{}", el.label()));
            if notes.len() >= 4 {
                break;
            }
        }
    }
    for el in before {
        if !after_set.contains(&sig(el))
            && (el.role == "alert" || el.role == "dialog" || el.interactive)
        {
            notes.push(format!("-{}", el.label()));
            if notes.len() >= 6 {
                break;
            }
        }
    }
    if notes.is_empty() {
        "no significant DOM change".into()
    } else {
        notes.join(", ")
    }
}

fn ax_str(val: Option<&Value>) -> String {
    val.and_then(|v| v.get("value"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string()
}

fn truncate(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_ax_tree_assigns_refs_and_computes_delta() {
        let before_tree = json!({
            "nodes": [
                { "ignored": true, "role": { "value": "button" }, "name": { "value": "Hidden" } },
                { "role": { "value": "generic" }, "name": { "value": "wrapper" } },
                {
                    "backendDOMNodeId": 42,
                    "role": { "value": "button" },
                    "name": { "value": "Save" },
                    "properties": []
                }
            ]
        });
        let after_tree = json!({
            "nodes": [
                { "backendDOMNodeId": 42, "role": { "value": "button" }, "name": { "value": "Save" } },
                { "role": { "value": "alert" }, "name": { "value": "Invalid phone format" } }
            ]
        });

        let before = parse_ax_tree(&before_tree, 100);
        let after = parse_ax_tree(&after_tree, 100);
        assert_eq!(before.len(), 1);
        assert_eq!(before[0].ref_id, "e1");
        assert_eq!(before[0].backend_dom_node_id, Some(42));
        assert!(before[0].interactive);

        let delta = dom_delta(&before, &after);
        assert!(delta.contains("+alert \"Invalid phone format\""), "{delta}");

        let formatted = format_snapshot("http://127.0.0.1:3000/settings", "Settings", &before);
        assert!(formatted.contains("[e1] button \"Save\""), "{formatted}");
    }

    #[test]
    fn extracts_bbox_from_quad() {
        let box_model = json!({
            "model": {
                "border": [10.0, 20.0, 110.0, 20.0, 110.0, 60.0, 10.0, 60.0]
            }
        });
        assert_eq!(bbox_from_box_model(&box_model), Some([10.0, 20.0, 100.0, 40.0]));
    }
}
