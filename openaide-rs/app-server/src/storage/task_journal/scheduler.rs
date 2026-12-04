use std::collections::{HashMap, VecDeque};
use std::sync::mpsc;
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};

use crate::protocol::errors::RuntimeError;

use super::model::{CommitBoundary, CommittedTaskBatch, TaskWrite};

#[cfg(test)]
#[path = "scheduler_tests.rs"]
mod tests;

// Stream deltas vary widely in size, so admission bounds retained payload bytes
// rather than write count. One noisy Task can consume at most a quarter.
const GLOBAL_STREAM_BYTE_CAPACITY: usize = 8 * 1024 * 1024;
pub(super) const PER_TASK_STREAM_BYTE_CAPACITY: usize = 2 * 1024 * 1024;
const CONTROL_CAPACITY: usize = 64;
const MAX_BATCH_AGE: Duration = Duration::from_millis(32);
const MAX_BATCH_BYTES: usize = 64 * 1024;
const MAX_BATCH_OPERATIONS: usize = 256;

pub(super) struct QueuedWrite {
    pub write: TaskWrite,
    pub reply: mpsc::Sender<Result<CommittedTaskBatch, RuntimeError>>,
    admitted_at: Instant,
}

impl QueuedWrite {
    /// How long the write has waited since admission, including the batching window.
    pub(super) fn queued_for(&self) -> Duration {
        self.admitted_at.elapsed()
    }

    /// A write the worker commits itself, outside the scheduler's queue. Nobody
    /// waits on its reply.
    pub(super) fn local(write: TaskWrite) -> Self {
        let (reply, _receiver) = mpsc::channel();
        Self {
            write,
            reply,
            admitted_at: Instant::now(),
        }
    }
}

#[derive(Default)]
struct PendingTask {
    writes: VecDeque<QueuedWrite>,
    queued_bytes: usize,
    queued_operations: usize,
    stream_bytes: usize,
    control_writes: usize,
}

#[derive(Default)]
struct SchedulerState {
    pending: HashMap<String, PendingTask>,
    ready: VecDeque<String>,
    global_stream_bytes: usize,
    global_control_writes: usize,
    peak_global_stream_bytes: usize,
    peak_task_stream_bytes: usize,
    reset_reply: Option<mpsc::Sender<Result<(), RuntimeError>>>,
    resetting: bool,
    purge_reply: Option<(String, mpsc::Sender<Result<(), RuntimeError>>)>,
    purging: bool,
    shutdown_reply: Option<mpsc::Sender<()>>,
    closed: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct SchedulerMetrics {
    pub peak_global_stream_bytes: usize,
    pub peak_task_stream_bytes: usize,
}

/// Bounded fair admission shared by callers and the one physical writer.
/// Control capacity is independent, so a data flood cannot starve barriers.
pub(super) struct Scheduler {
    state: Mutex<SchedulerState>,
    changed: Condvar,
}

pub(super) enum NextWork {
    Batch {
        task_id: String,
        writes: Vec<QueuedWrite>,
    },
    Reset(mpsc::Sender<Result<(), RuntimeError>>),
    Purge {
        task_id: String,
        reply: mpsc::Sender<Result<(), RuntimeError>>,
    },
    Shutdown(mpsc::Sender<()>),
    Closed,
}

impl Scheduler {
    pub fn new() -> Self {
        Self {
            state: Mutex::new(SchedulerState::default()),
            changed: Condvar::new(),
        }
    }

    pub fn admit(
        &self,
        write: TaskWrite,
        reply: mpsc::Sender<Result<CommittedTaskBatch, RuntimeError>>,
    ) -> Result<(), RuntimeError> {
        validate_write_size(&write)?;
        let mut state = self.state.lock().expect("Task scheduler poisoned");
        while !state.closed
            && state.shutdown_reply.is_none()
            && (has_pending_exclusive_control(&state) || !has_capacity(&state, &write))
        {
            state = self.changed.wait(state).expect("Task scheduler poisoned");
        }
        if state.closed || state.shutdown_reply.is_some() {
            return Err(RuntimeError::Storage(
                "Task journal worker is unavailable".to_string(),
            ));
        }
        enqueue(&mut state, write, reply);
        self.changed.notify_one();
        Ok(())
    }

    /// Attempts admission without waiting. The caller retains ownership of a
    /// full-lane write so it can release unrelated locks before backpressure.
    pub fn try_admit(
        &self,
        write: TaskWrite,
        reply: mpsc::Sender<Result<CommittedTaskBatch, RuntimeError>>,
    ) -> Result<Option<TaskWrite>, RuntimeError> {
        validate_write_size(&write)?;
        let mut state = self.state.lock().expect("Task scheduler poisoned");
        if state.closed || state.shutdown_reply.is_some() {
            return Err(RuntimeError::Storage(
                "Task journal worker is unavailable".to_string(),
            ));
        }
        if has_pending_exclusive_control(&state) || !has_capacity(&state, &write) {
            return Ok(Some(write));
        }
        enqueue(&mut state, write, reply);
        self.changed.notify_one();
        Ok(None)
    }

    /// Waits only for an admission opportunity; callers must retry because a
    /// competing stream can consume capacity before they reacquire ownership.
    pub fn wait_for_capacity(&self, write: &TaskWrite) -> Result<(), RuntimeError> {
        let mut state = self.state.lock().expect("Task scheduler poisoned");
        while !state.closed
            && state.shutdown_reply.is_none()
            && (has_pending_exclusive_control(&state) || !has_capacity(&state, write))
        {
            state = self.changed.wait(state).expect("Task scheduler poisoned");
        }
        if state.closed || state.shutdown_reply.is_some() {
            return Err(RuntimeError::Storage(
                "Task journal worker is unavailable".to_string(),
            ));
        }
        Ok(())
    }

    pub fn request_shutdown(&self, reply: mpsc::Sender<()>) -> Result<(), RuntimeError> {
        let mut state = self.state.lock().expect("Task scheduler poisoned");
        if state.closed || state.shutdown_reply.is_some() {
            return Err(RuntimeError::Storage(
                "Task journal worker is unavailable".to_string(),
            ));
        }
        state.shutdown_reply = Some(reply);
        self.changed.notify_all();
        Ok(())
    }

    pub fn request_reset(
        &self,
        reply: mpsc::Sender<Result<(), RuntimeError>>,
    ) -> Result<(), RuntimeError> {
        let mut state = self.state.lock().expect("Task scheduler poisoned");
        if state.closed
            || state.shutdown_reply.is_some()
            || state.reset_reply.is_some()
            || state.resetting
            || state.purge_reply.is_some()
            || state.purging
        {
            return Err(RuntimeError::Storage(
                "Task journal worker is unavailable".to_string(),
            ));
        }
        state.reset_reply = Some(reply);
        self.changed.notify_all();
        Ok(())
    }

    pub fn finish_reset(&self) {
        let mut state = self.state.lock().expect("Task scheduler poisoned");
        state.resetting = false;
        self.changed.notify_all();
    }

    pub fn request_purge(
        &self,
        task_id: String,
        reply: mpsc::Sender<Result<(), RuntimeError>>,
    ) -> Result<(), RuntimeError> {
        let mut state = self.state.lock().expect("Task scheduler poisoned");
        if state.closed
            || state.shutdown_reply.is_some()
            || state.reset_reply.is_some()
            || state.resetting
            || state.purge_reply.is_some()
            || state.purging
        {
            return Err(RuntimeError::Storage(
                "Task journal worker is unavailable".to_string(),
            ));
        }
        state.purge_reply = Some((task_id, reply));
        self.changed.notify_all();
        Ok(())
    }

    pub fn finish_purge(&self) {
        let mut state = self.state.lock().expect("Task scheduler poisoned");
        state.purging = false;
        self.changed.notify_all();
    }

    pub fn close(&self) {
        let mut state = self.state.lock().expect("Task scheduler poisoned");
        state.closed = true;
        self.changed.notify_all();
    }

    /// Closes root-wide admission and resolves every queued receipt after the
    /// sole writer dies. This prevents callers from waiting forever on work
    /// that no thread can make durable.
    pub fn fail_all(&self, message: &str) {
        // Root-fatal cleanup must still run when a panic poisoned the scheduler
        // lock; the state is no longer used for normal scheduling afterward.
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        state.closed = true;
        for queued in state
            .pending
            .values_mut()
            .flat_map(|task| task.writes.drain(..))
        {
            let _ = queued
                .reply
                .send(Err(RuntimeError::Storage(message.to_string())));
        }
        state.pending.clear();
        state.ready.clear();
        state.global_stream_bytes = 0;
        state.global_control_writes = 0;
        if let Some(reply) = state.shutdown_reply.take() {
            let _ = reply.send(());
        }
        if let Some(reply) = state.reset_reply.take() {
            let _ = reply.send(Err(RuntimeError::Storage(message.to_string())));
        }
        if let Some((_, reply)) = state.purge_reply.take() {
            let _ = reply.send(Err(RuntimeError::Storage(message.to_string())));
        }
        self.changed.notify_all();
    }

    /// Returns high-water marks since this scheduler opened. These retained-byte
    /// measurements make overload benchmarks and production diagnostics honest.
    pub fn metrics(&self) -> SchedulerMetrics {
        let state = self.state.lock().expect("Task scheduler poisoned");
        SchedulerMetrics {
            peak_global_stream_bytes: state.peak_global_stream_bytes,
            peak_task_stream_bytes: state.peak_task_stream_bytes,
        }
    }

    pub fn next(&self) -> NextWork {
        let mut state = self.state.lock().expect("Task scheduler poisoned");
        loop {
            if let Some(task_id) = state.ready.front().cloned() {
                if should_wait_for_batch(&state, &task_id) {
                    let admitted_at = state.pending[&task_id]
                        .writes
                        .front()
                        .expect("ready Task has queued write")
                        .admitted_at;
                    let remaining = MAX_BATCH_AGE.saturating_sub(admitted_at.elapsed());
                    if !remaining.is_zero() {
                        let (next_state, timeout) = self
                            .changed
                            .wait_timeout(state, remaining)
                            .expect("Task scheduler poisoned");
                        state = next_state;
                        if !timeout.timed_out() {
                            continue;
                        }
                    }
                }
                let task_id = state.ready.pop_front().expect("front checked above");
                let writes = take_batch(&mut state, &task_id);
                self.changed.notify_all();
                return NextWork::Batch { task_id, writes };
            }
            if let Some(reply) = state.reset_reply.take() {
                state.resetting = true;
                return NextWork::Reset(reply);
            }
            if let Some((task_id, reply)) = state.purge_reply.take() {
                state.purging = true;
                return NextWork::Purge { task_id, reply };
            }
            if !state.resetting && !state.purging {
                if let Some(reply) = state.shutdown_reply.take() {
                    state.closed = true;
                    self.changed.notify_all();
                    return NextWork::Shutdown(reply);
                }
            }
            if state.closed {
                return NextWork::Closed;
            }
            state = self.changed.wait(state).expect("Task scheduler poisoned");
        }
    }
}

fn has_pending_exclusive_control(state: &SchedulerState) -> bool {
    state.reset_reply.is_some() || state.resetting || state.purge_reply.is_some() || state.purging
}

fn validate_write_size(write: &TaskWrite) -> Result<(), RuntimeError> {
    if matches!(
        write.boundary,
        CommitBoundary::Stream | CommitBoundary::TextStream
    ) && write.estimated_bytes() > PER_TASK_STREAM_BYTE_CAPACITY
    {
        return Err(RuntimeError::Storage(
            "Task journal stream write exceeds admission capacity".to_string(),
        ));
    }
    Ok(())
}

fn has_capacity(state: &SchedulerState, write: &TaskWrite) -> bool {
    match write.boundary {
        CommitBoundary::Stream | CommitBoundary::TextStream => {
            let write_bytes = write.estimated_bytes();
            let task_bytes = state
                .pending
                .get(&write.task_id)
                .map_or(0, |task| task.stream_bytes);
            write_bytes <= GLOBAL_STREAM_BYTE_CAPACITY.saturating_sub(state.global_stream_bytes)
                && write_bytes <= PER_TASK_STREAM_BYTE_CAPACITY.saturating_sub(task_bytes)
        }
        CommitBoundary::TextBarrier | CommitBoundary::Barrier => {
            state.global_control_writes < CONTROL_CAPACITY
        }
    }
}

fn enqueue(
    state: &mut SchedulerState,
    write: TaskWrite,
    reply: mpsc::Sender<Result<CommittedTaskBatch, RuntimeError>>,
) {
    let task_id = write.task_id.clone();
    let is_new = !state.pending.contains_key(&task_id);
    let boundary = write.boundary;
    let write_bytes = write.estimated_bytes();
    let entry = state.pending.entry(task_id.clone()).or_default();
    entry.queued_bytes = entry.queued_bytes.saturating_add(write_bytes);
    entry.queued_operations = entry
        .queued_operations
        .saturating_add(write.operation_count());
    match boundary {
        CommitBoundary::Stream | CommitBoundary::TextStream => {
            entry.stream_bytes += write_bytes;
            state.global_stream_bytes += write_bytes;
            state.peak_global_stream_bytes = state
                .peak_global_stream_bytes
                .max(state.global_stream_bytes);
            state.peak_task_stream_bytes = state.peak_task_stream_bytes.max(entry.stream_bytes);
        }
        CommitBoundary::TextBarrier | CommitBoundary::Barrier => {
            entry.control_writes += 1;
            state.global_control_writes += 1;
        }
    }
    entry.writes.push_back(QueuedWrite {
        write,
        reply,
        admitted_at: Instant::now(),
    });
    if is_new {
        state.ready.push_back(task_id);
    }
}

fn should_wait_for_batch(state: &SchedulerState, task_id: &str) -> bool {
    let task = &state.pending[task_id];
    state.ready.len() == 1
        && state.shutdown_reply.is_none()
        && task.control_writes == 0
        && task.queued_bytes < MAX_BATCH_BYTES
        && task.queued_operations < MAX_BATCH_OPERATIONS
}

fn take_batch(state: &mut SchedulerState, task_id: &str) -> Vec<QueuedWrite> {
    let first_control = state.pending.get(task_id).and_then(first_control_boundary);
    if first_control == Some(CommitBoundary::TextBarrier) {
        return take_text_barrier_batch(state, task_id);
    }

    let task = state
        .pending
        .get_mut(task_id)
        .expect("ready Task has pending queue");
    let mut batch = Vec::new();
    let mut bytes = 0;
    let mut operations = 0;
    while let Some(front) = task.writes.front() {
        let next_bytes = front.write.estimated_bytes();
        let next_operations = front.write.operation_count();
        // A batch holds only Task writes or only Subagent writes, so each kind
        // commits through its own path in queue order.
        if batch.first().is_some_and(|first: &QueuedWrite| {
            first.write.is_subagent() != front.write.is_subagent()
        }) {
            break;
        }
        if !batch.is_empty()
            && (bytes + next_bytes > MAX_BATCH_BYTES
                || operations + next_operations > MAX_BATCH_OPERATIONS)
        {
            break;
        }
        let queued = task.writes.pop_front().expect("front checked above");
        task.queued_bytes = task.queued_bytes.saturating_sub(next_bytes);
        task.queued_operations = task.queued_operations.saturating_sub(next_operations);
        bytes += next_bytes;
        operations += next_operations;
        match queued.write.boundary {
            CommitBoundary::Stream | CommitBoundary::TextStream => {
                task.stream_bytes -= next_bytes;
                state.global_stream_bytes -= next_bytes;
            }
            CommitBoundary::TextBarrier | CommitBoundary::Barrier => {
                task.control_writes -= 1;
                state.global_control_writes -= 1;
            }
        }
        let boundary = queued.write.boundary;
        batch.push(queued);
        if matches!(
            boundary,
            CommitBoundary::TextBarrier | CommitBoundary::Barrier
        ) {
            break;
        }
    }
    if task.writes.is_empty() {
        state.pending.remove(task_id);
    } else {
        state.ready.push_back(task_id.to_string());
    }
    batch
}

fn first_control_boundary(task: &PendingTask) -> Option<CommitBoundary> {
    task.writes
        .iter()
        .find_map(|queued| match queued.write.boundary {
            CommitBoundary::Stream | CommitBoundary::TextStream => None,
            boundary => Some(boundary),
        })
}

/// Removes a text-only barrier and the earlier text writes while retaining
/// streamed Tool output in its original queue. Agent text and Tool artifacts
/// have independent publication owners, so flushing one must not split the
/// other from a following structured Tool mutation.
fn take_text_barrier_batch(state: &mut SchedulerState, task_id: &str) -> Vec<QueuedWrite> {
    let mut selected = Vec::new();
    let mut retained = VecDeque::new();
    let mut selected_bytes = 0usize;
    let mut selected_operations = 0usize;
    let mut barrier_seen = false;
    let mut limits_reached = false;

    let task = state
        .pending
        .get_mut(task_id)
        .expect("ready Task has pending queue");
    let mut queued = std::mem::take(&mut task.writes);
    while let Some(write) = queued.pop_front() {
        if barrier_seen || limits_reached {
            retained.push_back(write);
            continue;
        }
        match write.write.boundary {
            CommitBoundary::TextStream => {
                let next_bytes = write.write.estimated_bytes();
                let next_operations = write.write.operation_count();
                if !selected.is_empty()
                    && (selected_bytes + next_bytes > MAX_BATCH_BYTES
                        || selected_operations + next_operations > MAX_BATCH_OPERATIONS)
                {
                    limits_reached = true;
                    retained.push_back(write);
                    continue;
                }
                selected_bytes += next_bytes;
                selected_operations += next_operations;
                selected.push(write);
            }
            CommitBoundary::TextBarrier => {
                barrier_seen = true;
                selected.push(write);
            }
            CommitBoundary::Stream | CommitBoundary::Barrier => retained.push_back(write),
        }
    }
    task.writes = retained;

    for write in &selected {
        let bytes = write.write.estimated_bytes();
        let operations = write.write.operation_count();
        task.queued_bytes = task.queued_bytes.saturating_sub(bytes);
        task.queued_operations = task.queued_operations.saturating_sub(operations);
        match write.write.boundary {
            CommitBoundary::Stream | CommitBoundary::TextStream => {
                task.stream_bytes = task.stream_bytes.saturating_sub(bytes);
                state.global_stream_bytes = state.global_stream_bytes.saturating_sub(bytes);
            }
            CommitBoundary::TextBarrier | CommitBoundary::Barrier => {
                task.control_writes = task.control_writes.saturating_sub(1);
                state.global_control_writes = state.global_control_writes.saturating_sub(1);
            }
        }
    }

    if task.writes.is_empty() {
        state.pending.remove(task_id);
    } else {
        state.ready.push_back(task_id.to_string());
    }
    selected
}
