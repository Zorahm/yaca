//! Host-only credential broker, short-lived token issuer, and Named Pipe server.

pub mod pipe_proto;
pub mod pipe_server;
pub mod store;

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use uuid::Uuid;

/// Hard maximum lifetime for any Git token handed to `yaca-cred-helper.exe` (§6.2).
pub const MAX_GIT_TOKEN_TTL: Duration = Duration::from_secs(300);

struct RegistryPlaceholder {
    session_id: String,
    registry_kind: String,
}

struct IssuedGitToken {
    session_id: String,
    token_id: String,
    expires_at: Instant,
    used: bool,
}

/// Manages session placeholder tokens (for `/npm/`, `/pypi/`, `/crates/`) and
/// one-shot short-lived Git tokens (TTL <= 5 minutes).
pub struct TokenBroker {
    placeholders: Mutex<HashMap<String, RegistryPlaceholder>>,
    git_tokens: Mutex<HashMap<String, IssuedGitToken>>,
    #[cfg(test)]
    test_registry_secrets: Mutex<HashMap<String, String>>,
    #[cfg(test)]
    test_git_secrets: Mutex<HashMap<String, String>>,
}

impl Default for TokenBroker {
    fn default() -> Self {
        Self::new()
    }
}

impl TokenBroker {
    pub fn new() -> Self {
        TokenBroker {
            placeholders: Mutex::new(HashMap::new()),
            git_tokens: Mutex::new(HashMap::new()),
            #[cfg(test)]
            test_registry_secrets: Mutex::new(HashMap::new()),
            #[cfg(test)]
            test_git_secrets: Mutex::new(HashMap::new()),
        }
    }

    #[cfg(test)]
    pub fn set_test_registry_secret(&self, kind: &str, secret: &str) {
        self.test_registry_secrets
            .lock()
            .unwrap()
            .insert(kind.to_string(), secret.to_string());
    }

    #[cfg(test)]
    pub fn set_test_git_secret(&self, host: &str, secret: &str) {
        self.test_git_secrets
            .lock()
            .unwrap()
            .insert(host.to_ascii_lowercase(), secret.to_string());
    }

    /// Generates an opaque `yaca_sess_<random>` placeholder for a registry gateway.
    pub fn issue_registry_placeholder(&self, session_id: &str, registry_kind: &str) -> String {
        let mut bytes = [0u8; 16];
        let _ = getrandom::fill(&mut bytes);
        let mut hex = String::with_capacity(32);
        for b in bytes {
            use std::fmt::Write;
            let _ = write!(&mut hex, "{b:02x}");
        }
        let token = format!("yaca_sess_{hex}");
        self.placeholders
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(
                token.clone(),
                RegistryPlaceholder {
                    session_id: session_id.to_string(),
                    registry_kind: registry_kind.to_string(),
                },
            );
        token
    }

    /// Swaps a valid `yaca_sess_<random>` placeholder for the real host secret.
    pub fn resolve_registry_placeholder(
        &self,
        placeholder: &str,
        expected_kind: Option<&str>,
    ) -> Option<String> {
        let kind = {
            let guard = self
                .placeholders
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let entry = guard.get(placeholder)?;
            if let Some(want) = expected_kind {
                if entry.registry_kind != want {
                    return None;
                }
            }
            entry.registry_kind.clone()
        };

        #[cfg(test)]
        if let Some(secret) = self.test_registry_secrets.lock().unwrap().get(&kind).cloned() {
            return Some(secret);
        }
        store::read_sandbox_secret(&kind)
    }

    /// Fetches a Git secret from host storage and registers a one-shot token ID
    /// with a TTL capped strictly at [`MAX_GIT_TOKEN_TTL`] (5 min).
    pub fn issue_git_token(
        &self,
        session_id: &str,
        host: &str,
        requested_ttl: Duration,
    ) -> Option<(String, String, u64)> {
        let ttl = requested_ttl.min(MAX_GIT_TOKEN_TTL);
        let secret = {
            #[cfg(test)]
            {
                self.test_git_secrets
                    .lock()
                    .unwrap()
                    .get(&host.to_ascii_lowercase())
                    .cloned()
                    .or_else(|| store::read_git_secret(host))
            }
            #[cfg(not(test))]
            {
                store::read_git_secret(host)
            }
        }?;
        let token_id = format!("tok_{}", Uuid::new_v4().simple());
        self.git_tokens
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(
                token_id.clone(),
                IssuedGitToken {
                    session_id: session_id.to_string(),
                    token_id: token_id.clone(),
                    expires_at: Instant::now() + ttl,
                    used: false,
                },
            );
        Some((token_id, secret, ttl.as_secs()))
    }

    /// Consumes a one-shot Git token ID; returns `false` if expired, already used,
    /// or invalidated.
    pub fn consume_git_token(&self, token_id: &str) -> bool {
        let mut guard = self
            .git_tokens
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(entry) = guard.get_mut(token_id) else {
            return false;
        };
        if entry.used || Instant::now() >= entry.expires_at {
            return false;
        }
        let _ = &entry.token_id;
        entry.used = true;
        true
    }

    /// Immediately invalidates every placeholder and Git token issued for `session_id`.
    pub fn invalidate_session(&self, session_id: &str) {
        self.placeholders
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .retain(|_, v| v.session_id != session_id);
        self.git_tokens
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .retain(|_, v| v.session_id != session_id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn git_token_enforces_5_min_cap_and_session_invalidation() {
        let broker = TokenBroker::new();
        broker.set_test_git_secret("github.com", "ghs_test_secret");
        let (tok_id, secret, ttl_secs) =
            broker.issue_git_token("s1", "github.com", Duration::from_secs(3600)).unwrap();
        assert_eq!(secret, "ghs_test_secret");
        assert_eq!(ttl_secs, 300);
        assert!(broker.consume_git_token(&tok_id));
        assert!(!broker.consume_git_token(&tok_id), "one-shot token reused");

        let ph = broker.issue_registry_placeholder("s1", "npm");
        broker.set_test_registry_secret("npm", "npm_secret");
        assert_eq!(
            broker.resolve_registry_placeholder(&ph, Some("npm")).as_deref(),
            Some("npm_secret")
        );
        broker.invalidate_session("s1");
        assert_eq!(broker.resolve_registry_placeholder(&ph, Some("npm")), None);
    }
}
