//! Persistent subagent sub-sessions held inside a parent session.
//!
//! Each subagent keeps its own conversation history, forked workspace
//! read-file registry, activated deferred tools, named agent role and model
//! choice. Locking is per subagent so independent subagents run concurrently
//! while follow-up messages to the same subagent serialize cleanly.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use tokio::sync::Mutex as AsyncMutex;

use crate::id::SubagentId;
use crate::message::{ContentBlock, Message, Role};
use crate::session::binding::Fingerprint;
use crate::store::history::SavedSubagent;
use crate::usage::ModelInfo;
use crate::workspace::Workspace;

use super::super::calls::ModelPick;

/// Mutable state of one persistent subagent conversation.
pub(in crate::session) struct SubagentSession {
    pub(in crate::session) id: SubagentId,
    /// Optional named agent from `.yaca/agents` / user / plugin catalogs.
    pub(in crate::session) agent: Option<String>,
    /// Resolved model selection for this subagent.
    pub(in crate::session) model: ModelPick,
    /// Raw model spec persisted to history (`inherit` or model id).
    pub(in crate::session) model_spec: Option<String>,
    /// Forked workspace keeping this subagent's own read-before-edit registry.
    pub(in crate::session) ws: Arc<Workspace>,
    /// Unused legacy field kept for backwards compatibility with saved sessions.
    pub(in crate::session) loaded_tools: Arc<Mutex<Vec<String>>>,
    /// Full provider conversation history across all messages from the lead agent.
    pub(in crate::session) history: Vec<Message>,
    /// Prefix binding of reasoning blocks currently in `history`.
    pub(in crate::session) bound_to: Option<Fingerprint>,
    /// Last task contract version communicated to this subagent.
    pub(in crate::session) contract_version: Option<u64>,
}

impl SubagentSession {
    pub(in crate::session) fn new(
        id: SubagentId,
        agent: Option<String>,
        model: ModelPick,
        model_spec: Option<String>,
        ws: Arc<Workspace>,
    ) -> Self {
        SubagentSession {
            id,
            agent,
            model,
            model_spec,
            ws,
            loaded_tools: Arc::new(Mutex::new(Vec::new())),
            history: Vec::new(),
            bound_to: None,
            contract_version: None,
        }
    }

    /// Drops an unmatched trailing assistant `ToolUse` message if a turn ended
    /// mid-batch (cancellation/error), so a subsequent message from the lead
    /// agent never sends a broken `tool_use` without its `tool_result`.
    pub(crate) fn ensure_balanced_history(&mut self) {
        while let Some(last) = self.history.last() {
            let has_tool_use = last.role == Role::Assistant
                && last
                    .content
                    .iter()
                    .any(|b| matches!(b, ContentBlock::ToolUse { .. }));
            if has_tool_use {
                self.history.pop();
            } else {
                break;
            }
        }
    }
}

pub(in crate::session) type SubagentHandle = Arc<AsyncMutex<SubagentSession>>;

#[derive(Default)]
struct Inner {
    order: Vec<SubagentId>,
    by_id: HashMap<SubagentId, SubagentHandle>,
}

/// Registry of all persistent subagents belonging to one parent session.
#[derive(Default)]
pub(crate) struct SubagentStore {
    inner: Mutex<Inner>,
}

impl SubagentStore {
    /// Seeds persistent subagent conversations from a resumed session's message log.
    pub(crate) fn from_saved(
        saved: Vec<SavedSubagent>,
        root_ws: &Workspace,
        models: &[ModelInfo],
    ) -> Self {
        let store = Self::default();
        if saved.is_empty() {
            return store;
        }
        let mut inner = store.inner.lock().unwrap();
        for item in saved {
            let model = match item.model.as_deref() {
                None => ModelPick::Default,
                Some(spec) => match crate::agents::resolve_model(spec, models) {
                    Ok(Some(id)) => ModelPick::Exact(id),
                    Ok(None) => ModelPick::Session,
                    Err(_) => ModelPick::Default,
                },
            };
            let mut session = SubagentSession::new(
                item.id.clone(),
                item.agent,
                model,
                item.model,
                Arc::new(root_ws.fork()),
            );
            *session.loaded_tools.lock().unwrap() = item.loaded_tools;
            session.history = item.history;
            session.ensure_balanced_history();
            inner.order.push(item.id.clone());
            inner
                .by_id
                .insert(item.id, Arc::new(AsyncMutex::new(session)));
        }
        drop(inner);
        store
    }

    pub(in crate::session) fn insert(&self, session: SubagentSession) -> SubagentHandle {
        let id = session.id.clone();
        let handle = Arc::new(AsyncMutex::new(session));
        let mut inner = self.inner.lock().unwrap();
        if !inner.by_id.contains_key(&id) {
            inner.order.push(id.clone());
        }
        inner.by_id.insert(id, handle.clone());
        handle
    }

    pub(in crate::session) fn get(&self, id: &SubagentId) -> Option<SubagentHandle> {
        self.inner.lock().unwrap().by_id.get(id).cloned()
    }

    pub(in crate::session) fn ids(&self) -> Vec<SubagentId> {
        self.inner.lock().unwrap().order.clone()
    }

    pub(in crate::session) async fn forget_path(&self, abs: &std::path::Path) {
        let handles: Vec<SubagentHandle> = self
            .inner
            .lock()
            .unwrap()
            .by_id
            .values()
            .cloned()
            .collect();
        for handle in handles {
            handle.lock().await.ws.forget(abs);
        }
    }
}
