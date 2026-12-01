//! Publishes what the Task journal worker committed without a waiting caller:
//! streamed Chat text, terminal output, and Subagent changes (ADR-0076). It runs
//! on the store's single dispatch thread, so publication keeps commit order.
//!
//! The Task's streamed Chat text and a Subagent's Chat frames leave through the
//! same notifier call, and a Subagent's Tool details leave through the same
//! Tool detail notification as the Task's.

use crate::snapshots::task_snapshot::{project_agent_plan, project_subagent_catalog};
use crate::storage::subagents::CommittedSubagentBatch;
use crate::storage::task_journal::CommittedTaskBatch;
use crate::task_events::{ChatTarget, CommittedChatChange, TaskUpdateNotifier};

use super::PendingStreamText;

pub(super) fn publish(
    notifier: &TaskUpdateNotifier,
    pending_text: &PendingStreamText,
    committed: CommittedTaskBatch,
) {
    if let Some(subagent) = committed.subagent {
        publish_subagent_batch(notifier, &committed.task_id, subagent);
        return;
    }
    if !committed.chat_text_appends.is_empty() {
        let chat = committed
            .chat_text_appends
            .into_iter()
            .filter_map(|append| {
                CommittedChatChange::AppendText {
                    message_id: append.message_id.into(),
                    text: append.text,
                }
                .into_protocol()
            })
            .collect();
        notifier.streamed_chat_changed(
            &committed.task_id,
            ChatTarget::Main {
                task_revision: committed.task_revision,
            },
            committed.chat_version,
            chat,
        );
    }
    for change in committed.artifact_changes {
        // A structured replacement and its same-revision terminal bytes must
        // remain one atomic synchronous Tool delta. Other stream appends in the
        // physical batch keep their async owner.
        let synchronously_owned = committed.task_snapshot_changed
            && committed
                .replaced_artifact_ids
                .contains(&change.artifact_id);
        if synchronously_owned {
            continue;
        }
        // Only a Subagent's artifact commit carries its replaced details here.
        let replaced = committed
            .published_tool_details
            .iter()
            .find(|replacement| replacement.artifact_id == change.artifact_id)
            .map(|replacement| {
                let mut details =
                    crate::snapshots::task_snapshot::project_tool_details(&replacement.details);
                details.revision = change.artifact_sequence;
                details
            });
        notifier.tool_detail_changed(
            &committed.task_id,
            change.artifact_id,
            change.artifact_sequence,
            replaced,
            change.terminal_appends,
        );
    }
    pending_text.complete(&committed.task_id, committed.streamed_text_write_count);
}

/// Publishes each history's committed frame as one notification, in commit
/// order, then the catalog.
fn publish_subagent_batch(
    notifier: &TaskUpdateNotifier,
    task_id: &str,
    batch: CommittedSubagentBatch,
) {
    for revision in batch.revisions {
        notifier.streamed_chat_changed(
            task_id,
            ChatTarget::Subagent {
                subagent_id: revision.subagent_id,
                current_plan: revision.plan.map(|plan| plan.map(project_agent_plan)),
            },
            Some(revision.revision),
            revision
                .changes
                .into_iter()
                .filter_map(CommittedChatChange::into_protocol)
                .collect(),
        );
    }
    match project_subagent_catalog(task_id.to_string().into(), Ok(batch.catalog)) {
        Ok(catalog) => notifier.subagent_catalog_changed(catalog),
        Err(error) => crate::logging::warn(
            "subagent_catalog_unpublished",
            serde_json::json!({ "task_id": task_id, "error_code": error.code }),
        ),
    }
}
