//! Agent lifecycle and Settings requests.
use super::*;
use crate::agent::{
    AgentAuthenticateParams, AgentAuthenticateResult, AgentCancelAuthenticateParams,
    AgentCancelAuthenticateResult, AgentCheckForUpdatesParams, AgentCheckForUpdatesResult,
    AgentCreateCustomParams, AgentCreateCustomResult, AgentDeleteCustomParams,
    AgentDeleteCustomResult, AgentListSessionsParams, AgentListSessionsResult, AgentLogoutParams,
    AgentLogoutResult, AgentProbeParams, AgentProbeResult, AgentRefreshAccountLimitsParams,
    AgentRefreshAccountLimitsResult, AgentReplaceCustomParams, AgentReplaceCustomResult,
    AgentSetEnabledParams, AgentSetEnabledResult, AgentSettingsDetailsParams,
    AgentSettingsDetailsResult, AgentUpdateCustomMetadataParams, AgentUpdateCustomMetadataResult,
};

protocol_method!(AgentProbe, AGENT_PROBE, AgentProbeParams, AgentProbeResult);
protocol_method!(
    AgentAuthenticate,
    AGENT_AUTHENTICATE,
    AgentAuthenticateParams,
    AgentAuthenticateResult
);
protocol_method!(
    AgentCancelAuthenticate,
    AGENT_CANCEL_AUTHENTICATE,
    AgentCancelAuthenticateParams,
    AgentCancelAuthenticateResult
);
protocol_method!(
    AgentLogout,
    AGENT_LOGOUT,
    AgentLogoutParams,
    AgentLogoutResult
);
protocol_method!(
    AgentCheckForUpdates,
    AGENT_CHECK_FOR_UPDATES,
    AgentCheckForUpdatesParams,
    AgentCheckForUpdatesResult
);
protocol_method!(
    AgentRefreshAccountLimits,
    AGENT_REFRESH_ACCOUNT_LIMITS,
    AgentRefreshAccountLimitsParams,
    AgentRefreshAccountLimitsResult
);
protocol_method!(
    AgentListSessions,
    AGENT_LIST_SESSIONS,
    AgentListSessionsParams,
    AgentListSessionsResult
);
protocol_method!(
    AgentCreateCustom,
    AGENT_CREATE_CUSTOM,
    AgentCreateCustomParams,
    AgentCreateCustomResult
);
protocol_method!(
    AgentUpdateCustomMetadata,
    AGENT_UPDATE_CUSTOM_METADATA,
    AgentUpdateCustomMetadataParams,
    AgentUpdateCustomMetadataResult
);
protocol_method!(
    AgentReplaceCustom,
    AGENT_REPLACE_CUSTOM,
    AgentReplaceCustomParams,
    AgentReplaceCustomResult
);
protocol_method!(
    AgentDeleteCustom,
    AGENT_DELETE_CUSTOM,
    AgentDeleteCustomParams,
    AgentDeleteCustomResult
);
protocol_method!(
    AgentSetEnabled,
    AGENT_SET_ENABLED,
    AgentSetEnabledParams,
    AgentSetEnabledResult
);
protocol_method!(
    SettingsGetAgentDetails,
    SETTINGS_GET_AGENT_DETAILS,
    AgentSettingsDetailsParams,
    AgentSettingsDetailsResult
);
