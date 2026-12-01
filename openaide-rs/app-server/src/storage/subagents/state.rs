//! The Subagent catalogs and open histories that the Task journal worker writes
//! (ADR-0076). The worker applies a batch in memory and writes each changed
//! history once, so a streamed chunk costs neither a reload nor its own sync.
//! Readers see committed state; one lock also serializes every disk access.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Mutex;

use crate::protocol::errors::RuntimeError;
use crate::protocol::model::AgentPlan;
use crate::storage::task_journal::subagent_log::{self, SubagentChatState};
use crate::task_events::CommittedChatChange;

use super::history::{self, ArtifactSink, BatchArtifacts, EditScope, OpenHistory, PendingHistory};
use super::writes::{apply_to_record, SubagentOperation, SubagentWrite};
use super::{
    load_catalog, migration, write_catalog, CatalogFile, SubagentCatalogProjection, SubagentRecord,
    SubagentStatusRecord, CATALOG_SCHEMA_VERSION, SUBAGENTS_DIR,
};

#[derive(Default)]
pub(crate) struct SubagentState {
    tasks: Mutex<HashMap<String, TaskSubagents>>,
}

/// One Task's catalog and the histories its live Subagents write. A history
/// leaves memory when its Subagent stops.
// TODO: Drop a Task's catalog from memory once its last Subagent stops, so a
// long-running App Server does not keep one catalog per Task it ever ran.
struct TaskSubagents {
    catalog: CatalogFile,
    histories: HashMap<String, OpenHistory>,
}

/// What one worker batch committed, for publication.
#[derive(Debug, Clone)]
pub struct CommittedSubagentBatch {
    /// One entry per history the batch changed, in commit order.
    pub revisions: Vec<CommittedSubagentRevision>,
    /// The catalog after the batch.
    pub catalog: SubagentCatalogProjection,
}

/// One history's committed frame: its Chat version after the batch and every
/// change the batch made, in order.
#[derive(Debug, Clone)]
pub struct CommittedSubagentRevision {
    pub subagent_id: String,
    pub revision: u64,
    pub changes: Vec<CommittedChatChange>,
    /// The whole current plan, when the batch changed it; `None` clears it.
    pub plan: Option<Option<AgentPlan>>,
}

/// A committed history read, or the news that it must be migrated first.
pub(super) enum HistoryRead {
    Ready {
        version: u64,
        state: Box<SubagentChatState>,
    },
    /// An older format that only the worker migrates, on a write access.
    NeedsMigration { native_session_id: String },
}

impl SubagentState {
    /// Applies `writes` in order, commits the Tool artifacts they produced to
    /// the Task through `artifacts`, then writes each changed history's frame
    /// and the catalog once. Returns what to publish and one outcome per write.
    /// A history whose own frame fails becomes unavailable without affecting
    /// the Task or other histories; an artifact failure is the Task's storage
    /// failure, which `artifacts` reports, so the batch's histories reload from
    /// disk and its writes fail.
    pub(crate) fn commit_batch(
        &self,
        tasks_root: &Path,
        task_id: &str,
        writes: &[&SubagentWrite],
        artifacts: &mut ArtifactSink<'_>,
    ) -> (
        Option<CommittedSubagentBatch>,
        Vec<Result<(), RuntimeError>>,
    ) {
        let started_at = std::time::Instant::now();
        let mut tasks = self.tasks.lock().expect("Subagent state poisoned");
        let task_dir = tasks_root.join(task_id);
        let root = task_dir.join(SUBAGENTS_DIR);
        let task = match cached_task(&mut tasks, &root, task_id) {
            Ok(task) => task,
            Err(error) => return (None, writes.iter().map(|_| Err(error.clone())).collect()),
        };
        let mut batch = BatchState::default();
        let mut outcomes = Vec::with_capacity(writes.len());
        for (index, write) in writes.iter().enumerate() {
            let outcome = apply_write(task, &task_dir, &root, write, index, &mut batch, artifacts);
            outcomes.push(outcome);
        }
        if !commit_artifacts(task, task_id, &mut batch, &mut outcomes, artifacts) {
            return (None, outcomes);
        }
        let compacted = persist_histories(task, &root, task_id, &mut batch, &mut outcomes);
        if batch.catalog_persist {
            if let Err(error) = write_catalog(&root, &mut task.catalog) {
                log_failure(task_id, None, "catalog", &error);
                // The disk keeps the last catalog it accepted, and memory follows
                // it. The revision stays above every published one, because a
                // client ignores an older catalog; histories reload from disk.
                let revision = task.catalog.revision;
                match load_catalog(&root) {
                    Ok(catalog) => {
                        task.catalog = CatalogFile {
                            revision,
                            ..catalog
                        };
                        task.histories.clear();
                    }
                    Err(_) => {
                        tasks.remove(task_id);
                    }
                }
                return (None, writes.iter().map(|_| Err(error.clone())).collect());
            }
        }
        for subagent_id in &batch.stopped {
            task.histories.remove(subagent_id);
        }
        let elapsed = started_at.elapsed();
        if elapsed.as_millis() >= 50 {
            crate::logging::warn(
                "subagent_batch_commit_slow",
                serde_json::json!({
                    "task_id": task_id,
                    "duration_ms": elapsed.as_millis(),
                    "write_count": writes.len(),
                    "revision_count": batch.revisions.len(),
                    "compacted_count": compacted,
                }),
            );
        }
        let committed = (batch.catalog_changed || !batch.revisions.is_empty()).then(|| {
            CommittedSubagentBatch {
                revisions: batch.revisions,
                catalog: SubagentCatalogProjection {
                    revision: task.catalog.revision,
                    entries: task.catalog.entries.clone(),
                },
            }
        });
        (committed, outcomes)
    }

    pub(super) fn catalog(
        &self,
        root: &Path,
        task_id: &str,
    ) -> Result<SubagentCatalogProjection, RuntimeError> {
        let tasks = self.tasks.lock().expect("Subagent state poisoned");
        let catalog = match tasks.get(task_id) {
            Some(task) => task.catalog.clone(),
            None => load_catalog(root)?,
        };
        Ok(SubagentCatalogProjection {
            revision: catalog.revision,
            entries: catalog.entries,
        })
    }

    /// Reads a committed history: from memory while its Subagent is live, else
    /// from the log on disk, which a reader never repairs or migrates.
    /// `require_available` refuses a history the catalog marks lost.
    pub(super) fn history(
        &self,
        root: &Path,
        task_id: &str,
        subagent_id: &str,
        require_available: bool,
    ) -> Result<HistoryRead, RuntimeError> {
        let mut tasks = self.tasks.lock().expect("Subagent state poisoned");
        let task = cached_task(&mut tasks, root, task_id)?;
        let record = task
            .catalog
            .entries
            .iter()
            .find(|entry| entry.subagent_id == subagent_id)
            .ok_or_else(|| RuntimeError::TaskNotFound("subagent_id".to_string()))?;
        if require_available && !record.history_available {
            return Err(RuntimeError::Storage(
                "Subagent history is unavailable".to_string(),
            ));
        }
        if let Some(open) = task.histories.get(subagent_id) {
            return Ok(HistoryRead::Ready {
                version: open.version(),
                state: Box::new(open.state.clone()),
            });
        }
        let dir = root.join(subagent_id);
        if subagent_log::exists(&dir) {
            let (state, stats) = subagent_log::load(&dir, task_id, false).inspect_err(|error| {
                log_open_failure(task_id, subagent_id, "chat_log", error);
            })?;
            return Ok(HistoryRead::Ready {
                version: stats.version,
                state: Box::new(state),
            });
        }
        if migration::needed(&dir) {
            return Ok(HistoryRead::NeedsMigration {
                native_session_id: record.native_session_id.clone(),
            });
        }
        let error = RuntimeError::Storage("Subagent history is missing".to_string());
        log_open_failure(task_id, subagent_id, "missing", &error);
        Err(error)
    }

    /// Moves one Task's Subagent directory to `destination` and drops its state.
    /// It holds the lock every Subagent write and read holds, so no batch writes
    /// into a directory that is moving (ADR-0078).
    pub(crate) fn move_task_root(
        &self,
        task_id: &str,
        task_dir: &Path,
        destination: &Path,
    ) -> Result<(), RuntimeError> {
        let mut tasks = self.tasks.lock().expect("Subagent state poisoned");
        match std::fs::rename(task_dir.join(SUBAGENTS_DIR), destination) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
        tasks.remove(task_id);
        Ok(())
    }

    /// Drops one Task's state after its files were removed.
    pub(crate) fn forget_task(&self, task_id: &str) {
        self.tasks
            .lock()
            .expect("Subagent state poisoned")
            .remove(task_id);
    }

    /// Drops every Task's state after all Task history was removed.
    pub(crate) fn clear(&self) {
        self.tasks.lock().expect("Subagent state poisoned").clear();
    }
}

#[derive(Default)]
struct BatchState {
    pending: HashMap<String, PendingHistory>,
    /// Histories in the order the batch first changed them.
    order: Vec<String>,
    artifacts: BatchArtifacts,
    revisions: Vec<CommittedSubagentRevision>,
    /// The catalog changed in memory, so the batch publishes it.
    catalog_changed: bool,
    /// The catalog changed in a way worth a durable write: anything but a history
    /// version, which the history's log records. The persisted catalog's
    /// versions may therefore trail its histories until the next such write; an
    /// opened history corrects its entry, and a restarted App Server serves fresh
    /// baselines, so no client compares them.
    catalog_persist: bool,
    stopped: HashSet<String>,
    /// Changes dropped with a history that failed later in the batch.
    abandoned: Vec<PendingHistory>,
}

fn cached_task<'a>(
    tasks: &'a mut HashMap<String, TaskSubagents>,
    root: &Path,
    task_id: &str,
) -> Result<&'a mut TaskSubagents, RuntimeError> {
    if !tasks.contains_key(task_id) {
        let catalog = load_catalog(root)?;
        tasks.insert(
            task_id.to_string(),
            TaskSubagents {
                catalog,
                histories: HashMap::new(),
            },
        );
    }
    Ok(tasks.get_mut(task_id).expect("inserted above"))
}

fn apply_write(
    task: &mut TaskSubagents,
    task_dir: &Path,
    root: &Path,
    write: &SubagentWrite,
    index: usize,
    batch: &mut BatchState,
    artifacts: &mut ArtifactSink<'_>,
) -> Result<(), RuntimeError> {
    if let SubagentOperation::Spawn { .. } = &write.operation {
        return spawn(task, task_dir, root, write, batch);
    }
    let position = task
        .catalog
        .entries
        .iter()
        .position(|entry| entry.native_session_id == write.native_session_id)
        .ok_or_else(|| RuntimeError::TaskNotFound("subagent native session".to_string()))?;
    if let SubagentOperation::AppendTerminals(appends) = &write.operation {
        // Output of a Tool already in the Task's artifact space: it changes no row.
        batch.artifacts.terminals.extend(appends.iter().cloned());
        batch.artifacts.writes.push(index);
        return Ok(());
    }
    if !write.changes_history() {
        let record = &mut task.catalog.entries[position];
        apply_to_record(record, write.operation.clone());
        if is_terminal(record.status) {
            batch.stopped.insert(record.subagent_id.clone());
        } else {
            batch.stopped.remove(&record.subagent_id);
        }
        bump_catalog(&mut task.catalog.revision, batch, true);
        return Ok(());
    }
    let subagent_id = task.catalog.entries[position].subagent_id.clone();
    if !task.histories.contains_key(&subagent_id) {
        match open_history(task, root, &subagent_id, artifacts) {
            Ok(open) => {
                task.histories.insert(subagent_id.clone(), open);
            }
            Err(error) => {
                let record = &mut task.catalog.entries[position];
                if record.history_available {
                    record.history_available = false;
                    bump_catalog(&mut task.catalog.revision, batch, true);
                }
                return Err(error);
            }
        }
    }
    let open = task.histories.get_mut(&subagent_id).expect("opened above");
    let task_id = task_dir
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let scope = EditScope {
        task_id: &task_id,
        subagent_id: &subagent_id,
        task_dir,
    };
    let opening_only = matches!(write.operation, SubagentOperation::OpenHistory);
    let pending = batch.pending.entry(subagent_id.clone()).or_default();
    let artifacts_before = (
        batch.artifacts.replacements.len(),
        batch.artifacts.terminals.len(),
    );
    if let Err(error) = history::apply(
        open,
        &scope,
        write.operation.clone(),
        pending,
        &mut batch.artifacts,
    ) {
        // Memory may hold part of the change, so the next write reloads the
        // disk, and this batch's earlier changes to the history are not saved.
        task.histories.remove(&subagent_id);
        batch.artifacts.replacements.truncate(artifacts_before.0);
        batch.artifacts.terminals.truncate(artifacts_before.1);
        if let Some(abandoned) = batch.pending.remove(&subagent_id) {
            batch.abandoned.push(abandoned);
        }
        batch.order.retain(|id| id != &subagent_id);
        return Err(error);
    }
    if !batch.order.contains(&subagent_id) {
        batch.order.push(subagent_id.clone());
    }
    let pending = batch.pending.get_mut(&subagent_id).expect("created above");
    pending.writes.push(index);
    if batch.artifacts.replacements.len() > artifacts_before.0
        || batch.artifacts.terminals.len() > artifacts_before.1
    {
        batch.artifacts.writes.push(index);
    }
    let record = &mut task.catalog.entries[position];
    let mut persist = !record.history_available;
    record.history_available = true;
    if record.status == SubagentStatusRecord::WaitingForActivity && !opening_only {
        record.set_status(SubagentStatusRecord::Running);
        persist = true;
    }
    if opening_only && is_terminal(record.status) {
        // A reader's migration must not keep a stopped Subagent's Chat open.
        batch.stopped.insert(record.subagent_id.clone());
    }
    bump_catalog(&mut task.catalog.revision, batch, persist);
    Ok(())
}

fn spawn(
    task: &mut TaskSubagents,
    task_dir: &Path,
    root: &Path,
    write: &SubagentWrite,
    batch: &mut BatchState,
) -> Result<(), RuntimeError> {
    let SubagentOperation::Spawn {
        parent_native_session_id,
        name,
        delegated_task,
        capabilities,
        details,
    } = write.operation.clone()
    else {
        unreachable!("checked by the caller");
    };
    let catalog = &mut task.catalog;
    if catalog
        .entries
        .iter()
        .any(|entry| entry.native_session_id == write.native_session_id)
    {
        return Ok(());
    }
    let parent_subagent_id = catalog
        .entries
        .iter()
        .find(|entry| entry.native_session_id == parent_native_session_id)
        .map(|entry| entry.subagent_id.clone());
    let subagent_id = format!("subagent_{}", uuid::Uuid::new_v4().simple());
    let mut state = SubagentChatState::default();
    state.message_meta.task_id = task_dir
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let stats = subagent_log::publish(&root.join(&subagent_id), 0, &state, false)?;
    task.histories
        .insert(subagent_id.clone(), OpenHistory { state, stats });
    catalog.next_spawn_order = catalog.next_spawn_order.saturating_add(1);
    catalog.entries.push(SubagentRecord {
        subagent_id,
        native_session_id: write.native_session_id.clone(),
        parent_native_session_id,
        parent_subagent_id,
        name,
        delegated_task,
        status: SubagentStatusRecord::WaitingForActivity,
        capabilities,
        spawned_order: catalog.next_spawn_order,
        history_revision: 0,
        history_available: true,
        running_since: None,
        details,
    });
    bump_catalog(&mut catalog.revision, batch, true);
    Ok(())
}

/// Opens a history for its writer: its log, or an older format migrated into one
/// first. Corrects the catalog entry's version in memory.
fn open_history(
    task: &mut TaskSubagents,
    root: &Path,
    subagent_id: &str,
    artifacts: &mut ArtifactSink<'_>,
) -> Result<OpenHistory, RuntimeError> {
    let dir = root.join(subagent_id);
    let task_dir = root.parent().unwrap_or(root);
    let task_id = task_dir
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let (format, opened) = if subagent_log::exists(&dir) {
        (
            "chat_log",
            subagent_log::load(&dir, &task_id, true)
                .map(|(state, stats)| OpenHistory { state, stats }),
        )
    } else if migration::needed(&dir) {
        // An older App Server must reject this Task's catalog before any of its
        // histories leaves the format it knows (ADR-0029).
        let catalog = if task.catalog.schema_version < CATALOG_SCHEMA_VERSION {
            write_catalog(root, &mut task.catalog)
        } else {
            Ok(())
        };
        (
            "migration",
            catalog.and_then(|()| {
                migration::migrate(&task_id, subagent_id, &dir, task_dir, artifacts)
            }),
        )
    } else {
        (
            "missing",
            Err(RuntimeError::Storage(
                "Subagent history is missing".to_string(),
            )),
        )
    };
    let open =
        opened.inspect_err(|error| log_open_failure(&task_id, subagent_id, format, error))?;
    if let Some(record) = task
        .catalog
        .entries
        .iter_mut()
        .find(|entry| entry.subagent_id == subagent_id)
    {
        record.history_revision = open.version();
    }
    Ok(open)
}

/// Commits the batch's Tool artifacts to the Task before any history frame
/// names them. Returns false when the batch failed as a whole.
fn commit_artifacts(
    task: &mut TaskSubagents,
    task_id: &str,
    batch: &mut BatchState,
    outcomes: &mut [Result<(), RuntimeError>],
    sink: &mut ArtifactSink<'_>,
) -> bool {
    if batch.artifacts.is_empty() {
        return true;
    }
    let replacements = std::mem::take(&mut batch.artifacts.replacements);
    let terminals = std::mem::take(&mut batch.artifacts.terminals);
    let started_at = std::time::Instant::now();
    let (replacement_count, terminal_count) = (replacements.len(), terminals.len());
    let Err(error) = sink(replacements, terminals) else {
        return true;
    };
    crate::logging::warn(
        "subagent_artifact_commit_failed",
        serde_json::json!({
            "task_id": task_id,
            "replacement_count": replacement_count,
            "terminal_append_count": terminal_count,
            "duration_ms": started_at.elapsed().as_millis(),
            "error_kind": error.reason(),
        }),
    );
    // The batch's histories hold changes the disk does not; they reload.
    for (subagent_id, pending) in std::mem::take(&mut batch.pending) {
        task.histories.remove(&subagent_id);
        for index in pending.writes {
            outcomes[index] = Err(error.clone());
        }
    }
    for index in std::mem::take(&mut batch.artifacts.writes) {
        outcomes[index] = Err(error.clone());
    }
    false
}

/// Writes each changed history once: one frame with one sync, then a snapshot
/// when its log reaches ADR-0029's thresholds. Returns how many histories were
/// compacted.
fn persist_histories(
    task: &mut TaskSubagents,
    root: &Path,
    task_id: &str,
    batch: &mut BatchState,
    outcomes: &mut [Result<(), RuntimeError>],
) -> usize {
    let mut compacted = 0;
    for abandoned in std::mem::take(&mut batch.abandoned) {
        for index in abandoned.writes {
            outcomes[index] = Err(RuntimeError::Storage(
                "Subagent history change was not saved".to_string(),
            ));
        }
    }
    let mut pending = std::mem::take(&mut batch.pending);
    for subagent_id in std::mem::take(&mut batch.order) {
        let Some(pending) = pending.remove(&subagent_id) else {
            continue;
        };
        let Some(open) = task.histories.get_mut(&subagent_id) else {
            continue;
        };
        let history_dir = root.join(&subagent_id);
        let writes = pending.writes.clone();
        let persisted = match history::persist(&history_dir, open, pending) {
            Ok(persisted) => persisted,
            Err(error) => {
                log_failure(task_id, Some(&subagent_id), "history", &error);
                task.histories.remove(&subagent_id);
                if let Some(record) = task
                    .catalog
                    .entries
                    .iter_mut()
                    .find(|entry| entry.subagent_id == subagent_id)
                {
                    record.history_available = false;
                    batch.catalog_persist = true;
                }
                for index in writes {
                    outcomes[index] = Err(error.clone());
                }
                continue;
            }
        };
        let Some(persisted) = persisted else {
            continue;
        };
        if let Some(record) = task
            .catalog
            .entries
            .iter_mut()
            .find(|entry| entry.subagent_id == subagent_id)
        {
            record.history_revision = persisted.version;
        }
        batch.revisions.push(CommittedSubagentRevision {
            subagent_id: subagent_id.clone(),
            revision: persisted.version,
            changes: persisted.changes,
            plan: persisted.plan,
        });
        let frame_count = open.stats.delta_frames();
        match history::compact_if_due(&history_dir, open) {
            Ok(true) => compacted += 1,
            Ok(false) => {}
            Err(error) => {
                // The committed frames stay readable; which log the disk holds
                // after a failed publication is known only to the disk.
                crate::logging::warn(
                    "subagent_log_compaction_failed",
                    serde_json::json!({
                        "task_id": task_id,
                        "subagent_id": subagent_id,
                        "delta_frame_count": frame_count,
                        "error_kind": error.reason(),
                    }),
                );
                task.histories.remove(&subagent_id);
            }
        }
    }
    compacted
}

fn bump_catalog(revision: &mut u64, batch: &mut BatchState, persist: bool) {
    *revision = revision.saturating_add(1);
    batch.catalog_changed = true;
    batch.catalog_persist |= persist;
}

fn is_terminal(status: SubagentStatusRecord) -> bool {
    !matches!(
        status,
        SubagentStatusRecord::WaitingForActivity | SubagentStatusRecord::Running
    )
}

fn log_failure(task_id: &str, subagent_id: Option<&str>, file: &str, error: &RuntimeError) {
    crate::logging::warn(
        "subagent_write_failed",
        serde_json::json!({
            "task_id": task_id,
            "subagent_id": subagent_id,
            "file": file,
            "error_kind": error.reason(),
        }),
    );
}

fn log_open_failure(task_id: &str, subagent_id: &str, format: &str, error: &RuntimeError) {
    crate::logging::warn(
        "subagent_history_open_failed",
        serde_json::json!({
            "task_id": task_id,
            "subagent_id": subagent_id,
            "format": format,
            "error_kind": error.reason(),
        }),
    );
}

#[cfg(test)]
#[path = "state_tests.rs"]
mod tests;
