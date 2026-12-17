use iroh::SecretKey;
use openaide_app_server_protocol::devices::{DevicesCreateInviteParams, DevicesRemoveParams};
use openaide_app_server_protocol::methods::{DEVICES_CREATE_INVITE, DEVICES_REMOVE};
use openaide_remote_core::InviteCode;
use serde_json::json;

use super::*;
use crate::remote_devices::RemoteDevices;

fn gateway_with_devices() -> (RpcGateway, tempfile::TempDir) {
    let (gateway, _devices, root) = gateway_and_devices();
    (gateway, root)
}

/// The gateway, and the device collection behind it for the network edge's side of a test.
fn gateway_and_devices() -> (RpcGateway, RemoteDevices, tempfile::TempDir) {
    let root = tempfile::tempdir().unwrap();
    let devices = RemoteDevices::open(root.path());
    // Stands in for the network edge, which these tests do not exercise.
    devices.attach_edge(|_command| {});
    (
        gateway().with_remote_devices(devices.clone()),
        devices,
        root,
    )
}

#[test]
fn the_device_collection_is_in_the_global_state_every_client_receives() {
    let (mut gateway, _root) = gateway_with_devices();

    let value = response_value(gateway.handle_inbound(
        ConnectionId::new("conn-1"),
        request("1", CLIENT_INITIALIZE, init_params("client-1")),
        AppServerTime(1),
    ));

    assert_eq!(
        value["result"]["snapshot"]["global"]["devices"]["remoteAccess"],
        json!("off")
    );
}

#[test]
fn an_invite_is_a_pairing_code_only_its_creator_receives() {
    let (mut gateway, _root) = gateway_with_devices();
    let connection_id = ConnectionId::new("conn-1");
    initialize_client(&mut gateway, connection_id.clone());

    let value = response_value(gateway.handle_inbound(
        connection_id,
        request("2", DEVICES_CREATE_INVITE, DevicesCreateInviteParams {}),
        AppServerTime(5),
    ));

    assert!(value["result"]["code"]
        .as_str()
        .is_some_and(|code| code.starts_with("OAI1")));
    assert!(value["result"]["expiresAtMs"]
        .as_u64()
        .is_some_and(|at| at > 5));
}

#[test]
fn a_device_paired_by_invite_and_then_removed_reaches_connected_clients() {
    let (mut gateway, devices, _root) = gateway_and_devices();
    let connection_id = ConnectionId::new("conn-1");
    initialize_client(&mut gateway, connection_id.clone());
    let shown = response_value(gateway.handle_inbound(
        connection_id.clone(),
        request("3", DEVICES_CREATE_INVITE, DevicesCreateInviteParams {}),
        AppServerTime(3),
    ));
    let invite = InviteCode::decode(shown["result"]["code"].as_str().unwrap()).unwrap();
    gateway.drain_sync_for_connection(&connection_id);

    // The network edge spends the invite for a new device.
    let tablet = SecretKey::from_bytes(&[3; 32]).public();
    devices
        .redeem_invite(&tablet, &invite.secret, "Tablet", None, 4)
        .unwrap();
    gateway.publish_background_device_collection_update();

    let published = gateway.drain_sync_for_connection(&connection_id);
    let [changes] = published.as_slice() else {
        panic!("expected one sync notification, got {published:?}");
    };
    let devices = changes.devices.as_ref().expect("devices changed");
    assert_eq!(devices.devices.len(), 1);
    assert_eq!(devices.devices[0].device_id, tablet.to_string());
    assert_eq!(devices.devices[0].name, "Tablet");
    assert_eq!(devices.server_key, Some(invite.server.to_string()));
    // A same-machine client pairs in the computer's name.
    assert_eq!(
        devices.devices[0].added_by.as_deref(),
        Some(devices.server_name.as_str())
    );

    response_value(gateway.handle_inbound(
        connection_id.clone(),
        request(
            "5",
            DEVICES_REMOVE,
            DevicesRemoveParams {
                device_id: tablet.to_string(),
            },
        ),
        AppServerTime(5),
    ));
    let removed = gateway.drain_sync_for_connection(&connection_id);
    let [changes] = removed.as_slice() else {
        panic!("expected one sync notification, got {removed:?}");
    };
    // Removing the last device forgets the key, so a later code carries a new one.
    assert!(matches!(
        &changes.devices,
        Some(devices) if devices.devices.is_empty() && devices.server_key.is_none()
    ));
}

#[test]
fn a_network_edge_refresh_that_changed_nothing_publishes_nothing() {
    let (mut gateway, _root) = gateway_with_devices();
    let connection_id = ConnectionId::new("conn-1");
    initialize_client(&mut gateway, connection_id.clone());

    gateway.publish_background_device_collection_update();

    assert!(gateway.drain_sync_for_connection(&connection_id).is_empty());
}

#[test]
fn pairing_is_unavailable_without_a_network_edge() {
    let mut gateway = gateway();
    let connection_id = ConnectionId::new("conn-1");
    initialize_client(&mut gateway, connection_id.clone());

    let error = response_error(gateway.handle_inbound(
        connection_id,
        request("2", DEVICES_CREATE_INVITE, DevicesCreateInviteParams {}),
        AppServerTime(5),
    ));

    assert_eq!(error.error.code, ProtocolErrorCode::CapabilityUnavailable);
}

/// A relay that holds its answer to `/me` until the test releases it.
struct GatedRelay {
    relay: crate::remote_devices::relay_api::fake::FakeRelay,
    entered: std::sync::Mutex<std::sync::mpsc::Sender<()>>,
    release: std::sync::Mutex<std::sync::mpsc::Receiver<()>>,
}

impl crate::remote_devices::relay_api::RelayApi for GatedRelay {
    fn me(
        &self,
        key: &openaide_remote_core::OwnRelay,
    ) -> Result<
        crate::remote_devices::relay_api::Person,
        crate::remote_devices::relay_api::RelayApiError,
    > {
        let _ = self.entered.lock().unwrap().send(());
        let _ = self.release.lock().unwrap().recv();
        self.relay.me(key)
    }

    fn people(
        &self,
        key: &openaide_remote_core::OwnRelay,
    ) -> Result<
        Vec<crate::remote_devices::relay_api::Person>,
        crate::remote_devices::relay_api::RelayApiError,
    > {
        self.relay.people(key)
    }

    fn add(
        &self,
        key: &openaide_remote_core::OwnRelay,
        name: &str,
        can_manage: bool,
    ) -> Result<
        crate::remote_devices::relay_api::NewPerson,
        crate::remote_devices::relay_api::RelayApiError,
    > {
        self.relay.add(key, name, can_manage)
    }

    fn revoke(
        &self,
        key: &openaide_remote_core::OwnRelay,
        name: &str,
    ) -> Result<(), crate::remote_devices::relay_api::RelayApiError> {
        self.relay.revoke(key, name)
    }
}

#[test]
fn a_relay_that_is_slow_to_answer_does_not_hold_up_other_clients() {
    use openaide_app_server_protocol::devices::{
        DevicesRelayAddPersonParams, DevicesRelayPeopleParams, DevicesSetRelayParams,
    };
    use openaide_app_server_protocol::methods::{
        DEVICES_RELAY_ADD_PERSON, DEVICES_RELAY_PEOPLE, DEVICES_SET_RELAY,
    };

    let root = tempfile::tempdir().unwrap();
    let relay = crate::remote_devices::relay_api::fake::FakeRelay::default();
    let manage = relay.issue("owner", true);
    let (entered_sender, entered) = std::sync::mpsc::channel();
    let (release, release_receiver) = std::sync::mpsc::channel();
    let devices = RemoteDevices::open_with(
        root.path(),
        std::sync::Arc::new(GatedRelay {
            relay: relay.clone(),
            entered: std::sync::Mutex::new(entered_sender),
            release: std::sync::Mutex::new(release_receiver),
        }),
    );
    devices.attach_edge(|_command| {});
    let gateway = SharedRpcGateway::new(gateway().with_remote_devices(devices));
    let (asking, waiting) = (ConnectionId::new("conn-1"), ConnectionId::new("conn-2"));
    for (connection_id, client) in [(&asking, "client-1"), (&waiting, "client-2")] {
        response_value(gateway.handle_inbound(
            connection_id.clone(),
            request("1", CLIENT_INITIALIZE, init_params(client)),
            AppServerTime(1),
        ));
    }
    let setting = std::thread::spawn({
        let gateway = gateway.clone();
        let asking = asking.clone();
        move || {
            gateway.handle_inbound(
                asking,
                request(
                    "3",
                    DEVICES_SET_RELAY,
                    DevicesSetRelayParams {
                        relay: Some(manage),
                    },
                ),
                AppServerTime(3),
            )
        }
    });
    entered.recv().unwrap();
    // While the relay has not answered, another client is still served.
    let invite = response_value(gateway.handle_inbound(
        waiting.clone(),
        request("4", DEVICES_CREATE_INVITE, DevicesCreateInviteParams {}),
        AppServerTime(4),
    ));
    assert!(invite["result"]["code"].is_string());
    release.send(()).unwrap();
    setting.join().unwrap();

    let waiting_sync = gateway.transfer_outbound(&waiting, |messages| {
        messages
            .into_iter()
            .filter_map(|message| match message {
                crate::protocol_edge::outbox::OutboundMessage::Sync(sync) => Some(sync.changes),
                _ => None,
            })
            .collect::<Vec<_>>()
    });
    assert!(waiting_sync.iter().any(|changes| changes
        .devices
        .as_ref()
        .and_then(|devices| devices.own_relay.as_ref())
        .is_some_and(|relay| relay.can_manage)));
    let added = response_value(gateway.handle_inbound(
        asking.clone(),
        request(
            "5",
            DEVICES_RELAY_ADD_PERSON,
            DevicesRelayAddPersonParams {
                name: "Olga".to_string(),
                can_manage: false,
            },
        ),
        AppServerTime(5),
    ));
    assert!(added["result"]["key"]
        .as_str()
        .is_some_and(|key| key.starts_with("https://relay.example.com/?token=")));
    let people = response_value(gateway.handle_inbound(
        asking,
        request("6", DEVICES_RELAY_PEOPLE, DevicesRelayPeopleParams {}),
        AppServerTime(6),
    ));
    assert_eq!(people["result"]["people"].as_array().unwrap().len(), 3);
    assert_eq!(people["result"]["people"][1]["thisComputer"], json!(true));
}

#[test]
fn paired_client_sees_the_local_extension_and_never_supplies_the_host_kind() {
    use openaide_app_server_protocol::{
        devices::DevicesUpdateInfoParams, methods::DEVICES_UPDATE_INFO,
    };
    let (mut gateway, _root) = gateway_with_devices();
    let mut local = init_params("client-1");
    local.shell.kind = ShellKind::VscodeExtension;
    gateway.handle_inbound(
        ConnectionId::new("local"),
        request("1", CLIENT_INITIALIZE, local),
        AppServerTime(1),
    );
    let remote = ConnectionId::new("local-http:remote-device:phone");
    let mut phone = init_params("client-2");
    phone.shell.kind = ShellKind::Desktop;
    gateway.handle_inbound(
        remote.clone(),
        request("2", CLIENT_INITIALIZE, phone),
        AppServerTime(2),
    );
    let result = response_value(gateway.handle_inbound(
        remote,
        request("3", DEVICES_UPDATE_INFO, DevicesUpdateInfoParams {}),
        AppServerTime(3),
    ));
    assert_eq!(result["result"]["installation"], "vscodeExtension");
    assert_eq!(
        result["result"]["installedVersion"],
        gateway.probe_facts().app_version
    );
    assert_eq!(result["result"]["checked"], false);
    assert!(result["result"].get("availableVersion").is_none());
}
