import type { ActivityStep, ChatMessage } from "@openaide/app-shell-contracts";
import { activityStepWithTitle } from "./activityLabels";

type ActivityChatMessage = ChatMessage & { message: Extract<ChatMessage["message"], { kind: "activity" }> };
type ActivityTextMessage = ChatMessage & {
  message: Extract<ChatMessage["message"], { kind: "agent_message" }>;
};
type ActivityRunMessage = ActivityChatMessage | ActivityTextMessage;
type ActivityRunProjection = { run: ActivityRunMessage[]; message: ChatMessage };

// Protocol projection preserves source-row identity. Keying the derived group by
// its first row lets React retain completed tool groups while only the live tail changes.
const activityRunProjections = new WeakMap<ActivityRunMessage, ActivityRunProjection>();

/**
 * A message the Agent marked as its final answer folds the progress before it from its first
 * chunk, streaming or confirmed, so the answer is never written below a column of notes. Walk
 * the merged window backwards so history paging and live updates agree. A new prompt, an
 * unmarked reply or an interruption always starts a separate exchange.
 */
export function coalesceAdjacentActivities(items: ChatMessage[]) {
  const merged: ChatMessage[] = [];
  let foldProgress = false;
  let index = items.length - 1;
  while (index >= 0) {
    const item = items[index];
    if (!isActivityRunItem(item, foldProgress)) {
      const message = item.message;
      if (message.kind === "user" || message.kind === "interruption") {
        foldProgress = false;
      } else if (message.kind === "agent_message" && message.role === "agent" && message.phase !== "commentary") {
        foldProgress = message.phase === "finalAnswer" || message.phase === "completedAnswer";
      }
      merged.push(item);
      index -= 1;
      continue;
    }

    const collectedRun: ActivityRunMessage[] = [];
    while (index >= 0 && isActivityRunItem(items[index], foldProgress)) {
      collectedRun.push(items[index] as ActivityRunMessage);
      index -= 1;
    }
    const run = withoutContainedReplayThoughtCopies(collectedRun.reverse());
    const first = run[0].message;
    // A single Tool or Thought already has a disclosure. A lone comment needs one.
    if (run.length > 1 || (first.kind === "agent_message" && first.phase === "commentary")) {
      merged.push(stableActivityRun(run));
    } else {
      merged.push(...run);
    }
  }
  return merged.reverse();
}

/** Hides malformed Codex load replays persisted before duplicate-stream normalization. */
function withoutContainedReplayThoughtCopies(run: ActivityRunMessage[]) {
  const sourcedThoughts = run.flatMap((item) => {
    if (item.message.kind !== "agent_message" || item.message.role !== "thought") return [];
    const sessionPrefix = sourcedThoughtSessionPrefix(item.message.id);
    return sessionPrefix ? [{ sessionPrefix, text: messageText(item.message) }] : [];
  });
  if (sourcedThoughts.length === 0) return run;
  return run.filter((item) => {
    if (item.message.kind !== "agent_message" || item.message.role !== "thought") return true;
    const sessionPrefix = replayThoughtSessionPrefix(item.message.id);
    if (!sessionPrefix) return true;
    const replayText = messageText(item.message);
    return !sourcedThoughts.some(
      (source) => source.sessionPrefix === sessionPrefix && source.text.includes(replayText),
    );
  });
}

function sourcedThoughtSessionPrefix(messageId: string) {
  const marker = messageId.indexOf(":thought:");
  if (marker < 0 || messageId.includes(":replay:thought:")) return undefined;
  return messageId.slice(0, marker);
}

function replayThoughtSessionPrefix(messageId: string) {
  const marker = messageId.indexOf(":replay:thought:");
  return marker < 0 ? undefined : messageId.slice(0, marker);
}

function stableActivityRun(run: ActivityRunMessage[]) {
  const first = run[0];
  const cached = activityRunProjections.get(first);
  if (cached && cached.run.length === run.length && cached.run.every((item, index) => item === run[index])) {
    return cached.message;
  }
  const message = coalesceActivityRun(run);
  activityRunProjections.set(first, { run, message });
  return message;
}

function coalesceActivityRun(run: ActivityRunMessage[]): ChatMessage {
  const first = run[0];
  const last = run.at(-1) ?? first;
  const activities = run.flatMap((item) => (item.message.kind === "activity" ? [item.message] : []));
  const steps = run.flatMap<ActivityStep>((item) => {
    const message = item.message;
    if (message.kind === "agent_message") {
      const text = messageText(message);
      return message.role === "agent"
        ? [{ kind: "commentary", message_id: message.id, text }]
        : [{ kind: "thought", message_id: message.id, text, streaming: false }];
    }
    const title = message.steps.length === 1 ? message.title : undefined;
    return message.steps.map((step) => activityStepWithTitle(step, title));
  });
  // The latest activity owns the live state; individual steps preserve failures.
  const status: ActivityChatMessage["message"]["status"] =
    activities.at(-1)?.status === "running" ? "running" : "completed";
  const firstActivity = activities[0];

  return {
    ...first,
    cursor: last.cursor,
    message_type: "activity",
    message: {
      ...(firstActivity ?? {
        kind: "activity" as const,
        id: first.message.id,
        title: "Tool activity",
        created_at: first.message.created_at,
      }),
      title: activityRunTitle(activities),
      status,
      collapsed: steps.some((step) => step.kind === "commentary")
        || (activities.length > 0 && activities.every((activity) => activity.collapsed)),
      steps,
    },
  };
}

function activityRunTitle(activities: Extract<ChatMessage["message"], { kind: "activity" }>[]) {
  if (activities.length === 0) return "Tool activity";
  if (activities.every(isCommandActivity)) return "Commands";
  if (activities.every(isTerminalInputActivity)) return "Terminal input";
  return "Tool activity";
}

function isActivityRunItem(item: ChatMessage, foldProgress: boolean): item is ActivityRunMessage {
  if (item.message.kind === "agent_message") {
    return (item.message.role === "thought" || (foldProgress && item.message.phase === "commentary"))
      && item.message.parts.every((part) => part.kind === "text");
  }
  if (item.message.kind !== "activity") return false;
  // Text-only outcome Activities describe the prompt itself, not a Tool. Keeping
  // them outside the adjacent Tool run prevents limits and refusals from being
  // relabelled as generic Tool activity.
  return item.message.steps.some((step) => step.kind !== "text")
    || isTerminalInputActivity(item.message);
}

function messageText(message: ActivityTextMessage["message"]) {
  return message.parts.map((part) => part.kind === "text" ? part.text : "").join("");
}

function isCommandActivity(activity: Extract<ChatMessage["message"], { kind: "activity" }>) {
  const first = activity.steps[0];
  if (first?.kind === "command") return true;
  if (first?.kind !== "tool") return false;
  const value = `${first.name} ${activity.title}`.toLowerCase();
  return first.name === "execute" || /\b(exec|command|shell|bash|terminal)\b/.test(value) || value.includes("exec_command");
}

function isTerminalInputActivity(activity: Extract<ChatMessage["message"], { kind: "activity" }>) {
  return activity.title.toLowerCase().includes("write_stdin");
}
