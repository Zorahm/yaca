//! Leaving "Plan" mode (§7.1): show the plan and wait for the human's decision.
//!
//! The tool does not switch the mode itself. Switching is the human's decision,
//! and the core waits for the `SetMode` command rather than guessing it for them.

use async_trait::async_trait;
use serde_json::{json, Value};

use super::{Narration, Tool, ToolCtx, ToolOutput};
use crate::contract::TaskContract;
use crate::error::ToolError;
use crate::event::AgentEvent;
use crate::intent::Intent;

pub struct ExitPlanMode;

#[async_trait]
impl Tool for ExitPlanMode {
    fn name(&self) -> &'static str {
        "ExitPlanMode"
    }

    fn description(&self) -> &'static str {
        "Present the finished plan (and an optional task contract with scope, \
         never, and done_when checks) and wait for the human to choose a mode \
         to execute it. Call when the plan is complete, not to report progress."
    }

    fn properties(&self) -> Value {
        json!({
            "plan": {
                "type": "string",
                "description": "The entire plan in Markdown.",
            },
            "contract": {
                "type": "object",
                "description": "Optional task contract proposed for human approval alongside the plan. Only activated if the user approves it.",
                "properties": {
                    "goal": {
                        "type": "string",
                        "description": "Concise one-sentence goal.",
                    },
                    "scope": {
                        "type": "array",
                        "items": { "type": "string" },
                        "description": "Project-relative glob patterns where writes are permitted (e.g. \"src/api/**\", \"tests/**\").",
                    },
                    "never": {
                        "type": "array",
                        "items": { "type": "string" },
                        "description": "Project-relative glob patterns that must never be modified (e.g. \"db/**\", \"auth/**\").",
                    },
                    "constraints": {
                        "type": "array",
                        "items": { "type": "string" },
                        "description": "Non-path rules to uphold (e.g. \"Keep public response shapes unchanged\").",
                    },
                    "checks": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "command": { "type": "string", "description": "Shell command that must exit 0 before the turn finishes." },
                                "cwd": { "type": "string", "description": "Optional project-relative working directory." },
                                "timeoutSecs": { "type": "integer", "description": "Optional timeout in seconds (1..=600)." }
                            },
                            "required": ["command"]
                        },
                        "description": "Mechanical done_when verification commands.",
                    },
                    "criteria": {
                        "type": "array",
                        "items": { "type": "string" },
                        "description": "Additional human-readable done_when criteria.",
                    }
                }
            }
        })
    }

    fn required(&self) -> &'static [&'static str] {
        &["plan"]
    }

    fn narration(&self) -> Narration {
        Narration::Interface
    }

    fn intents(&self) -> &'static [Intent] {
        &[Intent::Plan]
    }


    async fn run(&self, ctx: &ToolCtx, input: Value) -> Result<ToolOutput, ToolError> {
        let plan = input["plan"]
            .as_str()
            .ok_or_else(|| ToolError::failed("missing plan parameter"))?
            .to_string();

        let contract = match input.get("contract") {
            None | Some(Value::Null) => None,
            Some(raw) => {
                let parsed: TaskContract = serde_json::from_value(raw.clone()).map_err(|err| {
                    ToolError::failed_with(
                        format!("invalid contract: {err}"),
                        "Check the contract fields (goal, scope, never, constraints, checks, criteria).",
                    )
                })?;
                if parsed.is_empty() {
                    None
                } else {
                    let compiled = parsed.compile().map_err(|why| {
                        ToolError::failed_with(
                            format!("invalid contract: {why}"),
                            "Fix the glob patterns or check settings and call ExitPlanMode again.",
                        )
                    })?;
                    Some(compiled.contract().clone())
                }
            }
        };

        ctx.events.emit(AgentEvent::PlanProposed { plan, contract });

        Ok(ToolOutput::new(
            "Plan presented to the user. Wait for their decision: do not switch mode yourself.\n"
                .to_string(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::TempDir;
    use crate::tool::tests_support::ctx_with_events;

    #[tokio::test]
    async fn plan_emitted_as_event() {
        let dir = TempDir::new();
        let (ctx, mut rx) = ctx_with_events(&dir);

        ExitPlanMode
            .run(&ctx, json!({ "plan": "1. Read\n2. Write" }))
            .await
            .unwrap();

        match rx.try_recv().unwrap() {
            AgentEvent::PlanProposed { plan, contract } => {
                assert!(plan.contains("Read"));
                assert!(contract.is_none());
            }
            other => panic!("unexpected event: {other:?}"),
        }
    }

    #[tokio::test]
    async fn plan_can_propose_a_validated_contract() {
        let dir = TempDir::new();
        let (ctx, mut rx) = ctx_with_events(&dir);

        ExitPlanMode
            .run(
                &ctx,
                json!({
                    "plan": "1. Update routes",
                    "contract": {
                        "goal": "Migrate endpoints",
                        "scope": ["api/**"],
                        "never": ["auth/**"],
                        "checks": [{ "command": "cargo test" }]
                    }
                }),
            )
            .await
            .unwrap();

        match rx.try_recv().unwrap() {
            AgentEvent::PlanProposed { contract, .. } => {
                let c = contract.expect("contract should be attached");
                assert_eq!(c.goal, "Migrate endpoints");
                assert_eq!(c.scope, vec!["api/**"]);
                assert_eq!(c.never, vec!["auth/**"]);
                assert_eq!(c.checks.len(), 1);
            }
            other => panic!("unexpected event: {other:?}"),
        }
    }

    #[test]
    fn available_only_in_plan_intent() {
        assert_eq!(ExitPlanMode.intents(), &[Intent::Plan]);
    }
}
