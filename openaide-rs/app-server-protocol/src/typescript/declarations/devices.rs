use super::{push_decl, Config};
use crate::devices::{
    DeviceCollectionSnapshot, DevicesCancelInviteParams, DevicesCancelInviteResult,
    DevicesCreateInviteParams, DevicesCreateInviteResult, DevicesRelayAddPersonParams,
    DevicesRelayAddPersonResult, DevicesRelayPeopleParams, DevicesRelayPeopleResult,
    DevicesRelayRevokePersonParams, DevicesRelayRevokePersonResult, DevicesRemoveParams,
    DevicesRemoveResult, DevicesSetRelayParams, DevicesSetRelayResult, DevicesUpdateInfoParams,
    DevicesUpdateInfoResult, HostInstallation, OwnRelayAccess, OwnRelaySnapshot, RelayPerson,
    RemoteAccessState, RemoteDeviceConnection, RemoteDevicePath, RemoteDeviceSummary,
};

pub(super) fn push(output: &mut String, config: &Config) {
    push_decl::<DeviceCollectionSnapshot>(output, config);
    push_decl::<RemoteAccessState>(output, config);
    push_decl::<RemoteDeviceSummary>(output, config);
    push_decl::<RemoteDeviceConnection>(output, config);
    push_decl::<RemoteDevicePath>(output, config);
    push_decl::<DevicesCreateInviteParams>(output, config);
    push_decl::<DevicesCreateInviteResult>(output, config);
    push_decl::<DevicesCancelInviteParams>(output, config);
    push_decl::<DevicesCancelInviteResult>(output, config);
    push_decl::<DevicesRemoveParams>(output, config);
    push_decl::<DevicesSetRelayParams>(output, config);
    push_decl::<DevicesSetRelayResult>(output, config);
    push_decl::<OwnRelaySnapshot>(output, config);
    push_decl::<OwnRelayAccess>(output, config);
    push_decl::<RelayPerson>(output, config);
    push_decl::<HostInstallation>(output, config);
    push_decl::<DevicesUpdateInfoParams>(output, config);
    push_decl::<DevicesUpdateInfoResult>(output, config);
    push_decl::<DevicesRelayPeopleParams>(output, config);
    push_decl::<DevicesRelayPeopleResult>(output, config);
    push_decl::<DevicesRelayAddPersonParams>(output, config);
    push_decl::<DevicesRelayAddPersonResult>(output, config);
    push_decl::<DevicesRelayRevokePersonParams>(output, config);
    push_decl::<DevicesRelayRevokePersonResult>(output, config);
    push_decl::<DevicesRemoveResult>(output, config);
}
