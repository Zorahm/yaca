//! Deterministic Log Watchdog and normalized error signature builder for
//! the verification loop breaker.

use std::sync::OnceLock;

use regex::Regex;

const MAX_WATCHDOG_ERRORS: usize = 50;

/// Monitors scrubbed `stdout` and `stderr` lines against fatal patterns from
/// `[logs].fail_on_patterns`.
pub struct LogWatchdog {
    enabled: bool,
    patterns: Vec<(String, Regex)>,
    errors: Vec<String>,
}

impl LogWatchdog {
    pub fn new(enabled: bool, raw_patterns: &[String]) -> Self {
        let patterns = if enabled {
            raw_patterns
                .iter()
                .filter_map(|p| {
                    let trimmed = p.trim();
                    if trimmed.is_empty() {
                        return None;
                    }
                    let re = Regex::new(&format!("(?i){trimmed}"))
                        .or_else(|_| Regex::new(&format!("(?i){}", regex::escape(trimmed))))
                        .ok()?;
                    Some((trimmed.to_string(), re))
                })
                .collect()
        } else {
            Vec::new()
        };
        LogWatchdog {
            enabled,
            patterns,
            errors: Vec::new(),
        }
    }

    /// Checks a scrubbed log line. Returns `true` if a fatal/error pattern matched.
    pub fn observe_line(&mut self, stream: &str, scrubbed_line: &str) -> bool {
        if !self.enabled || scrubbed_line.trim().is_empty() {
            return false;
        }
        // Never treat Yaca's own egress-block notice as an app crash.
        if scrubbed_line.contains("[BLOCKED EGRESS:") {
            return false;
        }
        let matched = self
            .patterns
            .iter()
            .any(|(_, re)| re.is_match(scrubbed_line));
        if matched {
            let entry = format!("[{stream}] {}", truncate_chars(scrubbed_line.trim(), 300));
            if self.errors.len() < MAX_WATCHDOG_ERRORS
                && !self.errors.iter().any(|e| e == &entry)
            {
                self.errors.push(entry);
            }
        }
        matched
    }

    pub fn errors(&self) -> &[String] {
        &self.errors
    }

    pub fn clear_round(&mut self) {
        self.errors.clear();
    }
}

/// Computes a deterministic hash of normalized error signatures so two rounds
/// failing with the same root cause (even with different timestamps, ports, or
/// PIDs) trip the `BLOCKED_ENV` loop breaker.
pub fn normalize_error_signature(errors: &[String]) -> Option<String> {
    if errors.is_empty() {
        return None;
    }
    let mut normalized: Vec<String> = errors
        .iter()
        .map(|e| normalize_one(e))
        .filter(|e| !e.is_empty())
        .collect();
    if normalized.is_empty() {
        return None;
    }
    normalized.sort();
    normalized.dedup();
    let joined = normalized.join("\n");
    Some(blake3::hash(joined.as_bytes()).to_hex()[..16].to_string())
}

fn normalize_one(raw: &str) -> String {
    static ISO_TS: OnceLock<Regex> = OnceLock::new();
    static CLOCK_TS: OnceLock<Regex> = OnceLock::new();
    static UUID_RE: OnceLock<Regex> = OnceLock::new();
    static HEX_RE: OnceLock<Regex> = OnceLock::new();
    static LOOPBACK_PORT: OnceLock<Regex> = OnceLock::new();
    static PID_RE: OnceLock<Regex> = OnceLock::new();
    static WS_RE: OnceLock<Regex> = OnceLock::new();

    let s = raw.to_ascii_lowercase();
    let s = ISO_TS
        .get_or_init(|| {
            Regex::new(r"\d{4}-\d{2}-\d{2}[t ]\d{2}:\d{2}:\d{2}(?:\.\d+)?z?").expect("iso")
        })
        .replace_all(&s, "<ts>");
    let s = CLOCK_TS
        .get_or_init(|| Regex::new(r"\b\d{2}:\d{2}:\d{2}(?:\.\d+)?\b").expect("clock"))
        .replace_all(&s, "<ts>");
    let s = UUID_RE
        .get_or_init(|| {
            Regex::new(r"\b[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}\b")
                .expect("uuid")
        })
        .replace_all(&s, "<uuid>");
    let s = HEX_RE
        .get_or_init(|| Regex::new(r"\b0x[0-9a-f]+\b").expect("hex"))
        .replace_all(&s, "<hex>");
    let s = LOOPBACK_PORT
        .get_or_init(|| Regex::new(r"(127\.0\.0\.1|localhost|\[::1\]):\d+").expect("port"))
        .replace_all(&s, "$1:<port>");
    let s = PID_RE
        .get_or_init(|| Regex::new(r"\bpid[=:\s]+\d+\b").expect("pid"))
        .replace_all(&s, "pid=<pid>");
    let s = WS_RE
        .get_or_init(|| Regex::new(r"\s+").expect("ws"))
        .replace_all(&s, " ");
    s.trim().to_string()
}

fn truncate_chars(s: &str, max: usize) -> String {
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

    #[test]
    fn watchdog_catches_configured_patterns_and_ignores_egress_notices() {
        let mut wd = LogWatchdog::new(true, &["FATAL".into(), "panic:".into()]);
        assert!(!wd.observe_line("stdout", "server listening"));
        assert!(!wd.observe_line("stderr", "[BLOCKED EGRESS: example.com] FATAL"));
        assert!(wd.observe_line("stderr", "thread main panic: missing libfoo.so"));
        assert!(wd.observe_line("stdout", "fatal error occurred"));
        assert_eq!(wd.errors().len(), 2);
    }

    #[test]
    fn error_signature_matches_across_timestamps_ports_and_pids() {
        let a = vec![
            "2026-12-25T10:12:33.123Z pid=4412 panic: cannot bind 127.0.0.1:51234 at 0xdeadbeef"
                .into(),
        ];
        let b = vec![
            "2026-12-25T10:15:01.999Z pid=8821 panic: cannot bind 127.0.0.1:59876 at 0x1234abcd"
                .into(),
        ];
        let c = vec!["different error entirely".into()];
        assert_eq!(
            normalize_error_signature(&a),
            normalize_error_signature(&b)
        );
        assert_ne!(
            normalize_error_signature(&a),
            normalize_error_signature(&c)
        );
        assert_eq!(normalize_error_signature(&[]), None);
    }
}
