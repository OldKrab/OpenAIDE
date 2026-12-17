pub const FILE_VIEWER_LIST_DIRECTORY: &str = "fileViewer/listDirectory";
pub const FILE_VIEWER_SEARCH: &str = "fileViewer/search";
pub const FILE_VIEWER_EXISTING_FILES: &str = "fileViewer/existingFiles";
pub const FILE_VIEWER_RESOLVE_REFERENCES: &str = "fileViewer/resolveReferences";
pub const FILE_VIEWER_CHANGES: &str = "fileViewer/changes";
pub const FILE_VIEWER_DIFF: &str = "fileViewer/diff";
pub const CLIENT_PROBE: &str = "client/probe";
pub const CLIENT_INITIALIZE: &str = "client/initialize";
pub const CLIENT_CAPABILITIES_CHANGED: &str = "client/capabilitiesChanged";
pub const CLIENT_HEARTBEAT: &str = "client/heartbeat";
pub const CLIENT_DETACH: &str = "client/detach";
pub const CLIENT_UPDATE_SHUTDOWN_PREPARE: &str = "client/updateShutdownPrepare";
pub const CLIENT_UPDATE_SHUTDOWN_COMMIT: &str = "client/updateShutdownCommit";
pub const CLIENT_UPDATE_SHUTDOWN_ABORT: &str = "client/updateShutdownAbort";
pub const CLIENT_REPLACEMENT_IMPACT: &str = "client/replacementImpact";
/// Human interaction, separate from the client heartbeat.
pub const CLIENT_USER_ACTIVITY: &str = "client/userActivity";
/// Client notification: the secure-storage keys the client holds changed.
pub const CLIENT_SECRET_KEYS_CHANGED: &str = "client/secretKeysChanged";
pub const PENDING_REQUEST_RESOLVE: &str = "pendingRequest/resolve";
pub const STATE_SUBSCRIBE: &str = "state/subscribe";
pub const STATE_UNSUBSCRIBE: &str = "state/unsubscribe";
pub const DIAGNOSTICS_GET_RUNTIME: &str = "diagnostics/getRuntime";
pub const DIAGNOSTICS_RECORD_CLIENT_EVENTS: &str = "diagnostics/recordClientEvents";
pub const DIAGNOSTICS_LIST_SUPPORT_EXPORT: &str = "diagnostics/listSupportExport";
pub const DIAGNOSTICS_CREATE_SUPPORT_EXPORT: &str = "diagnostics/createSupportExport";
pub const SUPPORT_RECOVER_STUCK_SESSIONS: &str = "support/recoverStuckSessions";
pub const AGENT_PROBE: &str = "agent/probe";
pub const AGENT_AUTHENTICATE: &str = "agent/authenticate";
pub const AGENT_CANCEL_AUTHENTICATE: &str = "agent/cancelAuthenticate";
pub const AGENT_LOGOUT: &str = "agent/logout";
pub const AGENT_CHECK_FOR_UPDATES: &str = "agent/checkForUpdates";
pub const AGENT_REFRESH_ACCOUNT_LIMITS: &str = "agent/refreshAccountLimits";
pub const AGENT_LIST_SESSIONS: &str = "agent/listSessions";
pub const AGENT_CREATE_CUSTOM: &str = "agent/createCustom";
pub const AGENT_UPDATE_CUSTOM_METADATA: &str = "agent/updateCustomMetadata";
pub const AGENT_REPLACE_CUSTOM: &str = "agent/replaceCustom";
pub const AGENT_DELETE_CUSTOM: &str = "agent/deleteCustom";
pub const AGENT_SET_ENABLED: &str = "agent/setEnabled";
pub const SETTINGS_GET_AGENT_DETAILS: &str = "settings/getAgentDetails";
pub const SETTINGS_GET_MCP_SERVERS: &str = "settings/getMcpServers";
pub const MCP_GET_SERVER_DETAILS: &str = "mcp/getServerDetails";
pub const MCP_CREATE_SERVER: &str = "mcp/createServer";
pub const MCP_UPDATE_SERVER: &str = "mcp/updateServer";
pub const MCP_DELETE_SERVER: &str = "mcp/deleteServer";
pub const MCP_SET_SERVER_ENABLED: &str = "mcp/setServerEnabled";
pub const SETTINGS_GET_SKILLS: &str = "settings/getSkills";
pub const SETTINGS_GET_SKILL_DETAILS: &str = "settings/getSkillDetails";
pub const SETTINGS_GET_PREFERENCES: &str = "settings/getPreferences";
pub const SETTINGS_UPDATE_PREFERENCES: &str = "settings/updatePreferences";
pub const SETTINGS_UPDATE_NEW_TASK_DEFAULTS: &str = "settings/updateNewTaskDefaults";
pub const SETTINGS_GET_RUNTIME: &str = "settings/getRuntime";
pub const SETTINGS_UPDATE_RUNTIME: &str = "settings/updateRuntime";
pub const SETTINGS_RESET_TASK_HISTORY: &str = "settings/resetTaskHistory";
pub const DEVICES_CREATE_INVITE: &str = "devices/createInvite";
pub const DEVICES_CANCEL_INVITE: &str = "devices/cancelInvite";
pub const DEVICES_REMOVE: &str = "devices/remove";
pub const DEVICES_SET_RELAY: &str = "devices/setRelay";
pub const DEVICES_UPDATE_INFO: &str = "devices/updateInfo";
pub const DEVICES_RELAY_PEOPLE: &str = "devices/relayPeople";
pub const DEVICES_RELAY_ADD_PERSON: &str = "devices/relayAddPerson";
pub const DEVICES_RELAY_REVOKE_PERSON: &str = "devices/relayRevokePerson";
pub const TERMINALS_OPEN: &str = "terminals/open";
pub const TERMINALS_ATTACH: &str = "terminals/attach";
pub const TERMINALS_CLOSE: &str = "terminals/close";
pub const ATTACHMENT_LIST_ROOTS: &str = "attachment/listRoots";
pub const ATTACHMENT_LIST_DIRECTORY: &str = "attachment/listDirectory";
pub const ATTACHMENT_CREATE_FILE_REFERENCE: &str = "attachment/createFileReference";
pub const ATTACHMENT_CREATE_LOCAL_FILE_REFERENCES: &str = "attachment/createLocalFileReferences";
pub const ATTACHMENT_CREATE_PASTED_IMAGE: &str = "attachment/createPastedImage";
pub const ATTACHMENT_CREATE_EMBEDDED_CANDIDATE: &str = "attachment/createEmbeddedCandidate";
pub const ATTACHMENT_CONFIRM_EMBEDDED: &str = "attachment/confirmEmbedded";
pub const ATTACHMENT_REFRESH_HANDLES: &str = "attachment/refreshHandles";
pub const ATTACHMENT_RELEASE: &str = "attachment/release";
pub const ATTACHMENT_TRANSFER: &str = "attachment/transfer";
pub const ATTACHMENT_REVEAL: &str = "attachment/reveal";
pub const ATTACHMENT_REVEAL_SENT: &str = "attachment/revealSent";
pub const SHELL_RESOLVE_FILE_REVEAL: &str = "shell/resolveFileReveal";
pub const WORKSPACE_LIST_ROOTS: &str = "workspace/listRoots";
pub const WORKSPACE_LIST_DIRECTORY: &str = "workspace/listDirectory";
pub const WORKSPACE_CREATE_DIRECTORY: &str = "workspace/createDirectory";
pub const PROJECT_ADD: &str = "project/add";
pub const PROJECT_RENAME: &str = "project/rename";
pub const PROJECT_REMOVE: &str = "project/remove";
pub const PROJECT_REFRESH: &str = "project/refresh";
pub const WORKTREE_REFRESH: &str = "worktree/refresh";
pub const WORKTREE_CREATE: &str = "worktree/create";
pub const WORKTREE_RECREATE: &str = "worktree/recreate";
pub const WORKTREE_REMOVAL_PREFLIGHT: &str = "worktree/removalPreflight";
pub const WORKTREE_REMOVE: &str = "worktree/remove";
pub const WORKTREE_RENAME: &str = "worktree/rename";
pub const WORKTREE_RESOLVE_FOLDER: &str = "worktree/resolveFolder";
pub const WORKTREE_LINKED_TASKS: &str = "worktree/linkedTasks";
pub const TASK_ACQUIRE_IN_WORKTREE: &str = "task/acquireInWorktree";
pub const TASK_ACQUIRE: &str = "task/acquire";
pub const TASK_SEARCH_FILES: &str = "task/searchFiles";
pub const TASK_ADOPT_NATIVE_SESSION: &str = "task/adoptNativeSession";
pub const TASK_QUEUE_APPEND: &str = "task/queueAppend";
pub const TASK_QUEUE_REMOVE: &str = "task/queueRemove";
pub const TASK_QUEUE_TAKE: &str = "task/queueTake";
pub const TASK_QUEUE_MOVE: &str = "task/queueMove";
pub const TASK_QUEUE_RESUME: &str = "task/queueResume";
pub const TASK_SEND: &str = "task/send";
pub const TASK_RESOLVE_CONFIG_PREFERENCES: &str = "task/resolveConfigPreferences";
pub const TASK_SET_CONFIG_OPTION: &str = "task/setConfigOption";
pub const TASK_SET_PERMISSION_POLICY: &str = "task/setPermissionPolicy";
pub const TASK_SET_TITLE: &str = "task/setTitle";
pub const TASK_SET_PINNED: &str = "task/setPinned";
pub const TASK_CLOSE_PLAN: &str = "task/closePlan";
pub const TASK_TOOL_IMAGE_PREVIEW: &str = "task/toolImagePreview";
pub const TASK_IMAGE: &str = "task/image";
pub const TASK_AUDIO: &str = "task/audio";
pub const FILE_VIEWER_OPEN: &str = "fileViewer/open";
pub const FILE_VIEWER_OPEN_FROM_HANDLE: &str = "fileViewer/openFromHandle";
pub const FILE_VIEWER_REFRESH: &str = "fileViewer/refresh";
pub const FILE_VIEWER_RELEASE: &str = "fileViewer/release";
pub const TASK_CANCEL: &str = "task/cancel";
pub const TASK_STOP_BACKGROUND_COMMAND: &str = "task/stopBackgroundCommand";
pub const TASK_STOP_SUBAGENT: &str = "task/stopSubagent";
pub const TASK_OPEN: &str = "task/open";
pub const TASK_RELOAD_NATIVE_SESSION: &str = "task/reloadNativeSession";
pub const TASK_VISIT: &str = "task/visit";
pub const TASK_MARK_READ: &str = "task/markRead";
pub const TASK_CHAT_PAGE: &str = "task/chatPage";
pub const TASK_COMPOSER_HISTORY: &str = "task/composerHistory";
pub const TASK_LIST: &str = "task/list";
pub const TASK_NAVIGATION_REFRESH: &str = "taskNavigation/refresh";
pub const TASK_ATTENTION_WAIT: &str = "taskAttention/wait";
pub const NAVIGATION_SUBSCRIBE: &str = "navigation/subscribe";
pub const NAVIGATION_UPDATE: &str = "navigation/update";
pub const NAVIGATION_UNSUBSCRIBE: &str = "navigation/unsubscribe";
pub const TASK_NAVIGATION_SEARCH: &str = "taskNavigation/search";
pub const NATIVE_SESSION_ARCHIVE: &str = "nativeSession/archive";
pub const NATIVE_SESSION_SET_TITLE: &str = "nativeSession/setTitle";
pub const NATIVE_SESSION_SET_PINNED: &str = "nativeSession/setPinned";
pub const NATIVE_SESSION_RESTORE: &str = "nativeSession/restore";
pub const NATIVE_SESSION_DELETE: &str = "nativeSession/delete";
pub const NATIVE_SESSION_FORK: &str = "nativeSession/fork";
pub const TASK_RELEASE: &str = "task/release";
pub const TASK_ARCHIVE: &str = "task/archive";
pub const TASK_ARCHIVE_OLDER: &str = "task/archiveOlder";
pub const TASK_RESTORE: &str = "task/restore";

pub const CLIENT_METHODS: &[&str] = &[
    CLIENT_PROBE,
    CLIENT_INITIALIZE,
    CLIENT_CAPABILITIES_CHANGED,
    CLIENT_HEARTBEAT,
    CLIENT_DETACH,
    CLIENT_UPDATE_SHUTDOWN_PREPARE,
    CLIENT_UPDATE_SHUTDOWN_COMMIT,
    CLIENT_UPDATE_SHUTDOWN_ABORT,
    CLIENT_REPLACEMENT_IMPACT,
    PENDING_REQUEST_RESOLVE,
    STATE_SUBSCRIBE,
    STATE_UNSUBSCRIBE,
    DIAGNOSTICS_GET_RUNTIME,
    DIAGNOSTICS_RECORD_CLIENT_EVENTS,
    DIAGNOSTICS_LIST_SUPPORT_EXPORT,
    DIAGNOSTICS_CREATE_SUPPORT_EXPORT,
    SUPPORT_RECOVER_STUCK_SESSIONS,
    AGENT_PROBE,
    AGENT_AUTHENTICATE,
    AGENT_CANCEL_AUTHENTICATE,
    AGENT_LOGOUT,
    AGENT_CHECK_FOR_UPDATES,
    AGENT_REFRESH_ACCOUNT_LIMITS,
    AGENT_LIST_SESSIONS,
    AGENT_CREATE_CUSTOM,
    AGENT_UPDATE_CUSTOM_METADATA,
    AGENT_REPLACE_CUSTOM,
    AGENT_DELETE_CUSTOM,
    AGENT_SET_ENABLED,
    SETTINGS_GET_AGENT_DETAILS,
    SETTINGS_GET_MCP_SERVERS,
    MCP_GET_SERVER_DETAILS,
    MCP_CREATE_SERVER,
    MCP_UPDATE_SERVER,
    MCP_DELETE_SERVER,
    MCP_SET_SERVER_ENABLED,
    SETTINGS_GET_SKILLS,
    SETTINGS_GET_SKILL_DETAILS,
    SETTINGS_GET_PREFERENCES,
    SETTINGS_UPDATE_PREFERENCES,
    SETTINGS_UPDATE_NEW_TASK_DEFAULTS,
    SETTINGS_GET_RUNTIME,
    SETTINGS_UPDATE_RUNTIME,
    SETTINGS_RESET_TASK_HISTORY,
    DEVICES_CREATE_INVITE,
    DEVICES_CANCEL_INVITE,
    DEVICES_REMOVE,
    DEVICES_SET_RELAY,
    DEVICES_UPDATE_INFO,
    DEVICES_RELAY_PEOPLE,
    DEVICES_RELAY_ADD_PERSON,
    DEVICES_RELAY_REVOKE_PERSON,
    TERMINALS_OPEN,
    TERMINALS_ATTACH,
    TERMINALS_CLOSE,
    ATTACHMENT_LIST_ROOTS,
    ATTACHMENT_LIST_DIRECTORY,
    ATTACHMENT_CREATE_FILE_REFERENCE,
    ATTACHMENT_CREATE_LOCAL_FILE_REFERENCES,
    ATTACHMENT_CREATE_PASTED_IMAGE,
    ATTACHMENT_CREATE_EMBEDDED_CANDIDATE,
    ATTACHMENT_CONFIRM_EMBEDDED,
    ATTACHMENT_REFRESH_HANDLES,
    ATTACHMENT_RELEASE,
    ATTACHMENT_TRANSFER,
    ATTACHMENT_REVEAL,
    ATTACHMENT_REVEAL_SENT,
    SHELL_RESOLVE_FILE_REVEAL,
    WORKSPACE_LIST_ROOTS,
    WORKSPACE_LIST_DIRECTORY,
    WORKSPACE_CREATE_DIRECTORY,
    PROJECT_ADD,
    PROJECT_RENAME,
    PROJECT_REMOVE,
    PROJECT_REFRESH,
    WORKTREE_REFRESH,
    WORKTREE_CREATE,
    WORKTREE_RECREATE,
    WORKTREE_REMOVAL_PREFLIGHT,
    WORKTREE_REMOVE,
    WORKTREE_RENAME,
    WORKTREE_RESOLVE_FOLDER,
    WORKTREE_LINKED_TASKS,
    TASK_ACQUIRE_IN_WORKTREE,
    TASK_ACQUIRE,
    TASK_SEARCH_FILES,
    TASK_ADOPT_NATIVE_SESSION,
    TASK_QUEUE_APPEND,
    TASK_QUEUE_REMOVE,
    TASK_QUEUE_TAKE,
    TASK_QUEUE_MOVE,
    TASK_QUEUE_RESUME,
    TASK_SEND,
    TASK_SET_CONFIG_OPTION,
    TASK_RESOLVE_CONFIG_PREFERENCES,
    TASK_SET_PERMISSION_POLICY,
    TASK_SET_TITLE,
    TASK_SET_PINNED,
    TASK_CLOSE_PLAN,
    TASK_TOOL_IMAGE_PREVIEW,
    TASK_IMAGE,
    TASK_AUDIO,
    FILE_VIEWER_LIST_DIRECTORY,
    FILE_VIEWER_SEARCH,
    FILE_VIEWER_EXISTING_FILES,
    FILE_VIEWER_RESOLVE_REFERENCES,
    FILE_VIEWER_CHANGES,
    FILE_VIEWER_DIFF,
    FILE_VIEWER_OPEN,
    FILE_VIEWER_OPEN_FROM_HANDLE,
    FILE_VIEWER_REFRESH,
    FILE_VIEWER_RELEASE,
    TASK_CANCEL,
    TASK_STOP_BACKGROUND_COMMAND,
    TASK_STOP_SUBAGENT,
    TASK_OPEN,
    TASK_VISIT,
    TASK_MARK_READ,
    TASK_CHAT_PAGE,
    TASK_COMPOSER_HISTORY,
    TASK_LIST,
    TASK_NAVIGATION_REFRESH,
    NAVIGATION_SUBSCRIBE,
    NAVIGATION_UPDATE,
    NAVIGATION_UNSUBSCRIBE,
    TASK_NAVIGATION_SEARCH,
    TASK_ATTENTION_WAIT,
    NATIVE_SESSION_ARCHIVE,
    NATIVE_SESSION_SET_TITLE,
    NATIVE_SESSION_SET_PINNED,
    NATIVE_SESSION_RESTORE,
    NATIVE_SESSION_FORK,
    NATIVE_SESSION_DELETE,
    TASK_RELEASE,
    TASK_ARCHIVE,
    TASK_ARCHIVE_OLDER,
    TASK_RESTORE,
];
