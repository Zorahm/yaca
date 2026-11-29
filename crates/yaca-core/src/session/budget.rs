//! Hard spending and token budget enforcement for turns and sessions.
//!
//! Shared across the main worker and parallel subagents so every request
//! updates the same counters before the next step begins.

use std::sync::Mutex;

use crate::settings::BudgetSettings;
use crate::usage::{Pricing, TokenCounts};

#[derive(Debug, Default)]
struct Counters {
    session_usd: f64,
    session_tokens: u64,
    turn_usd: f64,
    turn_tokens: u64,
}

/// Thread-safe spending tracker enforcing [`BudgetSettings`].
#[derive(Debug)]
pub(crate) struct BudgetTracker {
    limits: BudgetSettings,
    counters: Mutex<Counters>,
}

impl BudgetTracker {
    pub(crate) fn new(limits: BudgetSettings, initial_usd: f64, initial_tokens: u64) -> Self {
        BudgetTracker {
            limits,
            counters: Mutex::new(Counters {
                session_usd: initial_usd,
                session_tokens: initial_tokens,
                turn_usd: 0.0,
                turn_tokens: 0,
            }),
        }
    }

    /// Resets per-turn spend at the beginning of each user turn.
    pub(crate) fn reset_turn(&self) {
        let mut c = self.counters.lock().unwrap();
        c.turn_usd = 0.0;
        c.turn_tokens = 0;
    }

    /// Records the tokens and USD cost of a completed or partially streamed
    /// model request (main agent, subagent, or aside helper).
    pub(crate) fn record(&self, counts: TokenCounts, pricing: Pricing, reported_cost: Option<f64>) {
        let usd = reported_cost.unwrap_or_else(|| pricing.cost(counts));
        let tokens = u64::from(counts.input)
            + u64::from(counts.output)
            + u64::from(counts.cache_read)
            + u64::from(counts.cache_write);
        let mut c = self.counters.lock().unwrap();
        c.turn_usd += usd;
        c.session_usd += usd;
        c.turn_tokens = c.turn_tokens.saturating_add(tokens);
        c.session_tokens = c.session_tokens.saturating_add(tokens);
    }

    /// Returns a human-readable reason if a configured cap has been reached.
    ///
    /// A `$0.00` USD cap blocks paid models immediately while still allowing
    /// free/local models whose pricing is zero.
    pub(crate) fn exceeded(&self, model_is_free: bool) -> Option<String> {
        if self.limits.is_empty() {
            return None;
        }
        let c = self.counters.lock().unwrap();
        if let Some(cap) = self.limits.max_turn_usd {
            if (cap == 0.0 && !model_is_free) || (cap > 0.0 && c.turn_usd >= cap) {
                return Some(format!(
                    "Turn cost budget reached (${:.4} / ${:.4}). Raise or clear `budget.maxTurnUsd` in .yaca/settings.json to continue.",
                    c.turn_usd, cap
                ));
            }
        }
        if let Some(cap) = self.limits.max_session_usd {
            if (cap == 0.0 && !model_is_free) || (cap > 0.0 && c.session_usd >= cap) {
                return Some(format!(
                    "Session cost budget reached (${:.4} / ${:.4}). Start a new chat or raise `budget.maxSessionUsd` in .yaca/settings.json.",
                    c.session_usd, cap
                ));
            }
        }
        if let Some(cap) = self.limits.max_turn_tokens {
            if cap == 0 || c.turn_tokens >= cap {
                return Some(format!(
                    "Turn token budget reached ({} / {} tokens). Raise or clear `budget.maxTurnTokens` in .yaca/settings.json.",
                    c.turn_tokens, cap
                ));
            }
        }
        if let Some(cap) = self.limits.max_session_tokens {
            if cap == 0 || c.session_tokens >= cap {
                return Some(format!(
                    "Session token budget reached ({} / {} tokens). Start a new chat or raise `budget.maxSessionTokens` in .yaca/settings.json.",
                    c.session_tokens, cap
                ));
            }
        }
        None
    }
}

pub(crate) fn is_free(pricing: Pricing) -> bool {
    pricing.input == 0.0
        && pricing.output == 0.0
        && pricing.cache_read.unwrap_or(0.0) == 0.0
        && pricing.cache_write.unwrap_or(0.0) == 0.0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paid() -> Pricing {
        Pricing {
            input: 3.0,
            output: 15.0,
            cache_read: Some(0.3),
            cache_write: Some(3.75),
        }
    }

    #[test]
    fn zero_usd_cap_blocks_paid_models_but_allows_free_models() {
        let tracker = BudgetTracker::new(
            BudgetSettings {
                max_turn_usd: Some(0.0),
                ..Default::default()
            },
            0.0,
            0,
        );
        assert!(tracker.exceeded(true).is_none());
        assert!(tracker.exceeded(false).is_some());
    }

    #[test]
    fn turn_and_session_caps_trip_and_turn_resets() {
        let tracker = BudgetTracker::new(
            BudgetSettings {
                max_turn_tokens: Some(1_000),
                max_session_usd: Some(1.0),
                ..Default::default()
            },
            0.0,
            0,
        );
        assert!(tracker.exceeded(false).is_none());

        tracker.record(
            TokenCounts {
                input: 800,
                output: 300,
                ..Default::default()
            },
            paid(),
            Some(0.6),
        );
        assert!(tracker.exceeded(false).unwrap().contains("Turn token budget"));

        tracker.reset_turn();
        assert!(tracker.exceeded(false).is_none());

        tracker.record(
            TokenCounts {
                input: 100,
                output: 100,
                ..Default::default()
            },
            paid(),
            Some(0.5),
        );
        assert!(tracker.exceeded(false).unwrap().contains("Session cost budget"));
    }
}
