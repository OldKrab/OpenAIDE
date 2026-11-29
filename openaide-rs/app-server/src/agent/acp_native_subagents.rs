use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use crate::agent::acp_host_capabilities::{AcpSessionBackgroundWorkMap, AcpSessionEventSinkMap};
use crate::agent::acp_live_prompt_projection::LivePromptProjection;
use crate::agent::acp_native_subagents_delegation::ChildDelegation;
use crate::agent::acp_schema::{SessionNotification, SessionUpdate};
use crate::agent::events::{
    AgentEvent, AgentNativeSubagentDetail, AgentNativeSubagentDetailsUpdate,
    AgentNativeSubagentState, AgentPermissionOutcome, AgentPermissionRequest,
};
use crate::agent::{AgentEventSink, AgentSessionEventSink};
use crate::protocol::errors::RuntimeError;

#[path = "acp_native_subagents_released.rs"]
mod released;

use released::ReleasedSessionMessage;

const SUBAGENT_NOT_OFFERED: &str = "ACP Agent sent Subagent traffic that OpenAIDE did not offer";

#[derive(Clone)]
pub(super) struct AcpNativeSubagentRouter {
    agent_id: String,
    sinks: AcpSessionEventSinkMap,
    /// Root sessions register here; a child's run state holds their turn.
    background_works: AcpSessionBackgroundWorkMap,
    inner: Arc<Mutex<RouterState>>,
}

#[derive(Default)]
struct RouterState {
    negotiated: bool,
    codex_adapter: bool,
    claude_adapter: bool,
    children: HashMap<String, ChildRoute>,
}

#[derive(Clone)]
struct ChildRoute {
    parent_session_id: String,
    root_session_id: String,
    name: String,
    projection: LivePromptProjection,
    /// When the current run started.
    started_at: std::time::Instant,
    /// The last reported status, so repeated reports of one status are
    /// applied once.
    state: Option<AgentNativeSubagentState>,
    /// The child's parent-side delegation rows.
    delegation: ChildDelegation,
}

pub(super) enum RoutedSessionNotification {
    /// A root session update, including a delegation row the router built for
    /// a root parent, for the root session's ordered projection.
    Root(Box<SessionNotification>),
    Handled,
}

impl AcpNativeSubagentRouter {
    pub(super) fn new(agent_id: impl Into<String>, sinks: AcpSessionEventSinkMap) -> Self {
        Self {
            agent_id: agent_id.into(),
            sinks,
            background_works: Arc::default(),
            inner: Arc::default(),
        }
    }

    /// Where root session workers register their Background Work.
    pub(super) fn background_works(&self) -> AcpSessionBackgroundWorkMap {
        self.background_works.clone()
    }

    /// Keeps a root session attached while its question waits for the user.
    pub(super) fn question_opened(
        &self,
        root_session_id: &str,
    ) -> Option<crate::agent::acp_background_work::OpenQuestion> {
        self.background_works
            .lock()
            .expect("ACP background work map lock poisoned")
            .get(root_session_id)
            .map(crate::agent::acp_background_work::BackgroundWork::question_opened)
    }

    pub(super) fn set_negotiated(&self, negotiated: bool, implementation_name: Option<&str>) {
        let mut state = self.inner.lock().expect("ACP Subagent router poisoned");
        state.negotiated = negotiated;
        // Implementation identity selects transcript compatibility, not the user's
        // configured Agent id or display label. This never grants capabilities.
        state.codex_adapter = self.agent_id == "codex"
            || matches!(
                implementation_name,
                Some("@openaide/codex-acp" | "codex-acp")
            );
        state.claude_adapter = self.agent_id == "claude-code"
            || matches!(
                implementation_name,
                Some("@openaide/claude-agent-acp" | "@agentclientprotocol/claude-agent-acp")
            );
        if !negotiated {
            state.children.clear();
        }
    }

    pub(super) fn route(
        &self,
        notification: SessionNotification,
    ) -> Result<RoutedSessionNotification, RuntimeError> {
        let outer_session_id = notification.session_id.to_string();
        let outer_meta = notification.meta;
        match notification.update {
            SessionUpdate::SubagentUpdate(update) => {
                self.route_released_update(outer_session_id, update)
            }
            SessionUpdate::SessionMessage(message) => {
                self.released_message(ReleasedSessionMessage {
                    session_id: outer_session_id,
                    message_id: message.message_id.to_string(),
                    // OpenAIDE keeps no per-message identity, so an omitted identity and a
                    // `null` one both read as unknown, as before schema 1.16.
                    sender_session_id: message.sender_session_id.take(),
                    recipient_session_id: message.recipient_session_id.take(),
                    content: message.content.value().cloned().unwrap_or_default(),
                    chunk: false,
                })
            }
            SessionUpdate::SessionMessageChunk(chunk) => {
                self.released_message(ReleasedSessionMessage {
                    session_id: outer_session_id,
                    message_id: chunk.message_id.to_string(),
                    // TODO: schema 1.16 moved a chunk's sender and recipient to its
                    // `session_message`, which a chunk inherits by `messageId`. Remember that
                    // identity per message so a child's outgoing chunk is not read as its
                    // incoming User message; until then a chunk is unaddressed.
                    sender_session_id: None,
                    recipient_session_id: None,
                    content: vec![chunk.content],
                    chunk: true,
                })
            }
            SessionUpdate::SessionInfoUpdate(info)
                if self.child_attribution(&outer_session_id).is_some() =>
            {
                // A child has no Task title or catalog entry of its own. The only
                // session info it can contribute is recognized Agent metadata.
                self.details_changed(outer_session_id, info.meta.as_ref())?;
                Ok(RoutedSessionNotification::Handled)
            }
            update => {
                let projection = {
                    let state = self.inner.lock().expect("ACP Subagent router poisoned");
                    state
                        .children
                        .get(&outer_session_id)
                        .map(|route| route.projection.clone())
                };
                if let Some(projection) = projection {
                    projection.emit(update)?;
                    Ok(RoutedSessionNotification::Handled)
                } else {
                    Ok(RoutedSessionNotification::Root(Box::new(
                        SessionNotification::new(outer_session_id, update).meta(outer_meta),
                    )))
                }
            }
        }
    }

    /// A session's delegation to or from one of its children becomes a Tool
    /// row in its transcript. Any other message is a child's incoming message.
    fn released_message(
        &self,
        message: ReleasedSessionMessage,
    ) -> Result<RoutedSessionNotification, RuntimeError> {
        if let Some(routed) = self.route_delegation_message(&message)? {
            return Ok(routed);
        }
        let session_id = message.session_id.clone();
        if !self.route_released_message(message)? {
            // Unreachable for a root session, whose messages the delegation
            // path above already took.
            crate::logging::info(
                "acp_subagent_message_ignored",
                serde_json::json!({
                    "session_id": session_id,
                    "reason": "not_a_subagent_session",
                }),
            );
        }
        Ok(RoutedSessionNotification::Handled)
    }

    pub(super) fn permission_attribution(
        &self,
        child_session_id: &str,
        tool_call: crate::agent::acp_schema::ToolCallUpdate,
    ) -> Result<Option<(String, String)>, RuntimeError> {
        let route = self
            .inner
            .lock()
            .expect("ACP Subagent router poisoned")
            .children
            .get(child_session_id)
            .cloned();
        let Some(route) = route else { return Ok(None) };
        route.projection.publish_permission_tool(tool_call)?;
        Ok(Some((route.root_session_id, route.name)))
    }

    pub(super) fn root_sink_for_child(
        &self,
        child_session_id: &str,
    ) -> Option<(String, Arc<dyn AgentSessionEventSink>)> {
        let (root_session_id, _) = self.child_attribution(child_session_id)?;
        let sink = self
            .sinks
            .lock()
            .expect("ACP session event sink lock poisoned")
            .get(&root_session_id)
            .cloned()?;
        Some((root_session_id, sink))
    }

    pub(super) fn child_attribution(&self, child_session_id: &str) -> Option<(String, String)> {
        self.inner
            .lock()
            .expect("ACP Subagent router poisoned")
            .children
            .get(child_session_id)
            .map(|route| (route.root_session_id.clone(), route.name.clone()))
    }

    fn details_changed(
        &self,
        child_session_id: String,
        meta: Option<&serde_json::Map<String, serde_json::Value>>,
    ) -> Result<(), RuntimeError> {
        let details = claude_details(meta);
        if details.is_empty() {
            return Ok(());
        }
        let Some((root_session_id, root_sink)) = self.root_sink_for_child(&child_session_id) else {
            return Err(RuntimeError::NotReady(
                "Task event sink is unavailable".to_string(),
            ));
        };
        root_sink.subagent_details_changed(AgentNativeSubagentDetailsUpdate {
            native_session_id: child_session_id.clone(),
            details,
        })?;
        crate::logging::info(
            "acp_subagent_details_updated",
            serde_json::json!({
                "root_session_id": root_session_id,
                "subagent_session_id": child_session_id,
            }),
        );
        Ok(())
    }

    fn root_for_parent(
        &self,
        parent_session_id: &str,
    ) -> Result<(String, Arc<dyn AgentSessionEventSink>), RuntimeError> {
        let negotiated = self
            .inner
            .lock()
            .expect("ACP Subagent router poisoned")
            .negotiated;
        if !negotiated {
            return Err(RuntimeError::InvalidParams(
                SUBAGENT_NOT_OFFERED.to_string(),
            ));
        }
        if let Some(sink) = self
            .sinks
            .lock()
            .expect("ACP session event sink lock poisoned")
            .get(parent_session_id)
            .cloned()
        {
            return Ok((parent_session_id.to_string(), sink));
        }
        self.root_sink_for_child(parent_session_id)
            .ok_or_else(|| RuntimeError::InvalidParams("unknown ACP Subagent parent".to_string()))
    }
}

fn native_state_name(state: AgentNativeSubagentState) -> &'static str {
    match state {
        AgentNativeSubagentState::Running => "running",
        AgentNativeSubagentState::Completed => "completed",
        AgentNativeSubagentState::Failed => "failed",
        AgentNativeSubagentState::Cancelled => "cancelled",
        AgentNativeSubagentState::Disconnected => "disconnected",
    }
}

struct SubagentEventSink {
    native_session_id: String,
    root_session_id: String,
    sinks: AcpSessionEventSinkMap,
}

impl SubagentEventSink {
    fn root_sink(&self) -> Result<Arc<dyn AgentSessionEventSink>, RuntimeError> {
        self.sinks
            .lock()
            .expect("ACP session event sink lock poisoned")
            .get(&self.root_session_id)
            .cloned()
            .ok_or_else(|| RuntimeError::NotReady("Task event sink is unavailable".to_string()))
    }
}

impl AgentEventSink for SubagentEventSink {
    fn emit(&self, event: AgentEvent) -> Result<(), RuntimeError> {
        self.root_sink()?
            .subagent_session_update(&self.native_session_id, event)
    }

    fn request_permission(
        &self,
        request: AgentPermissionRequest,
    ) -> Result<AgentPermissionOutcome, RuntimeError> {
        self.root_sink()?
            .request_subagent_permission(&self.native_session_id, request)
    }
}

/// Agent-specific metadata mapping is intentionally typed and allowlisted.
/// Unknown values are ignored and never sent to Frontend.
///
/// Maps the Claude adapter's `_meta.claudeCode.nativeSubagent` object. `model` is the
/// model the child runs on; `requestedModel` is what the parent asked for and is
/// only shown until the adapter reports the resolved one.
fn claude_details(
    meta: Option<&serde_json::Map<String, serde_json::Value>>,
) -> Vec<AgentNativeSubagentDetail> {
    let Some(subagent) = meta
        .and_then(|meta| meta.get("claudeCode"))
        .and_then(|claude| claude.get("nativeSubagent"))
        .and_then(serde_json::Value::as_object)
    else {
        return Vec::new();
    };
    [
        ("Agent type", subagent.get("type")),
        (
            "Model",
            subagent
                .get("model")
                .filter(|value| value.is_string())
                .or_else(|| subagent.get("requestedModel")),
        ),
    ]
    .into_iter()
    .filter_map(|(label, value)| {
        value
            .and_then(serde_json::Value::as_str)
            .filter(|value| !value.trim().is_empty() && value.len() <= 200)
            .map(|value| AgentNativeSubagentDetail {
                label: label.to_string(),
                value: value.to_string(),
            })
    })
    .collect()
}

#[cfg(test)]
#[path = "acp_native_subagents_tests.rs"]
mod tests;
