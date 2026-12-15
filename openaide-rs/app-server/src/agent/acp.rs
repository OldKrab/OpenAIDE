use std::sync::Arc;

pub use crate::agent::acp_agent_config::AcpAgentConfig;
use crate::agent::acp_runtime_kernel::AcpRuntimeKernel;
use crate::agent::acp_trace::AcpTraceState;
use crate::agent::managed_acp_provisioner::ManagedAcpProvisioner;
use crate::agent::registry::AgentRegistry;
use crate::agent::registry_handle::AgentRegistryHandle;
use crate::agent::status_cache::AgentStatusCache;
use crate::agent::{
    AgentAuthenticateRequest, AgentEventSink, AgentForkedSession, AgentListSessionsRequest,
    AgentLoadedSession, AgentProbeRequest, AgentProcessRun, AgentPrompt, AgentRuntime,
    AgentSession, AgentSessionDelete, AgentSessionEventSink, AgentSessionFork, AgentSessionHold,
    AgentSessionKey, AgentSessionLoad, AgentSessionResume, AgentSessionSetConfigOptionRequest,
    AgentSessionStart,
};
use crate::protocol::errors::RuntimeError;
use crate::protocol::host::HostBridge;
use crate::protocol::model::{
    AgentAuthenticateResult, AgentListSessionsResult, AgentProbeResult, ConfigOptionsCatalog,
};

pub struct AcpAgentRuntime {
    kernel: AcpRuntimeKernel,
}

impl AcpAgentRuntime {
    pub fn new(config: AcpAgentConfig) -> Self {
        Self::new_with_host(config, HostBridge::disabled())
    }

    pub fn new_with_host(config: AcpAgentConfig, host_bridge: HostBridge) -> Self {
        Self::new_with_registry(
            AgentRegistryHandle::new(AgentRegistry::codex(config)),
            host_bridge,
        )
    }

    pub(crate) fn new_with_registry(
        registry: AgentRegistryHandle,
        host_bridge: HostBridge,
    ) -> Self {
        Self {
            kernel: AcpRuntimeKernel::new(registry, host_bridge),
        }
    }

    /// A runtime that installs the product-pinned Codex and Claude adapters on demand.
    pub(crate) fn new_with_managed_runtimes(
        registry: AgentRegistryHandle,
        host_bridge: HostBridge,
        storage_root: std::path::PathBuf,
        statuses: AgentStatusCache,
    ) -> Self {
        let mut runtime = Self::new_with_registry(registry, host_bridge);
        runtime.kernel.with_account_limits(statuses.clone());
        runtime
            .kernel
            .with_managed_provisioner(ManagedAcpProvisioner::new_with_statuses(
                storage_root,
                statuses,
            ));
        runtime
    }

    pub fn with_trace_state(mut self, trace_state: AcpTraceState) -> Self {
        self.kernel.with_trace_state(trace_state);
        self
    }

    pub fn codex() -> Self {
        Self::new(AcpAgentConfig::codex())
    }

    pub fn codex_with_host(host_bridge: HostBridge) -> Self {
        Self::new_with_host(AcpAgentConfig::codex(), host_bridge)
    }

    #[cfg(test)]
    fn probe_with_timeout(
        &self,
        request: AgentProbeRequest,
        timeout: std::time::Duration,
    ) -> Result<AgentProbeResult, RuntimeError> {
        self.kernel.probe_with_timeout(request, timeout)
    }

    #[cfg(test)]
    fn with_session_idle_timeout(mut self, timeout: std::time::Duration) -> Self {
        self.kernel.with_session_idle_timeout(timeout);
        self
    }

    /// Replaces the idle timeout for open and later attachments alike.
    #[cfg(test)]
    fn set_session_idle_timeout(&self, timeout: std::time::Duration) {
        self.kernel.set_session_idle_timeout(timeout);
    }

    #[cfg(test)]
    fn with_session_idle_close_timeout(mut self, timeout: std::time::Duration) -> Self {
        self.kernel.with_session_idle_close_timeout(timeout);
        self
    }

    #[cfg(test)]
    pub(crate) fn with_startup_install_grace(mut self, grace: std::time::Duration) -> Self {
        self.kernel.with_startup_install_grace(grace);
        self
    }

    #[cfg(test)]
    pub(crate) fn with_process_idle_timeouts(
        mut self,
        short: std::time::Duration,
        long: std::time::Duration,
    ) -> Self {
        self.kernel.with_process_idle_timeouts(short, long);
        self
    }

    /// Replaces retention for running and later Agent processes alike.
    #[cfg(test)]
    pub(crate) fn set_process_idle_timeouts(
        &self,
        short: std::time::Duration,
        long: std::time::Duration,
    ) {
        self.kernel.set_process_idle_timeouts(short, long);
    }

    #[cfg(test)]
    fn with_list_timeout(mut self, timeout: std::time::Duration) -> Self {
        self.kernel.with_list_timeout(timeout);
        self
    }
}

impl AgentRuntime for AcpAgentRuntime {
    fn probe(&self, request: AgentProbeRequest) -> Result<AgentProbeResult, RuntimeError> {
        self.kernel.probe(request, true)
    }

    fn probe_running(&self, request: AgentProbeRequest) -> Result<AgentProbeResult, RuntimeError> {
        self.kernel.probe(request, false)
    }

    fn authenticate(
        &self,
        request: AgentAuthenticateRequest,
    ) -> Result<AgentAuthenticateResult, RuntimeError> {
        self.kernel.authenticate(request)
    }

    fn cancel_authentication(&self, agent_id: &str) -> Result<(), RuntimeError> {
        self.kernel.cancel_authentication(agent_id)
    }

    fn logout(&self, agent_id: &str) -> Result<(), RuntimeError> {
        self.kernel.logout(agent_id)
    }

    fn read_account_limits(
        &self,
        agent_id: &str,
    ) -> Result<Option<crate::agent::events::AgentAccountLimitsChange>, RuntimeError> {
        self.kernel.read_account_limits(agent_id)
    }

    fn shutdown_agent(&self, agent_id: &str) -> Result<(), RuntimeError> {
        self.kernel.shutdown_agent(agent_id)
    }

    fn process_run(&self, agent_id: &str) -> AgentProcessRun {
        self.kernel.process_run(agent_id)
    }

    fn list_sessions(
        &self,
        request: AgentListSessionsRequest,
    ) -> Result<AgentListSessionsResult, RuntimeError> {
        self.kernel.list_sessions(request)
    }

    fn set_session_config_option(
        &self,
        request: AgentSessionSetConfigOptionRequest,
    ) -> Result<ConfigOptionsCatalog, RuntimeError> {
        self.kernel.set_session_config_option(request)
    }

    fn start_session(&self, request: AgentSessionStart) -> Result<AgentSession, RuntimeError> {
        self.kernel.start_session(request)
    }

    fn load_session(&self, request: AgentSessionLoad) -> Result<AgentLoadedSession, RuntimeError> {
        self.kernel.load_session(request)
    }

    fn resume_session(&self, request: AgentSessionResume) -> Result<AgentSession, RuntimeError> {
        self.kernel.resume_session(request)
    }

    fn hold_session(&self, session: &AgentSessionKey) -> Option<AgentSessionHold> {
        self.kernel.hold_session(session)
    }

    fn attach_session_event_sink(
        &self,
        session: &AgentSessionKey,
        sink: Arc<dyn AgentSessionEventSink>,
    ) -> Result<(), RuntimeError> {
        self.kernel.attach_session_event_sink(session, sink)
    }

    fn prompt(
        &self,
        prompt: AgentPrompt,
        sink: Arc<dyn AgentEventSink>,
    ) -> Result<crate::agent::AgentPromptOutcome, RuntimeError> {
        self.kernel.prompt(prompt, sink)
    }

    fn steer(&self, prompt: AgentPrompt) -> Result<(), RuntimeError> {
        self.kernel.steer(prompt)
    }

    fn stop_background_command(
        &self,
        session: &AgentSessionKey,
        command_id: &str,
    ) -> Result<(), RuntimeError> {
        self.kernel.stop_background_command(session, command_id)
    }

    fn stop_subagent(
        &self,
        session: &AgentSessionKey,
        native_session_id: &str,
    ) -> Result<(), RuntimeError> {
        self.kernel.stop_subagent(session, native_session_id)
    }

    fn cancel_session(&self, session: &AgentSessionKey) -> Result<(), RuntimeError> {
        self.kernel.cancel_session(session)
    }

    fn close_session(&self, session: &AgentSessionKey) -> Result<(), RuntimeError> {
        self.kernel.close_session(session)
    }

    fn fork_session(&self, request: AgentSessionFork) -> Result<AgentForkedSession, RuntimeError> {
        self.kernel.fork_session(request)
    }

    fn delete_session(&self, request: AgentSessionDelete) -> Result<(), RuntimeError> {
        self.kernel.delete_session(request)
    }

    fn shutdown(&self) -> Result<(), RuntimeError> {
        self.kernel.shutdown()
    }
}

#[cfg(test)]
mod tests;
