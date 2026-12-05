//! `Task`: hand a piece of work to a subagent and get a report back.
//!
//! The tool is the door; the conversation behind it is
//! [`crate::session::subagent`].

use async_trait::async_trait;
use serde_json::{json, Value};

use super::{Narration, Tool, ToolCtx, ToolOutput};
use crate::error::ToolError;
use crate::id::SubagentId;
use crate::intent::Intent;

pub struct Task;

#[async_trait]
impl Tool for Task {
    fn name(&self) -> &'static str {
        "Task"
    }

    fn description(&self) -> &'static str {
        "Start a subagent or send a follow-up message to an existing subagent. Each subagent \
         keeps its own conversation history and read-file registry, receiving your `prompt` as \
         a \"Message from lead agent\" and returning its reply together with its `subagent_id`. \
         Use it for work that takes many steps and comes down to a focused result: finding \
         where something is implemented or used, surveying an unfamiliar part of the project, \
         a contained change you can describe completely, or a question to research on the web. \
         For something one or two calls would settle, make the calls yourself. If you need \
         more work, adjustments, or follow-up questions from a specific subagent, pass its \
         `subagent_id` to continue the same conversation instead of starting from scratch. \
         The subagent has the tools you have, under the same mode and the same permissions: \
         the human sees its conversation and is asked about its actions as about yours. A new \
         subagent sees none of this conversation and cannot ask the human, so its opening \
         prompt has to carry everything it needs. Independent tasks requested together in one \
         response run at the same time; give those different files to work on. You wait for \
         the reply unless you set `background`: then the call returns at once, you go on with \
         your own work, and the reply is handed to you when it is ready. What a subagent read \
         or changed, you have not seen: read a file yourself before you edit it or rely on \
         what it now says."
    }

    fn properties(&self) -> Value {
        json!({
            "prompt": {
                "type": "string",
                "description": "The message from you (the lead agent) to the subagent. For a \
                    new subagent, make it complete on its own: what to do or find out, what \
                    you already know that narrows it, where it must stop, and what the reply \
                    should contain. When continuing an existing subagent via `subagent_id`, \
                    write the follow-up instruction or question.",
            },
            "subagent_id": {
                "type": "string",
                "description": "Id of an existing subagent from this session (returned in an \
                    earlier Task result) to send a follow-up message to, continuing its \
                    conversation with full prior context. Omit to start a new subagent. Do \
                    not combine with `agent` or `model`.",
            },
            "agent": {
                "type": "string",
                "description": "Name of an agent from the available agents, to send that \
                    agent instead of a plain subagent. It brings its own instructions, and \
                    may have fewer tools or another model. Only for starting a new subagent.",
            },
            "model": {
                "type": "string",
                "description": "Id of the model the subagent runs on, exactly as the human \
                    gave it. Set it only when the human asked for a particular model; \
                    without it the subagent runs on the agent's model or the default \
                    subagent model. An id this chat's provider does not have fails the \
                    call and lists the ids there are. Only for starting a new subagent.",
            },
            "background": {
                "type": "boolean",
                "description": "Set to true when you have work of your own to do \
                    while the subagent does this, on files it will not touch. Leave \
                    it out when the reply is the next thing you need: waiting for \
                    it in place costs nothing.",
            },
        })
    }

    fn required(&self) -> &'static [&'static str] {
        &["prompt"]
    }

    /// Why a subagent was sent is something only the model knows (§5.4.1).
    fn narration(&self) -> Narration {
        Narration::Model
    }

    /// In plan as well: the mode binds the subagent as it binds the agent,
    /// so one sent from plan gets no tool that changes anything either.
    fn intents(&self) -> &'static [Intent] {
        &[Intent::Plan, Intent::Agent]
    }

    /// Sending a subagent changes nothing and asks nothing by itself; what it
    /// goes on to do takes its turn like any other call (`session::calls`).
    /// Running several at once is most of the reason to have them.
    fn concurrent(&self) -> bool {
        true
    }

    async fn run(&self, ctx: &ToolCtx, input: Value) -> Result<ToolOutput, ToolError> {
        let prompt = input["prompt"]
            .as_str()
            .map(str::trim)
            .filter(|prompt| !prompt.is_empty())
            .ok_or_else(|| ToolError::failed("missing prompt"))?;
        let agents = ctx
            .agents
            .as_ref()
            .ok_or_else(|| ToolError::failed("subagents cannot spawn subagents"))?;

        let agent = input["agent"]
            .as_str()
            .map(str::trim)
            .filter(|a| !a.is_empty())
            .map(str::to_string);
        let model = input["model"]
            .as_str()
            .map(str::trim)
            .filter(|m| !m.is_empty())
            .map(str::to_string);
        let subagent_id = input["subagent_id"]
            .as_str()
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .map(SubagentId::from);
        if input["background"].as_bool() == Some(true) {
            return agents.send(prompt.to_string(), agent, model, subagent_id, &ctx.cancel);
        }
        let reply = agents
            .run(prompt.to_string(), agent, model, subagent_id, &ctx.cancel)
            .await?;
        // Push the clean reply to the UI row, while handing the lead agent
        // the reply paired with the subagent's id so it can follow up later.
        let lines = reply.report.lines().count() as u32;
        ctx.progress.push(&reply.report);
        Ok(ToolOutput::new(format!(
            "{}\n\n[subagent_id: {}]",
            reply.report, reply.subagent_id
        ))
        .lines(lines))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::TempDir;
    use crate::tool::tests_support::ctx_for;

    #[tokio::test]
    async fn a_task_without_a_prompt_is_not_sent() {
        let dir = TempDir::new();
        let (ctx, _ws) = ctx_for(&dir);

        for input in [json!({}), json!({ "prompt": "  " })] {
            let err = Task.run(&ctx, input).await.unwrap_err();
            assert!(err.to_string().contains("prompt"), "{err}");
        }
    }

    #[tokio::test]
    async fn a_subagent_cannot_send_another() {
        let dir = TempDir::new();
        // The context a subagent's own tools get carries no way to start one.
        let (ctx, _ws) = ctx_for(&dir);

        let err = Task
            .run(&ctx, json!({ "prompt": "look around" }))
            .await
            .unwrap_err();
        assert!(matches!(err, ToolError::Failed { .. }), "{err:?}");
    }
}
