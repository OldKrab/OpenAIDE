use crate::methods::TASK_RESOLVE_CONFIG_PREFERENCES;
use crate::methods::{
    AGENT_AUTHENTICATE, AGENT_CANCEL_AUTHENTICATE, AGENT_CHECK_FOR_UPDATES, AGENT_CREATE_CUSTOM,
    AGENT_DELETE_CUSTOM, AGENT_LIST_SESSIONS, AGENT_LOGOUT, AGENT_PROBE,
    AGENT_REFRESH_ACCOUNT_LIMITS, AGENT_REPLACE_CUSTOM, AGENT_SET_ENABLED,
    AGENT_UPDATE_CUSTOM_METADATA, ATTACHMENT_CONFIRM_EMBEDDED,
    ATTACHMENT_CREATE_EMBEDDED_CANDIDATE, ATTACHMENT_CREATE_FILE_REFERENCE,
    ATTACHMENT_CREATE_LOCAL_FILE_REFERENCES, ATTACHMENT_CREATE_PASTED_IMAGE,
    ATTACHMENT_LIST_DIRECTORY, ATTACHMENT_LIST_ROOTS, ATTACHMENT_REFRESH_HANDLES,
    ATTACHMENT_RELEASE, ATTACHMENT_REVEAL, ATTACHMENT_REVEAL_SENT, ATTACHMENT_TRANSFER,
    CLIENT_CAPABILITIES_CHANGED, CLIENT_DETACH, CLIENT_HEARTBEAT, CLIENT_INITIALIZE, CLIENT_PROBE,
    CLIENT_REPLACEMENT_IMPACT, CLIENT_SECRET_KEYS_CHANGED, CLIENT_UPDATE_SHUTDOWN_ABORT,
    CLIENT_UPDATE_SHUTDOWN_COMMIT, CLIENT_UPDATE_SHUTDOWN_PREPARE,
    DIAGNOSTICS_CREATE_SUPPORT_EXPORT, DIAGNOSTICS_GET_RUNTIME, DIAGNOSTICS_LIST_SUPPORT_EXPORT,
    DIAGNOSTICS_RECORD_CLIENT_EVENTS, FILE_VIEWER_OPEN, FILE_VIEWER_OPEN_FROM_HANDLE,
    FILE_VIEWER_REFRESH, FILE_VIEWER_RELEASE, MCP_CREATE_SERVER, MCP_DELETE_SERVER,
    MCP_GET_SERVER_DETAILS, MCP_SET_SERVER_ENABLED, MCP_UPDATE_SERVER, NATIVE_SESSION_ARCHIVE,
    NATIVE_SESSION_DELETE, NATIVE_SESSION_FORK, NATIVE_SESSION_RESTORE, NATIVE_SESSION_SET_PINNED,
    NATIVE_SESSION_SET_TITLE, NAVIGATION_SUBSCRIBE, NAVIGATION_UNSUBSCRIBE, NAVIGATION_UPDATE,
    PENDING_REQUEST_RESOLVE, PROJECT_ADD, PROJECT_REFRESH, PROJECT_REMOVE, PROJECT_RENAME,
    SETTINGS_GET_AGENT_DETAILS, SETTINGS_GET_MCP_SERVERS, SETTINGS_GET_PREFERENCES,
    SETTINGS_GET_RUNTIME, SETTINGS_GET_SKILLS, SETTINGS_GET_SKILL_DETAILS,
    SETTINGS_RESET_TASK_HISTORY, SETTINGS_UPDATE_NEW_TASK_DEFAULTS, SETTINGS_UPDATE_PREFERENCES,
    SETTINGS_UPDATE_RUNTIME, SHELL_RESOLVE_FILE_REVEAL, STATE_SUBSCRIBE, STATE_UNSUBSCRIBE,
    SUPPORT_RECOVER_STUCK_SESSIONS, TASK_ACQUIRE, TASK_ACQUIRE_IN_WORKTREE,
    TASK_ADOPT_NATIVE_SESSION, TASK_ARCHIVE, TASK_ARCHIVE_OLDER, TASK_CANCEL, TASK_CHAT_PAGE,
    TASK_CLOSE_PLAN, TASK_COMPOSER_HISTORY, TASK_LIST, TASK_MARK_READ, TASK_NAVIGATION_REFRESH,
    TASK_NAVIGATION_SEARCH, TASK_OPEN, TASK_QUEUE_APPEND, TASK_QUEUE_MOVE, TASK_QUEUE_REMOVE,
    TASK_QUEUE_TAKE, TASK_RELEASE, TASK_RELOAD_NATIVE_SESSION, TASK_RESTORE, TASK_SEARCH_FILES,
    TASK_SEND, TASK_SET_CONFIG_OPTION, TASK_SET_PERMISSION_POLICY, TASK_SET_PINNED, TASK_SET_TITLE,
    TASK_STOP_BACKGROUND_COMMAND, TASK_STOP_SUBAGENT, TASK_TOOL_IMAGE_PREVIEW, TASK_VISIT,
    WORKSPACE_CREATE_DIRECTORY, WORKSPACE_LIST_DIRECTORY, WORKSPACE_LIST_ROOTS, WORKTREE_CREATE,
    WORKTREE_LINKED_TASKS, WORKTREE_RECREATE, WORKTREE_REFRESH, WORKTREE_REMOVAL_PREFLIGHT,
    WORKTREE_REMOVE, WORKTREE_RENAME, WORKTREE_RESOLVE_FOLDER,
};
use crate::methods::{
    DEVICES_CANCEL_INVITE, DEVICES_CREATE_INVITE, DEVICES_RELAY_ADD_PERSON, DEVICES_RELAY_PEOPLE,
    DEVICES_RELAY_REVOKE_PERSON, DEVICES_REMOVE, DEVICES_SET_RELAY, DEVICES_UPDATE_INFO,
    TASK_ATTENTION_WAIT, TASK_AUDIO, TASK_IMAGE, TERMINALS_ATTACH, TERMINALS_CLOSE, TERMINALS_OPEN,
};
use crate::methods::{
    FILE_VIEWER_CHANGES, FILE_VIEWER_DIFF, FILE_VIEWER_EXISTING_FILES, FILE_VIEWER_LIST_DIRECTORY,
    FILE_VIEWER_RESOLVE_REFERENCES, FILE_VIEWER_SEARCH,
};
use crate::server_requests::{
    SECRET_READ, SHELL_AUTH_TERMINAL, SHELL_OPEN_EXTERNAL, SHELL_REVEAL_FILE,
    SHELL_SHOW_NOTIFICATION,
};

pub(super) fn push_method_constants(output: &mut String) {
    output.push_str(&format!(
        "export const FILE_VIEWER_LIST_DIRECTORY = {:?} as const;\n",
        FILE_VIEWER_LIST_DIRECTORY
    ));
    output.push_str(&format!(
        "export const FILE_VIEWER_SEARCH = {:?} as const;\n",
        FILE_VIEWER_SEARCH
    ));
    output.push_str(&format!(
        "export const FILE_VIEWER_EXISTING_FILES = {:?} as const;\n",
        FILE_VIEWER_EXISTING_FILES
    ));
    output.push_str(&format!(
        "export const FILE_VIEWER_RESOLVE_REFERENCES = {:?} as const;\n",
        FILE_VIEWER_RESOLVE_REFERENCES
    ));
    output.push_str(&format!(
        "export const FILE_VIEWER_CHANGES = {:?} as const;\n",
        FILE_VIEWER_CHANGES
    ));
    output.push_str(&format!(
        "export const FILE_VIEWER_DIFF = {:?} as const;\n",
        FILE_VIEWER_DIFF
    ));
    output.push_str(&format!(
        "export const CLIENT_PROBE = {:?} as const;\n",
        CLIENT_PROBE
    ));
    output.push_str(&format!(
        "export const CLIENT_INITIALIZE = {:?} as const;\n",
        CLIENT_INITIALIZE
    ));
    output.push_str(&format!(
        "export const CLIENT_CAPABILITIES_CHANGED = {:?} as const;\n",
        CLIENT_CAPABILITIES_CHANGED
    ));
    output.push_str(&format!(
        "export const CLIENT_HEARTBEAT = {:?} as const;\n",
        CLIENT_HEARTBEAT
    ));
    output.push_str(&format!(
        "export const CLIENT_DETACH = {:?} as const;\n",
        CLIENT_DETACH
    ));
    output.push_str(&format!(
        "export const CLIENT_UPDATE_SHUTDOWN_PREPARE = {:?} as const;\n",
        CLIENT_UPDATE_SHUTDOWN_PREPARE
    ));
    output.push_str(&format!(
        "export const CLIENT_UPDATE_SHUTDOWN_COMMIT = {:?} as const;\n",
        CLIENT_UPDATE_SHUTDOWN_COMMIT
    ));
    output.push_str(&format!(
        "export const CLIENT_UPDATE_SHUTDOWN_ABORT = {:?} as const;\n",
        CLIENT_UPDATE_SHUTDOWN_ABORT
    ));
    output.push_str(&format!(
        "export const CLIENT_REPLACEMENT_IMPACT = {:?} as const;\n\n",
        CLIENT_REPLACEMENT_IMPACT
    ));
    output.push_str(&format!(
        "export const CLIENT_USER_ACTIVITY = {:?} as const;\n",
        crate::methods::CLIENT_USER_ACTIVITY
    ));
    output.push_str(&format!(
        "export const CLIENT_SECRET_KEYS_CHANGED = {:?} as const;\n\n",
        CLIENT_SECRET_KEYS_CHANGED
    ));
    output.push_str(&format!(
        "export const SYNC_NOTIFICATION = {:?} as const;\n\n",
        crate::global_state::SYNC_NOTIFICATION
    ));
    output.push_str(&format!(
        "export const PENDING_REQUEST_RESOLVE = {:?} as const;\n\n",
        PENDING_REQUEST_RESOLVE
    ));
    output.push_str(&format!(
        "export const STATE_SUBSCRIBE = {:?} as const;\n",
        STATE_SUBSCRIBE
    ));
    output.push_str(&format!(
        "export const STATE_UNSUBSCRIBE = {:?} as const;\n\n",
        STATE_UNSUBSCRIBE
    ));
    output.push_str(&format!(
        "export const DIAGNOSTICS_GET_RUNTIME = {:?} as const;\n\n",
        DIAGNOSTICS_GET_RUNTIME
    ));
    output.push_str(&format!(
        "export const DIAGNOSTICS_RECORD_CLIENT_EVENTS = {:?} as const;\n\n",
        DIAGNOSTICS_RECORD_CLIENT_EVENTS
    ));
    output.push_str(&format!(
        "export const DIAGNOSTICS_LIST_SUPPORT_EXPORT = {:?} as const;\n",
        DIAGNOSTICS_LIST_SUPPORT_EXPORT
    ));
    output.push_str(&format!(
        "export const DIAGNOSTICS_CREATE_SUPPORT_EXPORT = {:?} as const;\n\n",
        DIAGNOSTICS_CREATE_SUPPORT_EXPORT
    ));
    output.push_str(&format!(
        "export const SUPPORT_RECOVER_STUCK_SESSIONS = {:?} as const;\n\n",
        SUPPORT_RECOVER_STUCK_SESSIONS
    ));
    output.push_str(&format!(
        "export const AGENT_PROBE = {:?} as const;\n\n",
        AGENT_PROBE
    ));
    output.push_str(&format!(
        "export const AGENT_AUTHENTICATE = {:?} as const;\n",
        AGENT_AUTHENTICATE
    ));
    output.push_str(&format!(
        "export const AGENT_CANCEL_AUTHENTICATE = {:?} as const;\n",
        AGENT_CANCEL_AUTHENTICATE
    ));
    output.push_str(&format!(
        "export const AGENT_LOGOUT = {:?} as const;\n",
        AGENT_LOGOUT
    ));
    output.push_str(&format!(
        "export const AGENT_CHECK_FOR_UPDATES = {:?} as const;\n",
        AGENT_CHECK_FOR_UPDATES
    ));
    output.push_str(&format!(
        "export const AGENT_REFRESH_ACCOUNT_LIMITS = {:?} as const;\n",
        AGENT_REFRESH_ACCOUNT_LIMITS
    ));
    output.push_str(&format!(
        "export const AGENT_LIST_SESSIONS = {:?} as const;\n",
        AGENT_LIST_SESSIONS
    ));
    output.push_str(&format!(
        "export const AGENT_CREATE_CUSTOM = {:?} as const;\n",
        AGENT_CREATE_CUSTOM
    ));
    output.push_str(&format!(
        "export const AGENT_UPDATE_CUSTOM_METADATA = {:?} as const;\n",
        AGENT_UPDATE_CUSTOM_METADATA
    ));
    output.push_str(&format!(
        "export const AGENT_REPLACE_CUSTOM = {:?} as const;\n",
        AGENT_REPLACE_CUSTOM
    ));
    output.push_str(&format!(
        "export const AGENT_DELETE_CUSTOM = {:?} as const;\n",
        AGENT_DELETE_CUSTOM
    ));
    output.push_str(&format!(
        "export const AGENT_SET_ENABLED = {:?} as const;\n\n",
        AGENT_SET_ENABLED
    ));
    output.push_str(&format!(
        "export const SETTINGS_GET_AGENT_DETAILS = {:?} as const;\n",
        SETTINGS_GET_AGENT_DETAILS
    ));
    output.push_str(&format!(
        "export const SETTINGS_GET_MCP_SERVERS = {:?} as const;\n",
        SETTINGS_GET_MCP_SERVERS
    ));
    output.push_str(&format!(
        "export const MCP_GET_SERVER_DETAILS = {:?} as const;\n",
        MCP_GET_SERVER_DETAILS
    ));
    output.push_str(&format!(
        "export const MCP_CREATE_SERVER = {:?} as const;\n",
        MCP_CREATE_SERVER
    ));
    output.push_str(&format!(
        "export const MCP_UPDATE_SERVER = {:?} as const;\n",
        MCP_UPDATE_SERVER
    ));
    output.push_str(&format!(
        "export const MCP_DELETE_SERVER = {:?} as const;\n",
        MCP_DELETE_SERVER
    ));
    output.push_str(&format!(
        "export const MCP_SET_SERVER_ENABLED = {:?} as const;\n",
        MCP_SET_SERVER_ENABLED
    ));
    output.push_str(&format!(
        "export const SETTINGS_GET_SKILLS = {:?} as const;\n",
        SETTINGS_GET_SKILLS
    ));
    output.push_str(&format!(
        "export const SETTINGS_GET_SKILL_DETAILS = {:?} as const;\n",
        SETTINGS_GET_SKILL_DETAILS
    ));
    output.push_str(&format!(
        "export const SETTINGS_GET_PREFERENCES = {:?} as const;\n",
        SETTINGS_GET_PREFERENCES
    ));
    output.push_str(&format!(
        "export const SETTINGS_UPDATE_PREFERENCES = {:?} as const;\n",
        SETTINGS_UPDATE_PREFERENCES
    ));
    output.push_str(&format!(
        "export const SETTINGS_UPDATE_NEW_TASK_DEFAULTS = {:?} as const;\n",
        SETTINGS_UPDATE_NEW_TASK_DEFAULTS
    ));
    output.push_str(&format!(
        "export const SETTINGS_GET_RUNTIME = {:?} as const;\n",
        SETTINGS_GET_RUNTIME
    ));
    output.push_str(&format!(
        "export const SETTINGS_UPDATE_RUNTIME = {:?} as const;\n",
        SETTINGS_UPDATE_RUNTIME
    ));
    output.push_str(&format!(
        "export const SETTINGS_RESET_TASK_HISTORY = {:?} as const;\n\n",
        SETTINGS_RESET_TASK_HISTORY
    ));
    output.push_str(&format!(
        "export const DEVICES_CREATE_INVITE = {:?} as const;\n",
        DEVICES_CREATE_INVITE
    ));
    output.push_str(&format!(
        "export const DEVICES_CANCEL_INVITE = {:?} as const;\n",
        DEVICES_CANCEL_INVITE
    ));
    output.push_str(&format!(
        "export const DEVICES_REMOVE = {:?} as const;\n",
        DEVICES_REMOVE
    ));
    output.push_str(&format!(
        "export const DEVICES_SET_RELAY = {:?} as const;\n",
        DEVICES_SET_RELAY
    ));
    output.push_str(&format!(
        "export const DEVICES_UPDATE_INFO = {:?} as const;\n",
        DEVICES_UPDATE_INFO
    ));
    output.push_str(&format!(
        "export const DEVICES_RELAY_PEOPLE = {:?} as const;\n",
        DEVICES_RELAY_PEOPLE
    ));
    output.push_str(&format!(
        "export const DEVICES_RELAY_ADD_PERSON = {:?} as const;\n",
        DEVICES_RELAY_ADD_PERSON
    ));
    output.push_str(&format!(
        "export const DEVICES_RELAY_REVOKE_PERSON = {:?} as const;\n",
        DEVICES_RELAY_REVOKE_PERSON
    ));
    output.push_str(&format!(
        "export const TASK_ATTENTION_WAIT = {:?} as const;\n",
        TASK_ATTENTION_WAIT
    ));
    output.push_str(&format!(
        "export const TERMINALS_OPEN = {:?} as const;\n",
        TERMINALS_OPEN
    ));
    output.push_str(&format!(
        "export const TERMINALS_ATTACH = {:?} as const;\n",
        TERMINALS_ATTACH
    ));
    output.push_str(&format!(
        "export const TERMINALS_CLOSE = {:?} as const;\n",
        TERMINALS_CLOSE
    ));
    output.push_str(&format!(
        "export const TASK_IMAGE = {:?} as const;\n",
        TASK_IMAGE
    ));
    output.push_str(&format!(
        "export const TASK_AUDIO = {:?} as const;\n",
        TASK_AUDIO
    ));
    output.push_str(&format!(
        "export const ATTACHMENT_LIST_ROOTS = {:?} as const;\n",
        ATTACHMENT_LIST_ROOTS
    ));
    output.push_str(&format!(
        "export const ATTACHMENT_LIST_DIRECTORY = {:?} as const;\n",
        ATTACHMENT_LIST_DIRECTORY
    ));
    output.push_str(&format!(
        "export const ATTACHMENT_CREATE_FILE_REFERENCE = {:?} as const;\n",
        ATTACHMENT_CREATE_FILE_REFERENCE
    ));
    output.push_str(&format!(
        "export const ATTACHMENT_CREATE_LOCAL_FILE_REFERENCES = {:?} as const;\n",
        ATTACHMENT_CREATE_LOCAL_FILE_REFERENCES
    ));
    output.push_str(&format!(
        "export const ATTACHMENT_CREATE_PASTED_IMAGE = {:?} as const;\n\n",
        ATTACHMENT_CREATE_PASTED_IMAGE
    ));
    output.push_str(&format!(
        "export const ATTACHMENT_CREATE_EMBEDDED_CANDIDATE = {:?} as const;\n",
        ATTACHMENT_CREATE_EMBEDDED_CANDIDATE
    ));
    output.push_str(&format!(
        "export const ATTACHMENT_CONFIRM_EMBEDDED = {:?} as const;\n\n",
        ATTACHMENT_CONFIRM_EMBEDDED
    ));
    output.push_str(&format!(
        "export const ATTACHMENT_REFRESH_HANDLES = {:?} as const;\n",
        ATTACHMENT_REFRESH_HANDLES
    ));
    output.push_str(&format!(
        "export const ATTACHMENT_RELEASE = {:?} as const;\n\n",
        ATTACHMENT_RELEASE
    ));
    output.push_str(&format!(
        "export const ATTACHMENT_TRANSFER = {:?} as const;\n\n",
        ATTACHMENT_TRANSFER
    ));
    output.push_str(&format!(
        "export const ATTACHMENT_REVEAL = {:?} as const;\n\n",
        ATTACHMENT_REVEAL
    ));
    output.push_str(&format!(
        "export const ATTACHMENT_REVEAL_SENT = {:?} as const;\n\n",
        ATTACHMENT_REVEAL_SENT
    ));
    output.push_str(&format!(
        "export const SHELL_RESOLVE_FILE_REVEAL = {:?} as const;\n\n",
        SHELL_RESOLVE_FILE_REVEAL
    ));
    output.push_str(&format!(
        "export const WORKSPACE_LIST_ROOTS = {:?} as const;\n",
        WORKSPACE_LIST_ROOTS
    ));
    output.push_str(&format!(
        "export const WORKSPACE_LIST_DIRECTORY = {:?} as const;\n",
        WORKSPACE_LIST_DIRECTORY
    ));
    output.push_str(&format!(
        "export const WORKSPACE_CREATE_DIRECTORY = {:?} as const;\n\n",
        WORKSPACE_CREATE_DIRECTORY
    ));
    output.push_str(&format!(
        "export const PROJECT_ADD = {:?} as const;\n",
        PROJECT_ADD
    ));
    output.push_str(&format!(
        "export const PROJECT_RENAME = {:?} as const;\n",
        PROJECT_RENAME
    ));
    output.push_str(&format!(
        "export const PROJECT_REMOVE = {:?} as const;\n\n",
        PROJECT_REMOVE
    ));
    output.push_str(&format!(
        "export const PROJECT_REFRESH = {:?} as const;\n\n",
        PROJECT_REFRESH
    ));
    output.push_str(&format!(
        "export const WORKTREE_REFRESH = {:?} as const;\n",
        WORKTREE_REFRESH
    ));
    output.push_str(&format!(
        "export const WORKTREE_CREATE = {:?} as const;\n",
        WORKTREE_CREATE
    ));
    output.push_str(&format!(
        "export const WORKTREE_RECREATE = {:?} as const;\n",
        WORKTREE_RECREATE
    ));
    output.push_str(&format!(
        "export const WORKTREE_REMOVAL_PREFLIGHT = {:?} as const;\n",
        WORKTREE_REMOVAL_PREFLIGHT
    ));
    output.push_str(&format!(
        "export const WORKTREE_REMOVE = {:?} as const;\n",
        WORKTREE_REMOVE
    ));
    output.push_str(&format!(
        "export const WORKTREE_RENAME = {:?} as const;\n",
        WORKTREE_RENAME
    ));
    output.push_str(&format!(
        "export const WORKTREE_RESOLVE_FOLDER = {:?} as const;\n",
        WORKTREE_RESOLVE_FOLDER
    ));
    output.push_str(&format!(
        "export const WORKTREE_LINKED_TASKS = {:?} as const;\n\n",
        WORKTREE_LINKED_TASKS
    ));
    output.push_str(&format!(
        "export const TASK_ACQUIRE = {:?} as const;\n",
        TASK_ACQUIRE
    ));
    output.push_str(&format!(
        "export const TASK_ACQUIRE_IN_WORKTREE = {:?} as const;\n",
        TASK_ACQUIRE_IN_WORKTREE
    ));
    output.push_str(&format!(
        "export const TASK_SEARCH_FILES = {:?} as const;\n",
        TASK_SEARCH_FILES
    ));
    output.push_str(&format!(
        "export const TASK_ADOPT_NATIVE_SESSION = {:?} as const;\n",
        TASK_ADOPT_NATIVE_SESSION
    ));
    output.push_str(&format!(
        "export const TASK_SEND = {:?} as const;\n",
        TASK_SEND
    ));
    output.push_str(&format!(
        "export const TASK_QUEUE_APPEND = {:?} as const;\n",
        TASK_QUEUE_APPEND
    ));
    output.push_str(&format!(
        "export const TASK_QUEUE_REMOVE = {:?} as const;\n",
        TASK_QUEUE_REMOVE
    ));
    output.push_str(&format!(
        "export const TASK_QUEUE_TAKE = {:?} as const;\n",
        TASK_QUEUE_TAKE
    ));
    output.push_str(&format!(
        "export const TASK_QUEUE_MOVE = {:?} as const;\n",
        TASK_QUEUE_MOVE
    ));
    output.push_str(&format!(
        "export const TASK_QUEUE_RESUME = {:?} as const;\n",
        crate::methods::TASK_QUEUE_RESUME
    ));
    output.push_str(&format!(
        "export const TASK_RESOLVE_CONFIG_PREFERENCES = {:?} as const;\n",
        TASK_RESOLVE_CONFIG_PREFERENCES
    ));
    output.push_str(&format!(
        "export const TASK_SET_CONFIG_OPTION = {:?} as const;\n",
        TASK_SET_CONFIG_OPTION
    ));
    output.push_str(&format!(
        "export const TASK_SET_PERMISSION_POLICY = {:?} as const;\n",
        TASK_SET_PERMISSION_POLICY
    ));
    output.push_str(&format!(
        "export const TASK_SET_TITLE = {:?} as const;\n",
        TASK_SET_TITLE
    ));
    output.push_str(&format!(
        "export const TASK_SET_PINNED = {:?} as const;\n",
        TASK_SET_PINNED
    ));
    output.push_str(&format!(
        "export const TASK_CLOSE_PLAN = {:?} as const;\n",
        TASK_CLOSE_PLAN
    ));
    output.push_str(&format!(
        "export const TASK_TOOL_IMAGE_PREVIEW = {:?} as const;\n",
        TASK_TOOL_IMAGE_PREVIEW
    ));
    output.push_str(&format!(
        "export const FILE_VIEWER_OPEN = {:?} as const;\n",
        FILE_VIEWER_OPEN
    ));
    output.push_str(&format!(
        "export const FILE_VIEWER_OPEN_FROM_HANDLE = {:?} as const;\n",
        FILE_VIEWER_OPEN_FROM_HANDLE
    ));
    output.push_str(&format!(
        "export const FILE_VIEWER_REFRESH = {:?} as const;\n",
        FILE_VIEWER_REFRESH
    ));
    output.push_str(&format!(
        "export const FILE_VIEWER_RELEASE = {:?} as const;\n",
        FILE_VIEWER_RELEASE
    ));
    output.push_str(&format!(
        "export const TASK_CANCEL = {:?} as const;\n",
        TASK_CANCEL
    ));
    output.push_str(&format!(
        "export const TASK_STOP_BACKGROUND_COMMAND = {:?} as const;\n",
        TASK_STOP_BACKGROUND_COMMAND
    ));
    output.push_str(&format!(
        "export const TASK_STOP_SUBAGENT = {:?} as const;\n",
        TASK_STOP_SUBAGENT
    ));
    output.push_str(&format!(
        "export const TASK_OPEN = {:?} as const;\n",
        TASK_OPEN
    ));
    output.push_str(&format!(
        "export const TASK_RELOAD_NATIVE_SESSION = {:?} as const;\n",
        TASK_RELOAD_NATIVE_SESSION
    ));
    output.push_str(&format!(
        "export const TASK_VISIT = {:?} as const;\n",
        TASK_VISIT
    ));
    output.push_str(&format!(
        "export const TASK_MARK_READ = {:?} as const;\n",
        TASK_MARK_READ
    ));
    output.push_str(&format!(
        "export const TASK_CHAT_PAGE = {:?} as const;\n",
        TASK_CHAT_PAGE
    ));
    output.push_str(&format!(
        "export const TASK_COMPOSER_HISTORY = {:?} as const;\n",
        TASK_COMPOSER_HISTORY
    ));
    output.push_str(&format!(
        "export const TASK_LIST = {:?} as const;\n",
        TASK_LIST
    ));
    output.push_str(&format!(
        "export const TASK_NAVIGATION_SEARCH = {:?} as const;\n",
        TASK_NAVIGATION_SEARCH
    ));
    output.push_str(&format!(
        "export const TASK_NAVIGATION_REFRESH = {:?} as const;\n",
        TASK_NAVIGATION_REFRESH
    ));
    output.push_str(&format!(
        "export const NAVIGATION_SUBSCRIBE = {:?} as const;\n",
        NAVIGATION_SUBSCRIBE
    ));
    output.push_str(&format!(
        "export const NAVIGATION_UPDATE = {:?} as const;\n",
        NAVIGATION_UPDATE
    ));
    output.push_str(&format!(
        "export const NAVIGATION_UNSUBSCRIBE = {:?} as const;\n",
        NAVIGATION_UNSUBSCRIBE
    ));
    output.push_str(&format!(
        "export const NATIVE_SESSION_ARCHIVE = {:?} as const;\n",
        NATIVE_SESSION_ARCHIVE
    ));
    output.push_str(&format!(
        "export const NATIVE_SESSION_SET_TITLE = {:?} as const;\n",
        NATIVE_SESSION_SET_TITLE
    ));
    output.push_str(&format!(
        "export const NATIVE_SESSION_SET_PINNED = {:?} as const;\n",
        NATIVE_SESSION_SET_PINNED
    ));
    output.push_str(&format!(
        "export const NATIVE_SESSION_RESTORE = {:?} as const;\n",
        NATIVE_SESSION_RESTORE
    ));
    output.push_str(&format!(
        "export const NATIVE_SESSION_FORK = {:?} as const;\n",
        NATIVE_SESSION_FORK
    ));
    output.push_str(&format!(
        "export const NATIVE_SESSION_DELETE = {:?} as const;\n",
        NATIVE_SESSION_DELETE
    ));
    output.push_str(&format!(
        "export const TASK_RELEASE = {:?} as const;\n\n",
        TASK_RELEASE
    ));
    output.push_str(&format!(
        "export const TASK_ARCHIVE = {:?} as const;\n\nexport const TASK_ARCHIVE_OLDER = {:?} as const;\n\nexport const TASK_RESTORE = {:?} as const;\n\n",
        TASK_ARCHIVE,
        TASK_ARCHIVE_OLDER,
        TASK_RESTORE
    ));
    output.push_str(&format!(
        "export const SECRET_READ = {:?} as const;\n",
        SECRET_READ
    ));
    output.push_str(&format!(
        "export const SHELL_AUTH_TERMINAL = {:?} as const;\n",
        SHELL_AUTH_TERMINAL
    ));
    output.push_str(&format!(
        "export const SHELL_OPEN_EXTERNAL = {:?} as const;\n",
        SHELL_OPEN_EXTERNAL
    ));
    output.push_str(&format!(
        "export const SHELL_SHOW_NOTIFICATION = {:?} as const;\n",
        SHELL_SHOW_NOTIFICATION
    ));
    output.push_str(&format!(
        "export const SHELL_REVEAL_FILE = {:?} as const;\n\n",
        SHELL_REVEAL_FILE
    ));
}
