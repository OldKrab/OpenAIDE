use uuid::Uuid;

use crate::agent::events::{AgentEvent, AgentToolCallStatus};
use crate::protocol::model::{ActivityStatus, ActivityStep, NormalizedMessage};

pub fn normalize_events(events: Vec<AgentEvent>, created_at: &str) -> Vec<NormalizedMessage> {
    events
        .into_iter()
        .filter_map(|event| match event {
            AgentEvent::UserMessageChunk { .. } => None,
            AgentEvent::MessageChunk {
                role, phase, part, ..
            } => Some(NormalizedMessage::AgentMessage {
                id: Uuid::new_v4().to_string(),
                role,
                phase,
                parts: vec![part],
                created_at: created_at.to_string(),
            }),
            AgentEvent::ToolCall(tool_call) => {
                let status = tool_call_status(tool_call.status);
                let id = match tool_call.scope_id {
                    Some(scope_id) => format!("acp_tool:{scope_id}:{}", tool_call.tool_call_id),
                    None => format!("acp_tool:{}", tool_call.tool_call_id),
                };
                Some(NormalizedMessage::Activity {
                    id,
                    title: tool_call.title,
                    status,
                    created_at: created_at.to_string(),
                    collapsed: true,
                    steps: vec![ActivityStep::Tool {
                        tool_call_id: Some(tool_call.tool_call_id),
                        name: tool_call.kind,
                        status,
                        presentation: tool_call.presentation,
                        description: tool_call.description,
                        input_summary: tool_call.input_summary,
                        output_preview: tool_call.output_preview,
                        detail_artifact_id: None,
                        details: tool_call.details,
                        permission_outcomes: Vec::new(),
                        background_outcome: None,
                        pending: tool_call.status == AgentToolCallStatus::Pending,
                    }],
                })
            }
            AgentEvent::ToolUpdate(update) => update.summary.and_then(|tool_call| {
                normalize_events(vec![AgentEvent::ToolCall(tool_call)], created_at)
                    .into_iter()
                    .next()
            }),
            AgentEvent::Activity {
                title,
                tool_name,
                output_preview,
            } => Some(NormalizedMessage::Activity {
                id: Uuid::new_v4().to_string(),
                title,
                status: ActivityStatus::Completed,
                created_at: created_at.to_string(),
                collapsed: true,
                steps: vec![ActivityStep::Tool {
                    tool_call_id: None,
                    name: tool_name,
                    status: ActivityStatus::Completed,
                    presentation: None,
                    description: None,
                    input_summary: None,
                    output_preview: Some(output_preview),
                    detail_artifact_id: None,
                    details: None,
                    permission_outcomes: Vec::new(),
                    background_outcome: None,
                    pending: false,
                }],
            }),
            AgentEvent::Subagent(subagent) => {
                let path = subagent
                    .path
                    .split('/')
                    .filter(|segment| !segment.is_empty() && *segment != "root")
                    .map(str::to_string)
                    .collect::<Vec<_>>();
                let name = path
                    .last()
                    .cloned()
                    .unwrap_or_else(|| "Subagent".to_string());
                Some(NormalizedMessage::Activity {
                    id: format!("acp_tool:{}", subagent.tool_call_id),
                    title: subagent.title.clone(),
                    status: subagent.status,
                    created_at: created_at.to_string(),
                    collapsed: true,
                    steps: vec![ActivityStep::Subagent {
                        subagent_id: None,
                        tool_call_id: Some(subagent.tool_call_id),
                        title: Some(subagent.title),
                        thread_id: Some(subagent.thread_id),
                        raw_path: Some(subagent.path),
                        activity: Some(subagent.activity),
                        name,
                        path,
                        status: subagent.status,
                        events: Vec::new(),
                    }],
                })
            }
            AgentEvent::PermissionRequest(_) => None,
            AgentEvent::ConfigOptionsChanged(_)
            | AgentEvent::CommandsChanged(_)
            | AgentEvent::Plan(_)
            | AgentEvent::Compaction { .. }
            | AgentEvent::ContextUsage(_)
            | AgentEvent::TurnUsage(_)
            | AgentEvent::AccountLimits(_)
            | AgentEvent::BackgroundWork(_)
            | AgentEvent::BackgroundCommandFinished { .. } => None,
        })
        .collect()
}

pub fn normalize_event(event: AgentEvent, created_at: &str) -> NormalizedMessage {
    normalize_events(vec![event], created_at)
        .into_iter()
        .next()
        .expect("single event normalizes to one message")
}

fn tool_call_status(status: AgentToolCallStatus) -> ActivityStatus {
    match status {
        AgentToolCallStatus::Pending | AgentToolCallStatus::InProgress => ActivityStatus::Running,
        AgentToolCallStatus::Completed => ActivityStatus::Completed,
        AgentToolCallStatus::Failed => ActivityStatus::Error,
    }
}

#[cfg(test)]
#[path = "normalizer_tests.rs"]
mod tests;
