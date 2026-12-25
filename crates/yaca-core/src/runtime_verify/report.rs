//! Report builder and PR-ready Markdown summary formatter for Yaca Verify.

use super::types::{VerifyArtifact, VerifyCheckItem, VerifyReport, VerifyStatus};

#[allow(clippy::too_many_arguments)]
pub fn build_report(
    session_id: String,
    status: VerifyStatus,
    rounds_used: u8,
    duration_ms: u64,
    checks: Vec<VerifyCheckItem>,
    watchdog_errors: Vec<String>,
    egress_blocked: Vec<String>,
    artifacts: Vec<VerifyArtifact>,
) -> VerifyReport {
    let pr_markdown_summary = render_pr_markdown(
        status,
        rounds_used,
        duration_ms,
        &checks,
        &watchdog_errors,
        &egress_blocked,
        &artifacts,
    );
    VerifyReport {
        session_id,
        status,
        rounds_used,
        duration_ms,
        checks,
        watchdog_errors,
        egress_blocked,
        artifacts,
        pr_markdown_summary,
    }
}

pub fn render_pr_markdown(
    status: VerifyStatus,
    rounds_used: u8,
    duration_ms: u64,
    checks: &[VerifyCheckItem],
    watchdog_errors: &[String],
    egress_blocked: &[String],
    artifacts: &[VerifyArtifact],
) -> String {
    let secs = (duration_ms as f64) / 1000.0;
    let passed = checks.iter().filter(|c| c.passed).count();
    let total = checks.len();

    let mut md = format!(
        "## Yaca Verify — **{status}**\n\n\
         - **Rounds:** {rounds_used}\n\
         - **Duration:** {secs:.1}s\n\
         - **Checks:** {passed}/{total} passed\n"
    );

    if !checks.is_empty() {
        md.push_str("\n### Checks\n");
        for c in checks {
            let mark = if c.passed { "x" } else { " " };
            match &c.detail {
                Some(detail) if !detail.is_empty() => {
                    md.push_str(&format!("- [{mark}] **{}** (`{}`) — {detail}\n", c.name, c.category));
                }
                _ => {
                    md.push_str(&format!("- [{mark}] **{}** (`{}`)\n", c.name, c.category));
                }
            }
        }
    }

    if !watchdog_errors.is_empty() {
        md.push_str("\n### Log Watchdog Errors\n");
        for err in watchdog_errors.iter().take(20) {
            md.push_str(&format!("- `{}`\n", err.replace('`', "'")));
        }
    }

    if !egress_blocked.is_empty() {
        md.push_str("\n### Blocked Egress\n");
        for host in egress_blocked {
            md.push_str(&format!("- `{host}`\n"));
        }
    }

    if !artifacts.is_empty() {
        md.push_str("\n### Artifacts\n");
        for art in artifacts {
            let diff = art
                .diff_percent
                .map(|p| format!(" ({p:.2}% diff)"))
                .unwrap_or_default();
            md.push_str(&format!("- **{}** — `{}`{diff}\n", art.label, art.path));
        }
    }

    md
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime_verify::types::VerifyArtifactKind;

    #[test]
    fn renders_clean_pr_markdown_summary() {
        let report = build_report(
            "ver-1".into(),
            VerifyStatus::Passed,
            2,
            12_340,
            vec![
                VerifyCheckItem {
                    name: "broken_images".into(),
                    category: "ui".into(),
                    passed: true,
                    detail: None,
                },
                VerifyCheckItem {
                    name: "GET /health".into(),
                    category: "http".into(),
                    passed: true,
                    detail: Some("200 OK".into()),
                },
            ],
            Vec::new(),
            vec!["api.stripe.com".into()],
            vec![VerifyArtifact {
                id: "a1".into(),
                kind: VerifyArtifactKind::ContactSheet,
                label: "Contact sheet".into(),
                path: ".yaca/verify-artifacts/ver-1/sheet.png".into(),
                route: Some("/".into()),
                diff_percent: None,
            }],
        );
        let md = &report.pr_markdown_summary;
        assert!(md.contains("**PASSED**"), "{md}");
        assert!(md.contains("2/2 passed"), "{md}");
        assert!(md.contains("12.3s"), "{md}");
        assert!(md.contains("api.stripe.com"), "{md}");
        assert!(md.contains("sheet.png"), "{md}");
    }
}
