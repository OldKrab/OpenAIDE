//! `navigation/*` requests. The dispatcher owns the views and publishes their frames.

use std::time::Instant;

use openaide_app_server_protocol::envelopes::RequestMeta;
use openaide_app_server_protocol::methods::{
    NAVIGATION_SUBSCRIBE, NAVIGATION_UNSUBSCRIBE, NAVIGATION_UPDATE,
};
use openaide_app_server_protocol::navigation::{
    NavigationSubscribeResult, NavigationUnsubscribeParams, NavigationUnsubscribeResult,
    NavigationUpdateResult, NavigationViewParams,
};
use openaide_app_server_protocol::state::SubscriptionScope;
use serde_json::Value;

use crate::client_lifecycle::ConnectionId;
use crate::dispatcher::NavigationViewUpdate;

use super::{responses, GatewayOutcome, RpcGateway};

impl RpcGateway {
    pub(super) fn handle_navigation_subscribe(
        &mut self,
        connection_id: ConnectionId,
        id: String,
        params: Value,
        meta: RequestMeta,
    ) -> GatewayOutcome {
        let started_at = Instant::now();
        let params = match serde_json::from_value::<NavigationViewParams>(params) {
            Ok(params) => params,
            Err(error) => {
                return self.error(connection_id, id, meta, responses::invalid_params(error))
            }
        };
        let Some(ctx) = self.client_hub.context_for_connection(&connection_id) else {
            return self.error(
                connection_id,
                id,
                meta,
                responses::not_initialized(NAVIGATION_SUBSCRIBE.to_string()),
            );
        };
        let section = params.section;
        let (
            opening,
            NavigationViewUpdate {
                frame,
                newly_subscribed,
            },
        ) = self.dispatcher.open_view(&ctx.client_instance_id, params);
        crate::logging::info(
            "navigation_subscribed",
            serde_json::json!({
                "operation": "navigation_subscribe",
                "outcome": "completed",
                "section": format!("{section:?}"),
                "group_count": frame.groups.len(),
                "duration_ms": started_at.elapsed().as_millis(),
            }),
        );
        // The baseline is immediate; discovery then deepens it asynchronously and each
        // change arrives as a frame. Re-subscribing an existing view does not restart it.
        if newly_subscribed
            && section == openaide_app_server_protocol::task::TaskNavigationSection::Tasks
        {
            self.agent_list_sessions
                .request_native_session_catalog_refresh(
                    crate::tasks::product_api::NativeCatalogRefreshRequester::NavigationSubscribed,
                );
        }
        self.result::<NavigationSubscribeResult>(
            connection_id,
            id,
            meta,
            NavigationSubscribeResult { frame },
        )
        .completing(opening)
    }

    pub(super) fn handle_navigation_update(
        &mut self,
        connection_id: ConnectionId,
        id: String,
        params: Value,
        meta: RequestMeta,
    ) -> GatewayOutcome {
        let started_at = Instant::now();
        let params = match serde_json::from_value::<NavigationViewParams>(params) {
            Ok(params) => params,
            Err(error) => {
                return self.error(connection_id, id, meta, responses::invalid_params(error))
            }
        };
        let Some(ctx) = self.client_hub.context_for_connection(&connection_id) else {
            return self.error(
                connection_id,
                id,
                meta,
                responses::not_initialized(NAVIGATION_UPDATE.to_string()),
            );
        };
        let section = params.section;
        if !self.dispatcher.update_view(&ctx.client_instance_id, params) {
            return self.error(
                connection_id,
                id,
                meta,
                openaide_app_server_protocol::errors::ProtocolError {
                    code: openaide_app_server_protocol::errors::ProtocolErrorCode::InvalidRequest,
                    message: "navigation/update needs an active navigation subscription"
                        .to_string(),
                    recoverable: true,
                    target: None,
                },
            );
        }
        crate::logging::info(
            "navigation_updated",
            serde_json::json!({
                "operation": "navigation_update",
                "outcome": "completed",
                "section": format!("{section:?}"),
                "duration_ms": started_at.elapsed().as_millis(),
            }),
        );
        self.result::<NavigationUpdateResult>(connection_id, id, meta, NavigationUpdateResult {})
    }

    pub(super) fn handle_navigation_unsubscribe(
        &mut self,
        connection_id: ConnectionId,
        id: String,
        params: Value,
        meta: RequestMeta,
    ) -> GatewayOutcome {
        let params = match serde_json::from_value::<NavigationUnsubscribeParams>(params) {
            Ok(params) => params,
            Err(error) => {
                return self.error(connection_id, id, meta, responses::invalid_params(error))
            }
        };
        let Some(ctx) = self.client_hub.context_for_connection(&connection_id) else {
            return self.error(
                connection_id,
                id,
                meta,
                responses::not_initialized(NAVIGATION_UNSUBSCRIBE.to_string()),
            );
        };
        self.dispatcher.unsubscribe(
            &ctx.client_instance_id,
            &SubscriptionScope::TaskNavigation {
                section: params.section,
            },
        );
        crate::logging::info(
            "navigation_unsubscribed",
            serde_json::json!({
                "operation": "navigation_unsubscribe",
                "outcome": "completed",
                "section": format!("{:?}", params.section),
            }),
        );
        self.result::<NavigationUnsubscribeResult>(
            connection_id,
            id,
            meta,
            NavigationUnsubscribeResult {},
        )
    }
}
