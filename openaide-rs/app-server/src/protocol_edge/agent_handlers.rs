use openaide_app_server_protocol::agent::{
    AgentAuthenticateParams, AgentCancelAuthenticateParams, AgentCancelAuthenticateResult,
    AgentCreateCustomParams, AgentCreateCustomResult, AgentDeleteCustomParams,
    AgentDeleteCustomResult, AgentReplaceCustomParams, AgentReplaceCustomResult,
    AgentSetEnabledParams, AgentSettingsDetailsParams, AgentSettingsDetailsResult,
    AgentUpdateCustomMetadataParams,
};
use openaide_app_server_protocol::envelopes::RequestMeta;
use openaide_app_server_protocol::errors::ProtocolError;
use openaide_app_server_protocol::ids::ClientInstanceId;
use openaide_app_server_protocol::methods::{
    AGENT_AUTHENTICATE, AGENT_CHECK_FOR_UPDATES, AGENT_LIST_SESSIONS, AGENT_LOGOUT, AGENT_PROBE,
    AGENT_REFRESH_ACCOUNT_LIMITS, AGENT_SET_ENABLED, AGENT_UPDATE_CUSTOM_METADATA,
};
use openaide_app_server_protocol::task::{
    TaskNavigationRefreshParams, TaskNavigationRefreshResult,
};
use serde_json::Value;
use std::sync::Arc;
use std::time::Instant;

use crate::client_lifecycle::{ConnectionId, Delivery};
use crate::global_state::GlobalAreas;
use crate::tasks::product_api::TaskReleaseWorkflow;

use super::off_lock::{Request, Step};
use super::waiting_requests::Claim;
use super::{responses, GatewayOutcome, RpcGateway};

impl RpcGateway {
    /// The Agent requests that wait for an Agent process, so they run without the protocol lock.
    pub(super) fn waiting_agent_request(&mut self, request: Request, params: Value) -> Claim {
        Claim::Break(match request.method.as_str() {
            AGENT_PROBE => {
                let probe = self.agent_probe.clone();
                self.agent_change(request, params, move |params| probe.probe(params))
            }
            AGENT_AUTHENTICATE => {
                // Both reach back to the client that asked, over the connection it asked on.
                let secrets = self.client_secret_resolver(&request.connection_id);
                let terminal = self.client_auth_terminal(&request.connection_id);
                let authenticate = self.agent_authenticate.clone();
                self.agent_change(request, params, move |params: AgentAuthenticateParams| {
                    let secrets = secrets.filter(|_| !params.secret_env.is_empty());
                    authenticate.authenticate_with_client(params, secrets, terminal)
                })
            }
            AGENT_LOGOUT => {
                let authenticate = self.agent_authenticate.clone();
                self.agent_change(request, params, move |params| authenticate.logout(params))
            }
            AGENT_SET_ENABLED => {
                let catalog = self.agent_catalog_mutations.clone();
                let release = self.task_release.clone();
                self.agent_change(request, params, move |params: AgentSetEnabledParams| {
                    let disabled = (!params.enabled).then(|| params.agent_id.clone());
                    let result = catalog.set_enabled(params)?;
                    if let Some(agent_id) = disabled {
                        dispose_prepared_tasks(release, agent_id.as_str(), AGENT_SET_ENABLED);
                    }
                    Ok(result)
                })
            }
            AGENT_UPDATE_CUSTOM_METADATA => {
                let catalog = self.agent_catalog_mutations.clone();
                let release = self.task_release.clone();
                self.agent_change(
                    request,
                    params,
                    move |params: AgentUpdateCustomMetadataParams| {
                        let disabled = (!params.enabled).then(|| params.agent_id.clone());
                        let result = catalog.update_custom_metadata(params)?;
                        if let Some(agent_id) = disabled {
                            let operation = AGENT_UPDATE_CUSTOM_METADATA;
                            dispose_prepared_tasks(release, agent_id.as_str(), operation);
                        }
                        Ok(result)
                    },
                )
            }
            AGENT_CHECK_FOR_UPDATES => {
                let settings = self.agent_settings_details.clone();
                self.outside(request, params, move |_, params| {
                    settings.check_for_updates(params)
                })
            }
            AGENT_REFRESH_ACCOUNT_LIMITS => {
                let authenticate = self.agent_authenticate.clone();
                self.outside(request, params, move |_, params| {
                    authenticate.refresh_account_limits(params)
                })
            }
            AGENT_LIST_SESSIONS => {
                let sessions = self.agent_list_sessions.clone();
                self.outside(request, params, move |_, params| {
                    sessions.list_agent_sessions(params)
                })
            }
            _ => return Claim::Continue((request, params)),
        })
    }

    /// A request that may have changed an Agent, which every client's Agent list shows.
    fn agent_change<P, R>(
        &self,
        request: Request,
        params: Value,
        change: impl FnOnce(P) -> Result<R, ProtocolError> + 'static,
    ) -> Step
    where
        P: serde::de::DeserializeOwned + 'static,
        R: serde::Serialize + 'static,
    {
        self.outside_then(
            request,
            params,
            move |_, params| change(params),
            |gateway, _, _| gateway.publish_agent_collection_update(),
        )
    }

    /// Asks the client for secrets an Agent needs to sign in. Only a Local HTTP client can answer.
    fn client_secret_resolver(
        &self,
        connection_id: &ConnectionId,
    ) -> Option<Arc<dyn crate::agent::AgentSecretResolver>> {
        let (client, delivery) = self.local_http_client(connection_id)?;
        Some(Arc::new(crate::agent::ClientSecretResolver::new(
            self.server_requests.clone(),
            client,
            delivery,
        )))
    }

    /// Runs an Agent's terminal sign-in in the client's terminal.
    fn client_auth_terminal(
        &self,
        connection_id: &ConnectionId,
    ) -> Option<Arc<dyn crate::agent::auth_terminal::AuthTerminalRunner>> {
        let (client, delivery) = self.local_http_client(connection_id)?;
        Some(Arc::new(
            crate::agent::auth_terminal::ClientAuthTerminal::new(
                self.server_requests.clone(),
                client,
                delivery,
            ),
        ))
    }

    fn local_http_client(
        &self,
        connection_id: &ConnectionId,
    ) -> Option<(ClientInstanceId, Delivery)> {
        if !connection_id.as_str().starts_with("local-http:") {
            return None;
        }
        let client = self
            .client_hub
            .context_for_connection(connection_id)?
            .client_instance_id;
        let delivery = self.client_hub.delivery_for(&client)?;
        Some((client, delivery))
    }

    pub(super) fn handle_task_navigation_refresh(
        &mut self,
        connection_id: ConnectionId,
        id: String,
        params: Value,
        meta: RequestMeta,
    ) -> GatewayOutcome {
        if let Err(error) = serde_json::from_value::<TaskNavigationRefreshParams>(params) {
            return self.error(connection_id, id, meta, responses::invalid_params(error));
        }
        self.agent_list_sessions
            .request_native_session_catalog_refresh(
                crate::tasks::product_api::NativeCatalogRefreshRequester::ClientRefresh,
            );
        self.result(
            connection_id,
            id,
            meta,
            TaskNavigationRefreshResult { accepted: true },
        )
    }

    pub(super) fn handle_agent_cancel_authenticate(
        &mut self,
        connection_id: ConnectionId,
        id: String,
        params: Value,
        meta: RequestMeta,
    ) -> GatewayOutcome {
        let params = match serde_json::from_value::<AgentCancelAuthenticateParams>(params) {
            Ok(params) => params,
            Err(error) => {
                return self.error(connection_id, id, meta, responses::invalid_params(error));
            }
        };
        let result = match self.agent_authenticate.cancel_authenticate(params) {
            Ok(result) => result,
            Err(error) => return self.error(connection_id, id, meta, error),
        };
        self.publish_agent_collection_update();
        self.result::<AgentCancelAuthenticateResult>(connection_id, id, meta, result)
    }

    pub(super) fn handle_agent_create_custom(
        &mut self,
        connection_id: ConnectionId,
        id: String,
        params: Value,
        meta: RequestMeta,
    ) -> GatewayOutcome {
        let params = match serde_json::from_value::<AgentCreateCustomParams>(params) {
            Ok(params) => params,
            Err(error) => {
                return self.error(connection_id, id, meta, responses::invalid_params(error));
            }
        };
        let result = match self.agent_catalog_mutations.create_custom(params) {
            Ok(result) => result,
            Err(error) => return self.error(connection_id, id, meta, error),
        };
        self.publish_agent_collection_update();
        self.result::<AgentCreateCustomResult>(connection_id, id, meta, result)
    }

    pub(super) fn handle_agent_replace_custom(
        &mut self,
        connection_id: ConnectionId,
        id: String,
        params: Value,
        meta: RequestMeta,
    ) -> GatewayOutcome {
        let params = match serde_json::from_value::<AgentReplaceCustomParams>(params) {
            Ok(params) => params,
            Err(error) => {
                return self.error(connection_id, id, meta, responses::invalid_params(error));
            }
        };
        let replaced_agent_id = params.source_agent_id.clone();
        let result = match self.agent_catalog_mutations.replace_custom(params) {
            Ok(result) => result,
            Err(error) => return self.error(connection_id, id, meta, error),
        };
        dispose_prepared_tasks(
            self.task_release.clone(),
            replaced_agent_id.as_str(),
            "agent/replaceCustom",
        );
        self.publish_agent_collection_update();
        self.result::<AgentReplaceCustomResult>(connection_id, id, meta, result)
    }

    pub(super) fn handle_agent_delete_custom(
        &mut self,
        connection_id: ConnectionId,
        id: String,
        params: Value,
        meta: RequestMeta,
    ) -> GatewayOutcome {
        let params = match serde_json::from_value::<AgentDeleteCustomParams>(params) {
            Ok(params) => params,
            Err(error) => {
                return self.error(connection_id, id, meta, responses::invalid_params(error));
            }
        };
        let deleted_agent_id = params.agent_id.clone();
        let result = match self.agent_catalog_mutations.delete_custom(params) {
            Ok(result) => result,
            Err(error) => return self.error(connection_id, id, meta, error),
        };
        dispose_prepared_tasks(
            self.task_release.clone(),
            deleted_agent_id.as_str(),
            "agent/deleteCustom",
        );
        self.publish_agent_collection_update();
        self.result::<AgentDeleteCustomResult>(connection_id, id, meta, result)
    }

    pub(super) fn handle_settings_get_agent_details(
        &mut self,
        connection_id: ConnectionId,
        id: String,
        params: Value,
        meta: RequestMeta,
    ) -> GatewayOutcome {
        let params = match serde_json::from_value::<AgentSettingsDetailsParams>(params) {
            Ok(params) => params,
            Err(error) => {
                return self.error(connection_id, id, meta, responses::invalid_params(error));
            }
        };
        let result = match self.agent_settings_details.agent_settings_details(params) {
            Ok(result) => result,
            Err(error) => return self.error(connection_id, id, meta, error),
        };
        self.result::<AgentSettingsDetailsResult>(connection_id, id, meta, result)
    }

    fn publish_agent_collection_update(&mut self) {
        self.publish_global_state(GlobalAreas::AGENTS);
    }

    pub(crate) fn publish_background_agent_status_update(&mut self) {
        let Ok(agents) = self.snapshots.agent_collection_snapshot() else {
            return;
        };
        use openaide_app_server_protocol::snapshot::AgentStatus;
        let ready_agents: std::collections::HashSet<_> = agents
            .agents
            .iter()
            .filter(|agent| {
                matches!(
                    agent.status,
                    AgentStatus::Launching | AgentStatus::Connected
                )
            })
            .map(|agent| agent.agent_id.clone())
            .collect();
        // Only newly usable Agents need discovery. Installing/setup-failed
        // notifications must not feed back into provisioning, and repeated
        // Ready notifications must not restart the same catalog refresh.
        if ready_agents
            .difference(&self.ready_catalog_agents)
            .next()
            .is_some()
        {
            self.agent_list_sessions
                .request_native_session_catalog_refresh(
                    crate::tasks::product_api::NativeCatalogRefreshRequester::AgentsReady,
                );
        }
        self.ready_catalog_agents = ready_agents;
        let installing_agent_count = agents
            .agents
            .iter()
            .filter(|agent| agent.status == AgentStatus::Installing)
            .count();
        self.publish_agent_collection_update();
        if installing_agent_count > 0 {
            crate::logging::info(
                "agent_installation_status_published",
                serde_json::json!({ "installing_agent_count": installing_agent_count }),
            );
        }
    }
}

fn dispose_prepared_tasks(
    task_release: Arc<dyn TaskReleaseWorkflow>,
    agent_id: &str,
    operation: &str,
) {
    // The catalog mutation is already durable and authoritative. Cleanup
    // failure must not turn that committed user action into an RPC error;
    // stale Prepared Tasks contain no accepted user history and remain recoverable. The
    // cleanup can close an unresponsive ACP process, so it must not hold up the mutation RPC.
    let agent_id = agent_id.to_string();
    let operation = operation.to_string();
    let log_agent_id = agent_id.clone();
    let log_operation = operation.clone();
    let spawn = std::thread::Builder::new()
        .name("openaide-agent-cleanup".to_string())
        .spawn(move || {
            let started_at = Instant::now();
            crate::logging::info(
                "prepared_task_cleanup_started",
                serde_json::json!({
                    "operation": operation.clone(),
                    "agent_id": agent_id.clone(),
                }),
            );
            let succeeded = task_release
                .dispose_prepared_tasks_for_agent(agent_id.as_str())
                .is_ok();
            crate::logging::info(
                "prepared_task_cleanup_completed",
                serde_json::json!({
                    "operation": operation.clone(),
                    "agent_id": agent_id.clone(),
                    "outcome": if succeeded { "succeeded" } else { "failed" },
                    "duration_ms": started_at.elapsed().as_millis(),
                }),
            );
        });
    if spawn.is_err() {
        crate::logging::warn(
            "prepared_task_cleanup_spawn_failed",
            serde_json::json!({
                "operation": log_operation,
                "agent_id": log_agent_id,
            }),
        );
    }
}
