use super::*;
use crate::agent::acp_host_terminal_ownership::{AcpHostTerminalRegistry, AcpTerminalOwnerId};
use crate::agent::attached_native_session::{
    session_snapshot_channel, AttachedNativeSessionChannels,
};
use std::sync::mpsc;
use tokio::sync::mpsc as tokio_mpsc;

fn stopped_attachment() -> AttachedNativeSession {
    let (command_tx, _command_rx) = tokio_mpsc::unbounded_channel();
    let (config_tx, _config_rx) = tokio_mpsc::unbounded_channel();
    let (cancel_tx, _cancel_rx) = tokio_mpsc::unbounded_channel();
    let (close_tx, _close_rx) =
        tokio_mpsc::unbounded_channel::<mpsc::Sender<Result<(), RuntimeError>>>();
    let terminal_error = Arc::new(Mutex::new(Some("Agent process stopped".to_string())));
    let terminals = AcpHostTerminalRegistry::new(crate::protocol::host::HostBridge::disabled());
    let owner_id = AcpTerminalOwnerId::next();
    terminals.begin_open(owner_id);

    AttachedNativeSession::new(
        AttachedNativeSessionChannels {
            release: Default::default(),
            command_tx,
            config_tx,
            cancel_tx,
            close_tx,
            snapshot: session_snapshot_channel().1,
        },
        terminal_error,
        terminals.owner(owner_id),
        crate::agent::acp_process_lifetime::AcpProcessLifetime::new(Default::default()),
    )
}

fn disconnected_attachment() -> AttachedNativeSession {
    let (command_tx, command_rx) = tokio_mpsc::unbounded_channel();
    let (config_tx, config_rx) = tokio_mpsc::unbounded_channel();
    let (cancel_tx, cancel_rx) = tokio_mpsc::unbounded_channel();
    let (close_tx, close_rx) =
        tokio_mpsc::unbounded_channel::<mpsc::Sender<Result<(), RuntimeError>>>();
    drop((command_rx, config_rx, cancel_rx, close_rx));
    let terminals = AcpHostTerminalRegistry::new(crate::protocol::host::HostBridge::disabled());
    let owner_id = AcpTerminalOwnerId::next();
    terminals.begin_open(owner_id);

    AttachedNativeSession::new(
        AttachedNativeSessionChannels {
            release: Default::default(),
            command_tx,
            config_tx,
            cancel_tx,
            close_tx,
            snapshot: session_snapshot_channel().1,
        },
        Arc::new(Mutex::new(None)),
        terminals.owner(owner_id),
        crate::agent::acp_process_lifetime::AcpProcessLifetime::new(Default::default()),
    )
}

#[test]
fn stopped_session_is_not_reported_as_active() {
    let registry = AttachedNativeSessionRegistry::new();
    let key = AgentSessionKey::new("agent", "session");
    registry
        .insert_started_session(key.clone(), stopped_attachment())
        .expect("insert session");

    assert!(!registry.contains(&key));
    assert!(registry.get(&key).is_none());
}

#[test]
fn disconnected_session_attachment_is_not_reported_as_active() {
    let registry = AttachedNativeSessionRegistry::new();
    let key = AgentSessionKey::new("agent", "session");
    registry
        .insert_started_session(key.clone(), disconnected_attachment())
        .expect("insert session");

    assert!(!registry.contains(&key));
    assert!(registry.get(&key).is_none());
}

#[test]
fn closing_a_stopped_session_discards_the_dead_handle() {
    let registry = AttachedNativeSessionRegistry::new();
    let key = AgentSessionKey::new("agent", "session");
    registry
        .insert_started_session(key.clone(), stopped_attachment())
        .expect("insert session");

    registry
        .close_session(&key)
        .expect("a stopped attachment has nothing left to close");
    assert!(registry.remove(&key).is_none());
}

#[test]
fn closing_a_disconnected_session_discards_the_dead_handle() {
    let registry = AttachedNativeSessionRegistry::new();
    let key = AgentSessionKey::new("agent", "session");
    registry
        .insert_started_session(key.clone(), disconnected_attachment())
        .expect("insert session");

    registry
        .close_session(&key)
        .expect("a disconnected attachment has nothing left to close");
    assert!(registry.remove(&key).is_none());
}
