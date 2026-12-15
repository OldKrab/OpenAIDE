// @vitest-environment jsdom
import { afterEach, expect, it, vi } from "vitest";
import { CLIENT_USER_ACTIVITY } from "@openaide/app-server-client";
import { observeClientActivity, reportUserActivity } from "./clientActivity";

afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});

it("reports only focused client use and sends no input or periodic keepalive", () => {
  vi.useFakeTimers();
  const focus = vi.spyOn(document, "hasFocus").mockReturnValue(false);
  const notify = vi.fn();
  const stop = observeClientActivity(() => reportUserActivity({ notify }), vi.fn());
  window.dispatchEvent(new Event("wheel"));
  expect(notify).not.toHaveBeenCalled();
  focus.mockReturnValue(true);
  window.dispatchEvent(new Event("focus"));
  document.dispatchEvent(new KeyboardEvent("keydown", { key: "x" }));
  expect(notify.mock.calls).toEqual([[CLIENT_USER_ACTIVITY, { notificationClientId: expect.any(String) }]]);
  vi.advanceTimersByTime(125_000);
  expect(notify).toHaveBeenCalledTimes(1);
  document.dispatchEvent(new Event("pointerdown"));
  expect(notify).toHaveBeenCalledTimes(2);
  expect(notify.mock.calls[0]).toEqual(notify.mock.calls[1]);
  stop();
  vi.advanceTimersByTime(6_000);
  document.dispatchEvent(new Event("wheel"));
  window.dispatchEvent(new Event("focus"));
  expect(notify).toHaveBeenCalledTimes(2);
});

it("skips hidden surfaces and reports a closed transport without replaying input", () => {
  vi.spyOn(document, "hasFocus").mockReturnValue(true);
  const visibility = vi.spyOn(document, "visibilityState", "get").mockReturnValue("hidden");
  const failed = vi.fn();
  const notify = vi.fn(() => { throw new Error("closed"); });
  const stop = observeClientActivity(() => reportUserActivity({ notify }), failed);
  window.dispatchEvent(new Event("focus"));
  expect(notify).not.toHaveBeenCalled();
  visibility.mockReturnValue("visible");
  document.dispatchEvent(new Event("wheel"));
  expect(failed).toHaveBeenCalledOnce();
  stop();
});
