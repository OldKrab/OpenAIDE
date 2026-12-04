use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::path::Path;

use crate::protocol::errors::RuntimeError;

use super::artifact_path;
use super::check_marker::{self, Mismatch};
use crate::storage::task_journal::frame::{self, FaultInjector, ReplayedFrames};
use crate::storage::task_journal::model::{ArtifactFrame, ArtifactOperation, CompactionMode};

const SUPERSEDED_FRAME_THRESHOLD: usize = 128;
const BYTE_RATIO: u64 = 2;
const MIN_RECLAIM_BYTES: u64 = 1024 * 1024;

/// Artifacts each Task wrote since its last compaction check. An artifact's verdict can only
/// change when it is written, so a later check reads just these instead of every file the Task
/// ever produced. A Task enters this the first time this process checks it or writes one of its
/// artifacts; the marker its last check left says whether an earlier process wrote anything
/// after that check, and only then does the next check read every artifact.
#[derive(Default)]
pub(in crate::storage::task_journal) struct ArtifactsWrittenSinceCheck {
    tasks: HashMap<String, WrittenSinceCheck>,
}

enum WrittenSinceCheck {
    Known(BTreeSet<String>),
    /// What an earlier process wrote is unknown, so the next check reads every artifact.
    Unknown(Mismatch),
}

/// The artifacts a check reads: `written` narrows them, and `None` reads every one, for
/// `full_check_reason`.
pub(in crate::storage::task_journal) struct CheckScope {
    pub written: Option<BTreeSet<String>>,
    pub full_check_reason: Option<&'static str>,
}

impl ArtifactsWrittenSinceCheck {
    /// Starts tracking a Task from its marker. `committed_heads` must be the heads before this
    /// process writes any of the Task's artifacts, so writers call this before their first one.
    pub fn resume(
        &mut self,
        tasks_root: &Path,
        task_id: &str,
        committed_heads: &HashMap<String, u64>,
    ) {
        if self.tasks.contains_key(task_id) {
            return;
        }
        let state = match check_marker::compare(tasks_root, task_id, committed_heads) {
            Ok(()) => WrittenSinceCheck::Known(BTreeSet::new()),
            Err(mismatch) => WrittenSinceCheck::Unknown(mismatch),
        };
        self.tasks.insert(task_id.to_string(), state);
    }

    /// A write to a Task with unknown history needs no record: its next check reads them all.
    pub fn record_write(&mut self, task_id: &str, artifact_id: &str) {
        if let Some(WrittenSinceCheck::Known(written)) = self.tasks.get_mut(task_id) {
            written.insert(artifact_id.to_string());
        }
    }

    pub fn scope(&self, task_id: &str, mode: CompactionMode) -> CheckScope {
        let (written, full_check_reason) = match self.tasks.get(task_id) {
            _ if mode == CompactionMode::Force => (None, Some("forced")),
            Some(WrittenSinceCheck::Known(written)) => (Some(written.clone()), None),
            Some(WrittenSinceCheck::Unknown(mismatch)) => (None, Some(mismatch.as_str())),
            None => (None, Some("untracked")),
        };
        CheckScope {
            written,
            full_check_reason,
        }
    }

    /// Records a successful check of every artifact at `committed_heads`. A check that read
    /// nothing leaves the marker alone: it already matches these heads.
    pub fn mark_checked(
        &mut self,
        tasks_root: &Path,
        task_id: &str,
        committed_heads: &HashMap<String, u64>,
        scope: &CheckScope,
    ) {
        if scope
            .written
            .as_ref()
            .is_none_or(|written| !written.is_empty())
        {
            check_marker::record(tasks_root, task_id, committed_heads);
        }
        self.tasks.insert(
            task_id.to_string(),
            WrittenSinceCheck::Known(BTreeSet::new()),
        );
    }

    pub fn remove(&mut self, task_id: &str) {
        self.tasks.remove(task_id);
    }

    pub fn clear(&mut self) {
        self.tasks.clear();
    }
}

#[derive(Default)]
pub(in crate::storage::task_journal) struct ArtifactCompactionOutcome {
    pub checked_files: usize,
    pub compacted_files: usize,
    pub removed_replacements: usize,
    pub reclaimed_bytes: u64,
}

/// Rewrites each candidate artifact with the same frame sequence while dropping
/// only structured replacements fully superseded by its final replacement.
/// `written` narrows the candidates; `None` checks every committed artifact.
pub(in crate::storage::task_journal) fn compact_artifacts(
    tasks_root: &Path,
    task_id: &str,
    artifact_heads: &HashMap<String, u64>,
    written: Option<&BTreeSet<String>>,
    mode: CompactionMode,
    faults: &FaultInjector,
) -> Result<ArtifactCompactionOutcome, RuntimeError> {
    let mut artifacts = artifact_heads
        .iter()
        .filter(|(artifact_id, _)| written.is_none_or(|written| written.contains(*artifact_id)))
        .collect::<Vec<_>>();
    artifacts.sort_by(|left, right| left.0.cmp(right.0));
    let mut outcome = ArtifactCompactionOutcome::default();
    for (artifact_id, committed_head) in artifacts {
        outcome.checked_files += 1;
        let compacted = compact_one(
            tasks_root,
            task_id,
            artifact_id,
            *committed_head,
            mode,
            faults,
        )?;
        if let Some((removed_replacements, reclaimed_bytes)) = compacted {
            outcome.compacted_files += 1;
            outcome.removed_replacements += removed_replacements;
            outcome.reclaimed_bytes = outcome.reclaimed_bytes.saturating_add(reclaimed_bytes);
        }
    }
    Ok(outcome)
}

fn compact_one(
    tasks_root: &Path,
    task_id: &str,
    artifact_id: &str,
    committed_head: u64,
    mode: CompactionMode,
    faults: &FaultInjector,
) -> Result<Option<(usize, u64)>, RuntimeError> {
    if committed_head == 0 || mode == CompactionMode::None {
        return Ok(None);
    }
    let path = artifact_path(tasks_root, task_id, artifact_id)?;
    if !path.try_exists()? {
        // Only a pack record: one frame, nothing superseded, and a pack is never rewritten.
        return Ok(None);
    }
    let replayed: ReplayedFrames<ArtifactFrame> = frame::replay(&path)?;
    let committed_frames = usize::try_from(committed_head)
        .map_err(|_| RuntimeError::Storage("Tool artifact head exceeds memory".to_string()))?;
    if replayed.frames.len() < committed_frames {
        return Err(RuntimeError::Storage(format!(
            "Tool artifact {artifact_id} ends before committed sequence {committed_head}"
        )));
    }

    let physical_bytes = fs::metadata(&path)?.len();
    let mut frames = replayed.frames;
    frames.truncate(committed_frames);
    let replacement_count = frames
        .iter()
        .flat_map(|frame| &frame.operations)
        .filter(|operation| matches!(operation, ArtifactOperation::ReplaceDetails { .. }))
        .count();
    let removed_replacements = replacement_count.saturating_sub(1);
    let mut replacement_index = 0;
    for frame in &mut frames {
        frame.operations.retain(|operation| {
            if matches!(operation, ArtifactOperation::ReplaceDetails { .. }) {
                replacement_index += 1;
                replacement_index == replacement_count
            } else {
                true
            }
        });
    }

    let compacted_bytes = frame::framed_file_len(&frames)?;
    let reclaimable_bytes = physical_bytes.saturating_sub(compacted_bytes);
    let worthwhile = match mode {
        CompactionMode::None => false,
        CompactionMode::Force => reclaimable_bytes > 0,
        CompactionMode::IfWorthwhile => {
            removed_replacements >= SUPERSEDED_FRAME_THRESHOLD
                || (physical_bytes >= compacted_bytes.saturating_mul(BYTE_RATIO)
                    && reclaimable_bytes >= MIN_RECLAIM_BYTES)
        }
    };
    if !worthwhile {
        return Ok(None);
    }

    frame::replace_frames_with_faults(&path, &frames, faults)?;
    Ok(Some((removed_replacements, reclaimable_bytes)))
}
