//! Which history refreshes may start a stopped Agent, and what a skipped Agent means.

use super::*;
use crate::agent::AgentProcessRun;
use openaide_app_server_protocol::snapshot::TaskNavigationRefreshState;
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
    updates: crate::task_events::TaskUpdateReceiver,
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
        let (notifier, updates) = TaskUpdateNotifier::channel();
        let api = TaskProductApi::new(
            store.clone(),
            Arc::new(StorageProjectResolver::new(store)),
            AgentRegistry::default_built_ins(),
            agents.clone(),
            notifier,
        )
        .unwrap();
        Self {
            api,
            agents,
            updates,
            entered,
            project_id: project_id_for_workspace(&record.workspace_root),
            _temp: temp,
        }
    }

    /// A fixture whose history was read completely and whose Agents stopped since.
    fn listed_then_stopped() -> Self {
        let fixture = Self::new();
        fixture.refresh(NativeCatalogRefreshRequester::ClientRefresh);
        fixture.agents.stop_all();
        fixture.agents.take_woken();
        fixture.agents.take_listed();
        fixture
    }

    fn refresh(&self, requester: NativeCatalogRefreshRequester) -> TaskNavigationRefreshState {
        self.api.request_native_session_catalog_refresh(requester);
        self.settled()
    }

    fn settled(&self) -> TaskNavigationRefreshState {
        loop {
            let update = self
                .updates
                .recv_timeout(crate::test_sync::WATCHDOG)
                .unwrap();
            if let TaskUpdateKind::NavigationRefreshStateChanged {
                refresh:
                    refresh @ (TaskNavigationRefreshState::Idle
                    | TaskNavigationRefreshState::Failed { .. }),
            } = update.kind
            {
                return refresh;
            }
        }
    }

    fn load_more(&self, target_row_count: usize) {
        self.api
            .request_native_session_catalog_load_more(self.project_id.as_str(), target_row_count);
        self.project_settled();
    }

    fn project_settled(&self) {
        crate::test_sync::wait_until("the Project listing to finish", || {
            !self
                .api
                .native_session_catalog()
                .project_refreshing(self.project_id.as_str())
        });
    }

    fn saved_rows(&self) -> usize {
        self.api
            .native_session_catalog()
            .project(self.project_id.as_str())
            .len()
    }
}

fn every_agent() -> HashSet<String> {
    BUILT_IN_AGENT_METADATA
        .iter()
        .map(|agent| agent.id.to_string())
        .collect()
}

#[test]
fn the_timer_lists_running_agents_and_leaves_stopped_ones_alone() {
    let fixture = Fixture::listed_then_stopped();
    let rows = fixture.saved_rows();
    fixture.agents.start("codex");

    let state = fixture.refresh(NativeCatalogRefreshRequester::Periodic);

    assert_eq!(state, TaskNavigationRefreshState::Idle);
    assert!(fixture.agents.take_woken().is_empty());
    assert_eq!(
        fixture.agents.take_listed(),
        HashSet::from(["codex".to_string()])
    );
    assert_eq!(fixture.saved_rows(), rows, "a skipped Agent keeps its rows");
}

#[test]
fn only_the_first_navigation_subscription_starts_stopped_agents() {
    let fixture = Fixture::new();
    fixture.refresh(NativeCatalogRefreshRequester::NavigationSubscribed);
    let woken: HashSet<_> = fixture.agents.take_woken().into_iter().collect();
    assert_eq!(woken, every_agent());

    fixture.agents.stop_all();
    fixture.refresh(NativeCatalogRefreshRequester::NavigationSubscribed);
    assert!(fixture.agents.take_woken().is_empty());
}

#[test]
fn an_agent_that_became_ready_does_not_start_the_others() {
    let fixture = Fixture::listed_then_stopped();
    fixture.agents.start("codex");

    fixture.refresh(NativeCatalogRefreshRequester::AgentsReady);

    assert!(fixture.agents.take_woken().is_empty());
    assert!(fixture.agents.take_listed().contains("codex"));
}

#[test]
fn refresh_starts_stopped_agents_and_saves_their_whole_history() {
    let fixture = Fixture::new();

    fixture.refresh(NativeCatalogRefreshRequester::ClientRefresh);

    assert_eq!(fixture.saved_rows(), HISTORY * every_agent().len());
    assert!(!fixture
        .api
        .native_session_catalog()
        .project_has_more(fixture.project_id.as_str()));
}

/// The run that follows a busy one answers everyone who asked meanwhile, so one caller that
/// may start Agents is enough.
#[test]
fn a_refresh_asked_for_during_a_timer_run_still_starts_stopped_agents() {
    let fixture = Fixture::listed_then_stopped();
    while fixture.entered.try_recv().is_ok() {}
    fixture.agents.set_gate(false);
    fixture
        .api
        .request_native_session_catalog_refresh(NativeCatalogRefreshRequester::Periodic);
    fixture
        .entered
        .recv_timeout(crate::test_sync::WATCHDOG)
        .unwrap();
    for requester in [
        NativeCatalogRefreshRequester::ClientRefresh,
        NativeCatalogRefreshRequester::AgentsReady,
    ] {
        fixture
            .api
            .request_native_session_catalog_refresh(requester);
    }
    fixture.agents.set_gate(true);
    fixture.settled();

    let woken: HashSet<_> = fixture.agents.take_woken().into_iter().collect();
    assert_eq!(woken, every_agent());
}

#[test]
fn show_more_lists_running_agents_only() {
    let fixture = Fixture::listed_then_stopped();
    // Any ordinary refresh makes the Project listable again.
    fixture.refresh(NativeCatalogRefreshRequester::Periodic);
    let rows = fixture.saved_rows();

    fixture.load_more(HISTORY * 2);

    assert!(fixture.agents.take_woken().is_empty());
    assert_eq!(fixture.saved_rows(), rows);
    assert!(
        !fixture
            .api
            .native_session_catalog()
            .project_has_more(fixture.project_id.as_str()),
        "asking again cannot find more while the Agents stay stopped"
    );

    // Skipping was no proof of a complete history: once running, the Agent is listed.
    fixture.agents.start("codex");
    fixture.load_more(HISTORY * 2);
    assert_eq!(
        fixture.agents.take_listed(),
        HashSet::from(["codex".to_string()])
    );
}

#[test]
fn adding_a_project_starts_stopped_agents_for_that_project() {
    let fixture = Fixture::new();

    fixture
        .api
        .request_added_project_native_session_catalog(fixture.project_id.as_str());
    fixture.project_settled();

    let woken: HashSet<_> = fixture.agents.take_woken().into_iter().collect();
    assert_eq!(woken, every_agent());
    assert_eq!(fixture.saved_rows(), HISTORY * every_agent().len());
}

#[test]
fn adding_a_project_during_its_show_more_still_starts_stopped_agents() {
    let fixture = Fixture::listed_then_stopped();
    fixture.refresh(NativeCatalogRefreshRequester::Periodic);
    while fixture.entered.try_recv().is_ok() {}
    fixture.agents.set_gate(false);
    fixture
        .api
        .request_native_session_catalog_load_more(fixture.project_id.as_str(), 20);
    fixture
        .entered
        .recv_timeout(crate::test_sync::WATCHDOG)
        .unwrap();
    fixture
        .api
        .request_added_project_native_session_catalog(fixture.project_id.as_str());
    fixture.agents.set_gate(true);
    fixture.project_settled();

    let woken: HashSet<_> = fixture.agents.take_woken().into_iter().collect();
    assert_eq!(woken, every_agent());
}

/// A process may end between two pages. What it already reported stays; nothing unlisted
/// counts as deleted.
#[test]
fn an_agent_that_stops_between_pages_is_skipped_without_removing_rows() {
    let fixture = Fixture::listed_then_stopped();
    let rows = fixture.saved_rows();
    fixture.agents.start("codex");
    fixture.agents.pages_until_stop.store(1, Ordering::SeqCst);

    let state = fixture.refresh(NativeCatalogRefreshRequester::Periodic);

    assert_eq!(state, TaskNavigationRefreshState::Idle);
    assert!(fixture.agents.take_woken().is_empty());
    assert_eq!(fixture.saved_rows(), rows);
}
