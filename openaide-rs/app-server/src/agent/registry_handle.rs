use std::sync::{Arc, OnceLock, RwLock};

use crate::agent::acp_agent_config::AcpAgentConfig;
use crate::agent::registry::{AgentDefinitionSummary, AgentRegistry};
use crate::dispatcher::Dispatcher;
use crate::navigation::NavigationChange;
use crate::protocol::errors::RuntimeError;

#[derive(Debug, Clone)]
pub(crate) struct AgentRegistryHandle {
    inner: Arc<RwLock<RegistryState>>,
    dispatcher: Arc<OnceLock<Dispatcher>>,
}

#[derive(Debug)]
struct RegistryState {
    registry: AgentRegistry,
    revision: u64,
}

impl AgentRegistryHandle {
    pub(crate) fn new(registry: AgentRegistry) -> Self {
        Self {
            inner: Arc::new(RwLock::new(RegistryState {
                registry,
                revision: 0,
            })),
            dispatcher: Default::default(),
        }
    }

    pub(crate) fn replace(&self, registry: AgentRegistry) {
        let mut state = self.inner.write().expect("Agent registry handle poisoned");
        state.registry = registry;
        state.revision += 1;
        self.announce(&state);
    }

    /// From here on, every change to the enabled Agents is told to `dispatcher`, which shows and
    /// hides their rows.
    pub(crate) fn announce_to(&self, dispatcher: Dispatcher) {
        let state = self.inner.write().expect("Agent registry handle poisoned");
        let _ = self.dispatcher.set(dispatcher);
        self.announce(&state);
    }

    fn announce(&self, state: &RegistryState) {
        if let Some(dispatcher) = self.dispatcher.get() {
            let enabled = state.registry.summaries();
            dispatcher.navigation_changed(NavigationChange::EnabledAgents(
                enabled.into_iter().map(|agent| agent.id).collect(),
            ));
        }
    }

    pub(crate) fn revision(&self) -> u64 {
        self.inner
            .read()
            .expect("Agent registry handle poisoned")
            .revision
    }

    /// Pins the Agent scope only across a local commit, never across Agent I/O.
    pub(crate) fn with_revision<T>(
        &self,
        revision: u64,
        operation: impl FnOnce() -> T,
    ) -> Option<T> {
        let state = self.inner.read().expect("Agent registry handle poisoned");
        (state.revision == revision).then(operation)
    }

    pub(crate) fn current(&self) -> AgentRegistry {
        self.inner
            .read()
            .expect("Agent registry handle poisoned")
            .registry
            .clone()
    }

    pub(crate) fn require(&self, agent_id: &str) -> Result<(), RuntimeError> {
        self.inner
            .read()
            .expect("Agent registry handle poisoned")
            .registry
            .require(agent_id)
            .map(|_| ())
    }

    pub(crate) fn require_acp_config(
        &self,
        agent_id: &str,
    ) -> Result<AcpAgentConfig, RuntimeError> {
        self.inner
            .read()
            .expect("Agent registry handle poisoned")
            .registry
            .require_acp_config(agent_id)
    }

    pub(crate) fn display_name(
        &self,
        agent_id: &str,
        selected_label: Option<&str>,
    ) -> Result<String, RuntimeError> {
        self.inner
            .read()
            .expect("Agent registry handle poisoned")
            .registry
            .display_name(agent_id, selected_label)
    }

    pub(crate) fn summaries(&self) -> Vec<AgentDefinitionSummary> {
        self.inner
            .read()
            .expect("Agent registry handle poisoned")
            .registry
            .summaries()
    }
}

impl From<AgentRegistry> for AgentRegistryHandle {
    fn from(value: AgentRegistry) -> Self {
        Self::new(value)
    }
}
