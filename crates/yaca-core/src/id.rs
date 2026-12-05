//! Identifiers. Newtypes over a string: they cannot be mixed up in Rust, and in TS
//! they are a plain `string`.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

macro_rules! string_id {
    ($(#[$meta:meta])* $name:ident, $prefix:literal) => {
        string_id!(@base $(#[$meta])* $name, $prefix);

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                Ok(Self(String::deserialize(deserializer)?))
            }
        }
    };
    (@base $(#[$meta:meta])* $name:ident, $prefix:literal) => {
        $(#[$meta])*
        #[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, TS)]
        #[ts(export)]
        pub struct $name(pub String);

        impl $name {
            /// A fresh identifier with a readable prefix — the log shows what it is.
            pub fn new() -> Self {
                Self(format!("{}_{}", $prefix, uuid::Uuid::new_v4().simple()))
            }

            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl Default for $name {
            fn default() -> Self {
                Self::new()
            }
        }

        impl From<String> for $name {
            fn from(value: String) -> Self {
                Self(value)
            }
        }

        impl From<&str> for $name {
            fn from(value: &str) -> Self {
                Self(value.to_owned())
            }
        }

        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(&self.0)
            }
        }
    };
}

string_id!(
    @base
    /// Session — one conversation in the project.
    SessionId,
    "ses"
);

impl SessionId {
    /// Whether `s` is a safe single-segment identifier without path traversal or
    /// control characters.
    pub fn is_valid(s: &str) -> bool {
        !s.is_empty()
            && s.len() <= 128
            && s != "."
            && s != ".."
            && !s.contains("..")
            && !s
                .chars()
                .any(|c| matches!(c, '/' | '\\' | ':' | '\0') || c.is_control())
    }
}

impl<'de> Deserialize<'de> for SessionId {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let raw = String::deserialize(deserializer)?;
        if !Self::is_valid(&raw) {
            return Err(serde::de::Error::custom(format!(
                "invalid session id: {raw:?}"
            )));
        }
        Ok(Self(raw))
    }
}

string_id!(
    /// An immutable file delivery, independent of the source path.
    DeliveryId,
    "delivery"
);
string_id!(
    /// Turn — one run of the agent from the human's message to its stop.
    TurnId,
    "turn"
);
string_id!(
    /// A block of text or reasoning inside the model's answer.
    BlockId,
    "blk"
);
string_id!(
    /// A tool call. Matches the provider's `tool_use.id` when the provider gives one.
    CallId,
    "call"
);
string_id!(
    /// A permission request (§5.7). Not used in slice 1, but part of the contract.
    RequestId,
    "req"
);
string_id!(
    /// Checkpoint (§5.8).
    CheckpointId,
    "ckpt"
);
string_id!(
    /// A message the human sent during a turn that has not yet been taken into
    /// it (§7.4). Needed to cancel exactly this message.
    QueuedId,
    "qmsg"
);
string_id!(
    /// A persistent subagent conversation held inside a parent session.
    SubagentId,
    "sub"
);

/// Milliseconds since the epoch. A plain `number` in TS; fits within 2^53 until the 287th millennium.
pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_id_validation_and_deserialization_reject_traversal() {
        assert!(SessionId::is_valid("ses_abc123"));
        assert!(SessionId::is_valid("s-1"));
        assert!(SessionId::is_valid("drafts-test"));

        let long = "a".repeat(129);
        for bad in [
            "",
            ".",
            "..",
            "../evil",
            "a..b",
            "a/b",
            "a\\b",
            "C:evil",
            "a\0b",
            "a\nb",
            &long,
        ] {
            assert!(!SessionId::is_valid(bad), "expected invalid: {bad:?}");
            let json = serde_json::to_string(bad).unwrap();
            assert!(
                serde_json::from_str::<SessionId>(&json).is_err(),
                "expected deserialization failure for {bad:?}"
            );
        }

        let valid: SessionId = serde_json::from_str("\"ses_ok\"").unwrap();
        assert_eq!(valid.as_str(), "ses_ok");
    }
}
