import { act, create } from "react-test-renderer";
import { beforeEach, describe, expect, it, vi, type Mock } from "vitest";
import type {
  AppServerSession,
  AppServerStateObserver,
  SubscriptionScope,
  SubscriptionSnapshot,
} from "@openaide/app-server-client";

import { useSubagentSessions } from "./useSubagentSessions";

type Observer = { onSnapshot(snapshot: SubscriptionSnapshot): void };
const SUB = "subagent_11111111111111111111111111111111";

describe("useSubagentSessions", () => {
  let observers: Array<{ scope: SubscriptionScope; observer: Observer }>;
  let latest: ReturnType<typeof useSubagentSessions>;
  let connection: Pick<AppServerSession, "subscribeState">;
  let stopChat: Mock<() => void>;
  let subscribeChat: Mock<(subagentId: string) => () => void>;
  let taskId: string;

  beforeEach(() => {
    (globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
    observers = [];
    taskId = "task_1";
    stopChat = vi.fn<() => void>();
    subscribeChat = vi.fn<(subagentId: string) => () => void>(() => stopChat);
    connection = {
      subscribeState(scope: SubscriptionScope, observer: AppServerStateObserver) {
        const entry = { scope, observer: observer as Observer };
        observers.push(entry);
        return () => {
          observers = observers.filter((candidate) => candidate !== entry);
        };
      },
    } as unknown as Pick<AppServerSession, "subscribeState">;
  });

  function Probe() {
    latest = useSubagentSessions({ connection, enabled: true, subscribeChat, taskId });
    return null;
  }

  it("subscribes the catalog on mount and the selected Subagent's Chat through the store callback", () => {
    act(() => { create(<Probe />); });
    expect(observers.map(({ scope }) => scope.kind)).toEqual(["subagentCatalog"]);
    const catalog = observers[0]!;
    act(() => catalog.observer.onSnapshot(catalogSnapshot(1, 0)));
    expect(latest.catalog?.entries[0]?.name).toBe("Explorer");
    expect(subscribeChat).not.toHaveBeenCalled();

    act(() => latest.selectSubagent(SUB));
    expect(subscribeChat).toHaveBeenCalledExactlyOnceWith(SUB);
    expect(latest.selected?.subagentId).toBe(SUB);

    act(() => latest.selectSubagent(undefined));
    expect(stopChat).toHaveBeenCalledOnce();
    expect(latest.selected).toBeUndefined();
  });

  it("marks unseen activity of a Subagent that is not open and clears it on open", () => {
    act(() => { create(<Probe />); });
    const catalog = observers[0]!;
    act(() => catalog.observer.onSnapshot(catalogSnapshot(1, 0)));
    act(() => catalog.observer.onSnapshot(catalogSnapshot(2, 1)));
    expect(latest.unseen.has(SUB)).toBe(true);

    act(() => latest.selectSubagent(SUB));
    expect(latest.unseen.has(SUB)).toBe(false);
    act(() => catalog.observer.onSnapshot(catalogSnapshot(3, 2)));
    expect(latest.unseen.has(SUB)).toBe(false);
  });

  it("subscribes the Chat again on retry", () => {
    act(() => { create(<Probe />); });
    act(() => latest.selectSubagent(SUB));
    expect(subscribeChat).toHaveBeenCalledOnce();

    act(() => latest.retryChat());
    expect(stopChat).toHaveBeenCalledOnce();
    expect(subscribeChat).toHaveBeenCalledTimes(2);
  });

  it("drops the selection with its Task instead of subscribing the new Task to the old Subagent", () => {
    let renderer!: ReturnType<typeof create>;
    act(() => { renderer = create(<Probe />); });
    act(() => latest.selectSubagent(SUB));
    expect(subscribeChat).toHaveBeenCalledOnce();

    taskId = "task_2";
    act(() => renderer.update(<Probe />));
    expect(latest.selectedSubagentId).toBeUndefined();
    expect(subscribeChat).toHaveBeenCalledOnce();
    expect(stopChat).toHaveBeenCalledOnce();
  });
});

function catalogSnapshot(revision: number, historyRevision: number): SubscriptionSnapshot {
  return {
    kind: "subagentCatalog",
    catalog: {
      taskId: "task_1",
      revision,
      entries: [{
        subagentId: SUB,
        name: "Explorer",
        delegatedTask: "Inspect the code",
        status: "running",
        capabilities: { cancel: false, close: false },
        spawnedOrder: 1,
        historyRevision,
      }],
    },
  } as unknown as SubscriptionSnapshot;
}
