//! Deterministic zero-LLM UI invariant checks and animation freezing scripts.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::runtime_verify::types::VerifyCheckItem;

/// JavaScript snippet injected on checkpoints to detect broken images,
/// horizontal overflow, and zero-sized interactive elements.
pub const AUDIT_JS: &str = r#"(function() {
  const brokenImages = [];
  for (const img of document.querySelectorAll('img')) {
    if (img.complete && img.naturalWidth === 0) {
      brokenImages.push(img.getAttribute('src') || img.alt || '<img without src>');
    }
  }
  const scrollW = document.documentElement.scrollWidth;
  const innerW = window.innerWidth;
  const overflowPx = Math.max(0, Math.round(scrollW - innerW));
  const zeroSizeInteractive = [];
  const selectors = 'a[href], button, input:not([type="hidden"]), select, textarea, [role="button"]';
  for (const el of document.querySelectorAll(selectors)) {
    const style = window.getComputedStyle(el);
    if (style.display === 'none' || style.visibility === 'hidden' || Number(style.opacity) === 0) continue;
    const rect = el.getBoundingClientRect();
    if (rect.width === 0 || rect.height === 0) {
      const label = (el.textContent || el.getAttribute('aria-label') || el.tagName).trim().slice(0, 40);
      zeroSizeInteractive.push(label);
    }
  }
  return {
    brokenImages: brokenImages.slice(0, 20),
    overflowPx,
    zeroSizeInteractive: zeroSizeInteractive.slice(0, 20),
    url: location.href,
    title: document.title || ''
  };
})()"#;

/// JavaScript snippet that disables CSS transitions/animations for crisp
/// deterministic screenshots and pixel diffs.
pub const FREEZE_ANIMATIONS_JS: &str = r#"(function() {
  const id = '__yaca_verify_freeze_css';
  if (document.getElementById(id)) return true;
  const style = document.createElement('style');
  style.id = id;
  style.textContent = '*, *::before, *::after { transition: none !important; animation: none !important; caret-color: transparent !important; scroll-behavior: auto !important; }';
  (document.head || document.documentElement).appendChild(style);
  return true;
})()"#;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DomAuditResult {
    pub broken_images: Vec<String>,
    pub overflow_px: u32,
    pub zero_size_interactive: Vec<String>,
    pub url: String,
    pub title: String,
}

impl DomAuditResult {
    pub fn from_cdp(value: &Value) -> Self {
        serde_json::from_value(value.clone()).unwrap_or_default()
    }
}

/// Evaluates DOM + CDP telemetry against the project's `[ui].fail_on` rules.
pub fn evaluate_checks(
    dom: &DomAuditResult,
    console_errors: usize,
    network_5xx: usize,
    fail_on: &[String],
) -> (Vec<VerifyCheckItem>, Vec<String>) {
    let mut checks = Vec::new();
    let mut failures = Vec::new();
    let enforces = |key: &str| fail_on.iter().any(|k| k == key);

    let broken_ok = dom.broken_images.is_empty();
    let broken_detail = (!broken_ok).then(|| format!("broken: {}", dom.broken_images.join(", ")));
    checks.push(VerifyCheckItem {
        name: "broken_images".into(),
        category: "ui".into(),
        passed: broken_ok,
        detail: broken_detail.clone(),
    });
    if !broken_ok && enforces("broken_images") {
        failures.push(format!("UI broken_images: {}", dom.broken_images.join(", ")));
    }

    let overflow_ok = dom.overflow_px == 0;
    let overflow_detail = (!overflow_ok).then(|| format!("horizontal overflow by {}px", dom.overflow_px));
    checks.push(VerifyCheckItem {
        name: "horizontal_overflow".into(),
        category: "ui".into(),
        passed: overflow_ok,
        detail: overflow_detail,
    });
    if !overflow_ok && enforces("horizontal_overflow") {
        failures.push(format!("UI horizontal_overflow: {}px", dom.overflow_px));
    }

    let console_ok = console_errors == 0;
    checks.push(VerifyCheckItem {
        name: "console_error".into(),
        category: "ui".into(),
        passed: console_ok,
        detail: (!console_ok).then(|| format!("{console_errors} console error(s)")),
    });
    if !console_ok && enforces("console_error") {
        failures.push(format!("UI console_error: {console_errors} error(s)"));
    }

    let net_ok = network_5xx == 0;
    checks.push(VerifyCheckItem {
        name: "network_5xx".into(),
        category: "network".into(),
        passed: net_ok,
        detail: (!net_ok).then(|| format!("{network_5xx} failed/5xx response(s)")),
    });
    if !net_ok && enforces("network_5xx") {
        failures.push(format!("UI network_5xx: {network_5xx} response(s)"));
    }

    if !dom.zero_size_interactive.is_empty() {
        checks.push(VerifyCheckItem {
            name: "zero_size_interactive".into(),
            category: "ui".into(),
            passed: false,
            detail: Some(dom.zero_size_interactive.join(", ")),
        });
        if enforces("zero_size_interactive") {
            failures.push(format!(
                "UI zero_size_interactive: {}",
                dom.zero_size_interactive.join(", ")
            ));
        }
    }

    (checks, failures)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evaluates_ui_invariants_against_fail_on_rules() {
        let dom = DomAuditResult {
            broken_images: vec!["/missing.png".into()],
            overflow_px: 24,
            zero_size_interactive: Vec::new(),
            url: "http://127.0.0.1:3000/".into(),
            title: "App".into(),
        };
        let fail_on = vec!["broken_images".into(), "console_error".into()];
        let (checks, failures) = evaluate_checks(&dom, 2, 0, &fail_on);
        assert!(checks.iter().any(|c| c.name == "broken_images" && !c.passed));
        assert!(checks.iter().any(|c| c.name == "horizontal_overflow" && !c.passed));
        assert_eq!(failures.len(), 2); // broken_images + console_error (overflow not in fail_on)
    }
}
