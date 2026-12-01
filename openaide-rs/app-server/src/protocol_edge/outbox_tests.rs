use std::sync::mpsc;
use std::thread;

use openaide_app_server_protocol::events::{AppServerEvent, AppServerEventPayload};
use openaide_app_server_protocol::state::SubscriptionScope;
use serde_json::{json, Value};

use super::*;

fn connection(name: &str) -> ConnectionId {
    ConnectionId::new(name)
}

/// An event whose payload names `marker`, so tests can tell events apart.
fn event(marker: &str) -> AppServerEvent {
    AppServerEvent {
        subscription: SubscriptionScope::Task {
            task_id: "task-1".into(),
        },
        payload: AppServerEventPayload::TaskContentRemoved {
            task_id: marker.into(),
        },
    }
}

fn reply(id: &str) -> OutboundMessage {
    OutboundMessage::Reply {
        id: Value::String(id.to_string()),
        response: GatewayResponse::Result(json!({ "id": id })),
    }
}

fn drain(outbox: &Outbox, connection_id: &ConnectionId) -> Vec<OutboundMessage> {
    outbox.transfer(connection_id, |messages| messages)
}

#[test]
fn a_connection_receives_its_messages_in_push_order() {
    let outbox = Outbox::default();
    let first = connection("conn-1");
    let second = connection("conn-2");

    outbox.push(&first, reply("a"));
    outbox.push(&second, reply("b"));
    outbox.push(&first, OutboundMessage::Event(Box::new(event("1"))));

    assert_eq!(
        drain(&outbox, &first),
        vec![reply("a"), OutboundMessage::Event(Box::new(event("1")))]
    );
    assert_eq!(drain(&outbox, &second), vec![reply("b")]);
    assert!(drain(&outbox, &first).is_empty());
}

#[test]
fn a_push_during_a_write_waits_for_the_next_transfer() {
    let outbox = Outbox::default();
    let client = connection("conn-1");
    outbox.push(&client, reply("a"));

    let written = outbox.transfer(&client, |messages| {
        outbox.push(&client, reply("b"));
        messages
    });

    assert_eq!(written, vec![reply("a")]);
    assert_eq!(drain(&outbox, &client), vec![reply("b")]);
}

#[test]
fn two_transfers_for_one_connection_never_interleave() {
    let outbox = Outbox::default();
    let client = connection("conn-1");
    outbox.push(&client, reply("a"));
    let (writing_tx, writing_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel::<()>();
    let (wire_tx, wire_rx) = mpsc::channel();

    let first = {
        let outbox = outbox.clone();
        let client = client.clone();
        let wire_tx = wire_tx.clone();
        thread::spawn(move || {
            outbox.transfer(&client, |messages| {
                writing_tx.send(()).unwrap();
                release_rx.recv().unwrap();
                for message in messages {
                    wire_tx.send(message).unwrap();
                }
            });
        })
    };
    writing_rx.recv().unwrap();
    outbox.push(&client, reply("b"));
    let second = {
        let outbox = outbox.clone();
        let client = client.clone();
        thread::spawn(move || {
            outbox.transfer(&client, |messages| {
                for message in messages {
                    wire_tx.send(message).unwrap();
                }
            });
        })
    };
    // The second writer cannot drain "b" ahead of "a" while the first holds the transfer.
    assert!(wire_rx
        .recv_timeout(crate::test_sync::ABSENCE_WINDOW)
        .is_err());
    release_tx.send(()).unwrap();
    first.join().unwrap();
    second.join().unwrap();

    assert_eq!(
        wire_rx.iter().collect::<Vec<_>>(),
        vec![reply("a"), reply("b")]
    );
}

#[test]
fn discarding_a_connection_drops_its_undelivered_messages() {
    let outbox = Outbox::default();
    let client = connection("conn-1");
    outbox.push(&client, reply("a"));

    outbox.discard(&client, "client_detached");

    assert!(outbox.queued(&client).is_empty());
    assert!(drain(&outbox, &client).is_empty());
}

#[test]
fn an_idle_connection_leaves_no_queue_behind() {
    let outbox = Outbox::default();
    let client = connection("conn-1");
    outbox.push(&client, reply("a"));

    drain(&outbox, &client);
    drain(&outbox, &connection("never-pushed"));

    assert!(outbox.connections.lock().unwrap().is_empty());
}
