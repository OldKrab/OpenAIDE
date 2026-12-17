import {
  AGENT_CHECK_FOR_UPDATES,
  APP_SERVER_PROTOCOL_VERSION,
  CLIENT_USER_ACTIVITY,
  DEVICES_UPDATE_INFO,
  FILE_VIEWER_RESOLVE_REFERENCES,
  TASK_AUDIO,
  TASK_VISIT,
  type ClientNotificationMethod,
  type ProtocolMethod,
  type ProtocolVersion,
} from "./generated/protocol.js";

/** ADR-0062: every minor of this major is supported, including by already released servers. */
export const MINIMUM_SERVER_PROTOCOL: ProtocolVersion = {
  major: APP_SERVER_PROTOCOL_VERSION.major,
  minor: 0,
};

type Method = ProtocolMethod | ClientNotificationMethod;

// New outbound methods need a minimum. Optional response fields (such as Chat
// phases in 5.3) need only their normal absent-field handling.
const introduced: Partial<Record<Method, number>> = {
  [FILE_VIEWER_RESOLVE_REFERENCES]: 1,
  [TASK_AUDIO]: 2,
  [TASK_VISIT]: 6,
  [DEVICES_UPDATE_INFO]: 7,
  [CLIENT_USER_ACTIVITY]: 4,
  [AGENT_CHECK_FOR_UPDATES]: 5,
};

/** Consult the current baseline again after recovery, even for a queued request. */
export function supportsMethod(version: ProtocolVersion | undefined, method: Method): boolean {
  const minor = introduced[method];
  return minor === undefined || (version?.major === MINIMUM_SERVER_PROTOCOL.major && version.minor >= minor);
}
