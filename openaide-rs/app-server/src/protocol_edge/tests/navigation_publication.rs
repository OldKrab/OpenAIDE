//! Navigation frames at the protocol edge: whoever changes a row tells the dispatcher, and the
//! frame it causes is in the outbox before the reply of the request that made the change.

use std::sync::OnceLock;

use openaide_app_server_protocol::errors::ProtocolError;
use openaide_app_server_protocol::events::AppServerEventPayload;
use openaide_app_server_protocol::methods::{
    NAVIGATION_SUBSCRIBE, NAVIGATION_UNSUBSCRIBE, NAVIGATION_UPDATE,
};
use openaide_app_server_protocol::navigation::{NavigationSubscribeResult, NavigationViewParams};
use openaide_app_server_protocol::task::TaskNavigationSection;

use super::*;
use crate::protocol_edge::outbox::OutboundMessage;

struct Setup {
    gateway: SharedRpcGateway,
    connection_id: ConnectionId,
}

/// A connected client, and `rows` Tasks in `project-1`.
fn setup(gateway: RpcGateway, rows: u32) -> Setup {
    setup_as(gateway, rows, "client-navigation")
}

/// [`setup`] as the given client instance. Test log capture collects every test's lines, so a
/// test that asserts on logs filters by a client instance that no other test uses.
fn setup_as(gateway: RpcGateway, rows: u32, client_instance_id: &str) -> Setup {
    let shared = SharedRpcGateway::new(gateway);
    for n in 1..=rows {
        shared
            .dispatcher()
            .navigation_changed(NavigationChange::Task(Box::new(navigation_row(
                &format!("task-{n}"),
                &n.to_string(),
            ))));
    }
    let connection_id = ConnectionId::new("conn-navigation");
    shared.handle_inbound(
        connection_id.clone(),
        request("1", CLIENT_INITIALIZE, init_params(client_instance_id)),
        AppServerTime(1),
    );
    Setup {
        gateway: shared,
        connection_id,
    }
}

impl Setup {
    fn send(&self, id: &str, method: &str, params: impl serde::Serialize) -> GatewayOutcome {
        self.gateway.handle_inbound(
            self.connection_id.clone(),
            request(id, method, params),
            AppServerTime(2),
        )
    }

    /// A Task commit that moved this row.
    fn move_row(&self, task_id: &str, activity: &str) {
        let mut update = committed_task_update(task_id, 2, Vec::new(), Vec::new());
        let TaskUpdateKind::Changed(change) = &mut update.kind else {
            unreachable!("a committed update");
        };
        change.navigation = Some(Box::new(navigation_row(task_id, activity)));
        self.gateway.dispatcher().task_updated(update);
    }

    fn drain(&self) -> Vec<OutboundMessage> {
        self.gateway
            .transfer_outbound(&self.connection_id, |messages| messages)
    }
}

fn view(limit: u32) -> NavigationViewParams {
    NavigationViewParams {
        section: TaskNavigationSection::Tasks,
        project_ids: None,
        history_limit: limit,
        history_limits: Vec::new(),
        open_row: None,
    }
}

fn subscribe_view(setup: &Setup, limit: u32) -> NavigationSubscribeResult {
    let value = response_value(setup.send("sub", NAVIGATION_SUBSCRIBE, view(limit)));
    serde_json::from_value(value["result"].clone()).unwrap()
}

/// What is queued for the client: `reply <id>`, or a frame's revision and count of row bodies.
fn frames_and_replies(messages: &[OutboundMessage]) -> Vec<String> {
    messages
        .iter()
        .map(|message| match message {
            OutboundMessage::Reply { id, .. } => format!("reply {}", id.as_str().unwrap()),
            OutboundMessage::Event(event) => match &event.payload {
                AppServerEventPayload::NavigationFrame { frame } => {
                    format!("frame with {} rows", frame.groups[0].rows.len())
                }
                _ => "event".to_string(),
            },
            OutboundMessage::ServerRequest(_) => "server-request".to_string(),
            OutboundMessage::Sync(_) => "sync".to_string(),
        })
        .collect()
}

fn revisions(messages: &[OutboundMessage]) -> Vec<u64> {
    messages
        .iter()
        .filter_map(|message| match message {
            OutboundMessage::Event(event) => match &event.payload {
                AppServerEventPayload::NavigationFrame { frame } => Some(frame.revision),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

#[test]
fn subscribe_answers_with_the_baseline_and_a_revision_the_next_frame_follows() {
    let setup = setup(gateway(), 1);

    let subscribed = subscribe_view(&setup, 7);
    setup.drain();
    setup.move_row("task-1", "5");

    assert_eq!(subscribed.frame.groups[0].order, vec!["task:task-1"]);
    assert_eq!(subscribed.frame.group_order, Some(vec!["project-1".into()]));
    let revisions = revisions(&setup.drain());
    assert_eq!(revisions.len(), 1);
    assert!(revisions[0] > subscribed.frame.revision);
}

#[test]
fn a_commit_queues_its_frame_before_the_reply_of_its_request() {
    let setup = setup(gateway(), 1);
    subscribe_view(&setup, 7);
    setup.drain();

    // What a Task mutation does while its request runs.
    setup.move_row("task-1", "9");
    setup.send("mutation", CLIENT_HEARTBEAT, json!({}));

    assert_eq!(
        frames_and_replies(&setup.drain()),
        ["frame with 1 rows", "reply mutation"]
    );
}

#[test]
fn unsubscribe_stops_frames() {
    let setup = setup(gateway(), 1);
    subscribe_view(&setup, 7);
    setup.send(
        "unsub",
        NAVIGATION_UNSUBSCRIBE,
        openaide_app_server_protocol::navigation::NavigationUnsubscribeParams {
            section: TaskNavigationSection::Tasks,
        },
    );
    setup.drain();

    setup.move_row("task-1", "3");

    assert!(setup.drain().is_empty());
}

#[test]
fn raising_a_history_limit_asks_discovery_to_deepen_only_the_shown_project() {
    let workflow = Arc::new(RecordingCatalogRefresh::default());
    let gateway = gateway_with_agent_session_listing(workflow.clone());
    let setup = setup(gateway, 1);

    subscribe_view(&setup, 7);
    assert_eq!(*workflow.deepening.lock().unwrap(), ["project-1"]);

    // A lower or equal limit asks for nothing; a higher one asks again.
    setup.send("3", NAVIGATION_UPDATE, view(3));
    assert_eq!(workflow.deepening.lock().unwrap().len(), 1);
    setup.send("4", NAVIGATION_UPDATE, view(30));
    assert_eq!(workflow.deepening.lock().unwrap().len(), 2);
}

/// Asking for deeper discovery starts it, which changes Navigation during the request.
#[derive(Default)]
struct DiscoveryStartsOnDeepening {
    dispatcher: OnceLock<Dispatcher>,
}

impl AgentListSessionsWorkflow for DiscoveryStartsOnDeepening {
    fn list_agent_sessions(
        &self,
        _params: openaide_app_server_protocol::agent::AgentListSessionsParams,
    ) -> Result<openaide_app_server_protocol::agent::AgentListSessionsResult, ProtocolError> {
        Err(test_unavailable("interactive listing is not used"))
    }

    fn request_native_session_discovery_deepening(&self, project_id: &str) {
        let dispatcher = self.dispatcher.get().expect("the gateway's dispatcher");
        dispatcher.update_discovery(&project_id.into(), |discovery| discovery.loading = true);
    }
}

#[test]
fn frames_one_request_produces_reach_the_client_in_revision_order() {
    // The update's own frame reveals rows (bodies); deepening then flips discovery to loading,
    // which is a delta without those bodies. If the delta were queued first, the client would
    // see rows it never received and lose the view.
    // Other tests publish frames meanwhile; only this one publishes as this client.
    const CLIENT: &str = "client-navigation-revision-order";
    let workflow = Arc::new(DiscoveryStartsOnDeepening::default());
    let gateway = gateway_with_agent_session_listing(workflow.clone());
    assert!(workflow.dispatcher.set(gateway.dispatcher.clone()).is_ok());
    let setup = setup_as(gateway, 6, CLIENT);
    subscribe_view(&setup, 2);
    setup.drain();
    // The first discovery pass finished; the update's deeper target starts another.
    setup
        .gateway
        .dispatcher()
        .update_discovery(&"project-1".into(), |discovery| discovery.loading = false);
    setup.drain();

    let logs = crate::logging::capture_test_logs();
    setup.send("up", NAVIGATION_UPDATE, view(5));

    let published: Vec<_> = logs
        .snapshot()
        .into_iter()
        .filter(|line| line["event"] == "navigation_frame_published")
        .filter(|line| line["fields"]["client_instance_id"] == CLIENT)
        .collect();
    assert_eq!(published.len(), 2, "{published:?}");
    assert_eq!(published[0]["level"], "debug");
    assert_eq!(published[0]["fields"]["section"], "Tasks");
    assert_eq!(published[0]["fields"]["group_count"], 1);
    assert_eq!(published[0]["fields"]["row_body_count"], 3);
    assert_eq!(published[0]["fields"]["order_len"], 5);
    assert_eq!(published[1]["fields"]["row_body_count"], 0);
    let messages = setup.drain();
    assert_eq!(
        frames_and_replies(&messages),
        ["frame with 3 rows", "frame with 0 rows", "reply up"],
        "revealed rows first, then the delta"
    );
    let revisions = revisions(&messages);
    assert!(revisions[0] < revisions[1], "{revisions:?}");
}
