use std::sync::Arc;

use crate::agent::{
    AgentAuthenticateRequest, AgentForkedSession, AgentListSessionsRequest, AgentLoadedSession,
    AgentProbeRequest, AgentProcessRun, AgentRuntime, AgentSession, AgentSessionDelete,
    AgentSessionFork, AgentSessionHold, AgentSessionKey, AgentSessionLoad, AgentSessionResume,
    AgentSessionSetConfigOptionRequest, AgentSessionStart,
};
use crate::protocol::errors::RuntimeError;
use crate::protocol::model::{
    AgentAuthenticateResult, AgentListSessionsResult, AgentProbeResult, ConfigOptionsCatalog,
};
use crate::tasks::native_session_lifecycle::NativeSessionLifecycle;

#[derive(Clone)]
pub(crate) struct AgentGateway {
    agent: Arc<dyn AgentRuntime>,
}

impl AgentGateway {
    pub(crate) fn new(agent: Arc<dyn AgentRuntime>) -> Self {
        Self { agent }
    }

    pub(crate) fn probe(
        &self,
        request: AgentProbeRequest,
    ) -> Result<AgentProbeResult, RuntimeError> {
        self.agent.probe(request)
    }

    pub(crate) fn authenticate(
        &self,
        request: AgentAuthenticateRequest,
    ) -> Result<AgentAuthenticateResult, RuntimeError> {
        self.agent.authenticate(request)
    }

    pub(crate) fn cancel_authentication(&self, agent_id: &str) -> Result<(), RuntimeError> {
        self.agent.cancel_authentication(agent_id)
    }

    pub(crate) fn logout(&self, agent_id: &str) -> Result<(), RuntimeError> {
        self.agent.logout(agent_id)
    }

    pub(crate) fn read_account_limits(
        &self,
        agent_id: &str,
    ) -> Result<Option<crate::agent::events::AgentAccountLimitsChange>, RuntimeError> {
        self.agent.read_account_limits(agent_id)
    }

    pub(crate) fn shutdown_agent(&self, agent_id: &str) -> Result<(), RuntimeError> {
        self.agent.shutdown_agent(agent_id)
    }

    pub(crate) fn process_run(&self, agent_id: &str) -> AgentProcessRun {
        self.agent.process_run(agent_id)
    }

    pub(crate) fn list_sessions(
        &self,
        request: AgentListSessionsRequest,
    ) -> Result<AgentListSessionsResult, RuntimeError> {
        self.agent.list_sessions(request)
    }

    pub(crate) fn set_session_config_option(
        &self,
        request: AgentSessionSetConfigOptionRequest,
    ) -> Result<ConfigOptionsCatalog, RuntimeError> {
        self.agent.set_session_config_option(request)
    }

    pub(crate) fn start_session(
        &self,
        request: AgentSessionStart,
    ) -> Result<AgentSession, RuntimeError> {
        self.agent.start_session(request)
    }

    pub(crate) fn load_session(
        &self,
        request: AgentSessionLoad,
    ) -> Result<AgentLoadedSession, RuntimeError> {
        self.agent.load_session(request)
    }

    pub(crate) fn resume_session(
        &self,
        request: AgentSessionResume,
    ) -> Result<AgentSession, RuntimeError> {
        self.agent.resume_session(request)
    }

    pub(crate) fn stop_subagent(
        &self,
        session: &AgentSessionKey,
        native_session_id: &str,
    ) -> Result<(), RuntimeError> {
        self.agent.stop_subagent(session, native_session_id)
    }

    pub(crate) fn hold_session(&self, session: &AgentSessionKey) -> Option<AgentSessionHold> {
        self.agent.hold_session(session)
    }

    pub(crate) fn close_session(&self, session: &AgentSessionKey) -> Result<(), RuntimeError> {
        self.agent.close_session(session)
    }

    pub(crate) fn fork_session(
        &self,
        request: AgentSessionFork,
    ) -> Result<AgentForkedSession, RuntimeError> {
        self.agent.fork_session(request)
    }

    pub(crate) fn native_session_lifecycle(&self) -> NativeSessionLifecycle<'_> {
        NativeSessionLifecycle::new(self.agent.as_ref())
    }

    pub(crate) fn delete_session(&self, request: AgentSessionDelete) -> Result<(), RuntimeError> {
        self.agent.delete_session(request)
    }
}
