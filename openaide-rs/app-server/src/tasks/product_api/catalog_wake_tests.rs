//! Which history refreshes may start a stopped Agent, and what a skipped Agent means.

use super::*;
use crate::agent::AgentProcessRun;
use std::collections::HashSet;

const PAGE: usize = 10;
/// More than any bounded window a listing stops at.
const HISTORY: usize = 45;

/// Agents whose processes stop whenever a test says so and start when a listing may wake
/// them. Each reports `history` sessions, a page at a time.
struct SleepyAgents {
    running: Mutex<HashSet<String>>,
    /// Agents a listing had to start.
    woken: Mutex<Vec<String>>,
    /// The Agent of each answered page.
    pages: Mutex<Vec<String>>,
    history: AtomicUsize,
    /// The Agent's process ends after this many pages; zero means never.
    pages_until_stop: AtomicUsize,
    /// While closed, each listing waits; the sender learns that it arrived.
    gate: (Mutex<bool>, std::sync::Condvar),
    entered: std::sync::mpsc::Sender<()>,
}

impl SleepyAgents {
    fn stop_all(&self) {
        self.running.lock().unwrap().clear();
    }

    fn start(&self, agent_id: &str) {
        self.running.lock().unwrap().insert(agent_id.to_string());
    }

    fn take_woken(&self) -> Vec<String> {
        std::mem::take(&mut *self.woken.lock().unwrap())
    }

    fn take_listed(&self) -> HashSet<String> {
        std::mem::take(&mut *self.pages.lock().unwrap())
            .into_iter()
            .collect()
    }

    fn set_gate(&self, open: bool) {
        *self.gate.0.lock().unwrap() = open;
        self.gate.1.notify_all();
    }
}

impl AgentRuntime for SleepyAgents {
    fn process_run(&self, agent_id: &str) -> AgentProcessRun {
        if self.running.lock().unwrap().contains(agent_id) {
            AgentProcessRun::Running("run".to_string())
        } else {
            AgentProcessRun::Stopped
        }
    }

    fn list_sessions(
        &self,
        request: AgentListSessionsRequest,
    ) -> Result<AgentListSessionsResult, RuntimeError> {
        let _ = self.entered.send(());
        drop(
            self.gate
                .1
                .wait_while(self.gate.0.lock().unwrap(), |open| !*open)
                .unwrap(),
        );
        if !self.running.lock().unwrap().contains(&request.agent_id) {
            if !request.wakes_agent {
                return Err(RuntimeError::AgentStopped(request.agent_id));
            }
            self.start(&request.agent_id);
            self.woken.lock().unwrap().push(request.agent_id.clone());
        }
        self.pages.lock().unwrap().push(request.agent_id.clone());
        let history = self.history.load(Ordering::SeqCst);
        let first = request
            .cursor
            .as_deref()
            .map_or(0, |cursor| cursor.parse::<usize>().unwrap());
        let end = history.min(first + PAGE);
        if self.pages_until_stop.load(Ordering::SeqCst) > 0
            && self.pages_until_stop.fetch_sub(1, Ordering::SeqCst) == 1
        {
            self.running.lock().unwrap().remove(&request.agent_id);
        }
        Ok(AgentListSessionsResult {
            agent_id: request.agent_id.clone(),
            sessions: (first..end)
                .map(|index| AgentListedSession {
                    session_id: format!("{}-{index}", request.agent_id),
                    cwd: request.cwd.clone().unwrap(),
                    title: None,
                    last_activity: None,
                    updated_at: None,
                })
                .collect(),
            next_cursor: (end < history).then(|| end.to_string()),
        })
    }

    fn start_session(&self, _request: AgentSessionStart) -> Result<AgentSession, RuntimeError> {
        unreachable!("history discovery must not start sessions")
    }

    fn prompt(
        &self,
        _prompt: AgentPrompt,
        _sink: Arc<dyn AgentEventSink>,
    ) -> Result<crate::agent::AgentPromptOutcome, RuntimeError> {
        unreachable!("history discovery must not prompt")
    }
}

struct Fixture {
    api: TaskProductApi,
    agents: Arc<SleepyAgents>,
    entered: std::sync::mpsc::Receiver<()>,
    project_id: ProjectId,
    _temp: tempfile::TempDir,
}

impl Fixture {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let store = Store::open(temp.path().join("state")).unwrap();
        let workspace = temp.path().join("workspace");
        let record = task_record("task-1", workspace.to_str().unwrap());
        store.write_task(&record).unwrap();
        let (entered_tx, entered) = std::sync::mpsc::channel();
        let agents = Arc::new(SleepyAgents {
            running: Mutex::default(),
            woken: Mutex::default(),
            pages: Mutex::default(),
            history: AtomicUsize::new(HISTORY),
            pages_until_stop: AtomicUsize::new(0),
            gate: (Mutex::new(true), std::sync::Condvar::new()),
            entered: entered_tx,
        });
        let notifier = TaskUpdateNotifier::disabled();
        let api = TaskProductApi::new(
            store.clone(),
            Arc::new(StorageProjectResolver::new(store)),
            AgentRegistry::default_built_ins(),
            agents.clone(),
            notifier,
        )
        .unwrap();
        api.demand_every_project_for_test(20);
        Self {
            api,
            agents,
            entered,
            project_id: project_id_for_workspace(&record.workspace_root),
            _temp: temp,
        }
    }

    fn used_now(&self) {
        let now = crate::time::activity_millis(&crate::time::now_string()).unwrap();
        self.api.mark_task_used_at_for_test("task-1", now).unwrap();
    }

    fn refresh(&self, requester: NativeCatalogRefreshRequester) {
        self.api.request_native_session_catalog_refresh(requester);
        wait_until(|| !self.api.native_catalog_refresh.is_running());
    }

    fn saved_rows(&self) -> usize {
        self.api
            .native_session_catalog()
            .project(self.project_id.as_str())
            .len()
    }
}

use NativeCatalogRefreshRequester::{AgentsReady, ClientRefresh, NavigationSubscribed, Periodic};

#[test]
fn unused_and_long_idle_agents_stay_stopped_even_on_refresh() {
    let f = Fixture::new();
    for cause in [NavigationSubscribed, ClientRefresh, AgentsReady, Periodic] {
        f.refresh(cause);
        assert!(f.agents.take_woken().is_empty());
        assert!(f.agents.take_listed().is_empty());
    }
}

#[test]
fn startup_and_explicit_refresh_wake_recent_agents_only() {
    let f = Fixture::new();
    f.used_now();
    f.refresh(NavigationSubscribed);
    assert_eq!(f.agents.take_woken(), ["codex"]);
    assert_eq!(f.saved_rows(), 20);
    f.agents.stop_all();
    for cause in [NavigationSubscribed, AgentsReady, Periodic] {
        f.refresh(cause);
        assert!(f.agents.take_woken().is_empty());
        assert_eq!(f.saved_rows(), 20);
        let state = f
            .api
            .native_session_catalog()
            .discovery()
            .project(f.project_id.as_str());
        assert!(!state.failed);
        assert!(state.undiscovered);
    }
    f.refresh(ClientRefresh);
    assert_eq!(f.agents.take_woken(), ["codex"]);
}

#[test]
fn periodic_lists_only_running_agents_and_a_mid_page_exit_is_not_absence() {
    let f = Fixture::new();
    f.agents.start("opencode");
    f.refresh(Periodic);
    assert_eq!(
        f.agents.take_listed(),
        HashSet::from(["opencode".to_string()])
    );
    assert_eq!(f.saved_rows(), 20);
    f.agents.pages_until_stop.store(1, Ordering::SeqCst);
    f.refresh(Periodic);
    assert!(f.agents.take_woken().is_empty());
    assert_eq!(f.saved_rows(), 20);
    let state = f
        .api
        .native_session_catalog()
        .discovery()
        .project(f.project_id.as_str());
    assert!(!state.failed);
    assert!(state.undiscovered);
}

#[test]
fn a_passive_request_cannot_replace_a_queued_explicit_refresh() {
    let f = Fixture::new();
    f.used_now();
    f.agents.start("opencode");
    f.agents.set_gate(false);
    f.api.request_native_session_catalog_refresh(Periodic);
    f.entered.recv_timeout(crate::test_sync::WATCHDOG).unwrap();
    f.api.request_native_session_catalog_refresh(ClientRefresh);
    f.api.request_native_session_catalog_refresh(AgentsReady);
    f.agents.set_gate(true);
    wait_until(|| !f.api.native_catalog_refresh.is_running());
    assert_eq!(f.agents.take_woken(), ["codex"]);
}

#[test]
fn a_quick_restart_skips_startup_wakes_but_still_allows_refresh() {
    let mut f = Fixture::new();
    f.used_now();
    f.refresh(NavigationSubscribed);
    assert_eq!(f.agents.take_woken(), ["codex"]);
    f.agents.stop_all();
    // A new coordinator loses all in-memory startup state but shares the store.
    f.api.native_catalog_refresh = Default::default();
    f.refresh(NavigationSubscribed);
    assert!(f.agents.take_woken().is_empty());
    f.refresh(ClientRefresh);
    assert_eq!(f.agents.take_woken(), ["codex"]);
}

#[test]
fn granting_retention_grace_does_not_count_as_using_an_agent() {
    let f = Fixture::new();
    let now = crate::time::activity_millis(&crate::time::now_string()).unwrap();
    f.api.run_storage_maintenance_at(now).unwrap();
    f.refresh(NavigationSubscribed);
    assert!(f.agents.take_woken().is_empty());
    f.used_now();
    f.refresh(ClientRefresh);
    assert_eq!(f.agents.take_woken(), ["codex"]);
}
