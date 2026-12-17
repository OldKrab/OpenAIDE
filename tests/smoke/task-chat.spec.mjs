import { expect, test } from "@playwright/test";
import { readFile } from "node:fs/promises";
import path from "node:path";
import { encodedPng } from "./fixtures/png.mjs";
import { startFullStackHarness } from "./full-stack-harness.mjs";

test.describe.configure({ mode: "serial" });
test.setTimeout(120_000);

let harness;

test.beforeAll(async ({}, testInfo) => {
  testInfo.setTimeout(120_000);
  harness = await startFullStackHarness();
});

test.afterAll(async ({}, testInfo) => {
  testInfo.setTimeout(30_000);
  await harness?.close();
});

test.afterEach(async ({}, testInfo) => {
  if (testInfo.status !== testInfo.expectedStatus && harness) {
    // The App Server log explains server-side decisions, such as why a subscription got a full
    // baseline; the full-stack log holds only the web server's output.
    const diagnostics = await readFile(path.join(harness.stateRoot, "diagnostics/logs/openaide-app-server.jsonl"))
      .catch(() => Buffer.from("App Server log unavailable"));
    await testInfo.attach("app-server.jsonl", { body: diagnostics, contentType: "text/plain" });
    await testInfo.attach("full-stack.log", {
      body: Buffer.from(harness.logs.join("\n")),
      contentType: "text/plain",
    });
  }
});

for (const viewport of [{ width: 1440, height: 900 }, { width: 390, height: 844 }]) {
  test(`folds Codex progress as soon as the final answer starts at ${viewport.width}px`, async ({ page }, testInfo) => {
    await page.setViewportSize(viewport);
    await openPreparedNewTask(page);
    await harness.hold("message-phase");
    const prompt = "smoke:message-phase";
    const progress = page.getByText("Checking the project.", { exact: true });
    const second = page.getByText("Found the documentation.", { exact: true });
    const answer = page.getByText("The guide is ready.", { exact: true });
    const group = page.getByRole("button", { name: "Read files once, 2 progress updates" });
    try {
      await harness.hold("message-phase-answer");
      await send(page, prompt);
      // While the Agent works, its notes show in the Chat as steps, with nothing to copy.
      await expect(progress).toBeVisible();
      await expect(second).toBeVisible();
      await expect(page.locator(".chat-agent-block").filter({ hasText: "Checking the project." })
        .getByRole("button", { name: "Copy message" })).toHaveCount(0);
      await page.screenshot({ path: testInfo.outputPath("working.png") });
      await harness.release("message-phase-answer");
      // The turn is still running: the answer has started, but App Server has not confirmed it.
      await expect(answer).toBeVisible();
      await expect(group).toHaveAttribute("aria-expanded", "false");
      await expect(page.getByRole("paragraph").filter({ hasText: "Checking the project." })).toHaveCount(0);
      await page.screenshot({ path: testInfo.outputPath("answering.png") });
    } finally {
      await harness.release("message-phase-answer");
      await harness.release("message-phase");
    }
    await waitForReply(page, prompt);
    await expect(group).toHaveAttribute("aria-expanded", "false");
    await expect(answer).toBeVisible();
    await page.reload();
    await expect(group).toHaveAttribute("aria-expanded", "false");
    await group.click();
    await expect(progress).toBeVisible();
    await expect(second).toBeVisible();
    await expect(answer).toBeVisible();
    const read = page.getByRole("button", { name: /Read\s*README/ });
    await expect(read).toBeVisible();
    await expect.poll(async () => {
      const positions = await Promise.all([progress, read, second, answer].map(row => row.boundingBox()));
      return positions.every((row, index) => row && (!index || row.y > positions[index - 1].y));
    }).toBe(true);
    await page.screenshot({ path: testInfo.outputPath("expanded.png") });
    // A note is a step of the work: it can be quoted, but it is not an answer to copy.
    await progress.hover();
    const note = page.locator(".chat-agent-block").filter({ hasText: "Checking the project." });
    await expect(note.getByRole("button", { name: "Copy message" })).toHaveCount(0);
    await selectRenderedText(progress);
    await page.getByRole("button", { name: "Quote selected text" }).click();
    await expect(page.getByRole("textbox", { name: "Message" })).toContainText("> Checking the project.");
  });

  test(`restores latest after switching Tasks at ${viewport.width}px`, async ({ page }) => {
    await page.setViewportSize(viewport);
    await openPreparedNewTask(page);
    // App Server compacts a Chat at a turn end once 128 frames follow the last compaction, and a
    // copy older than a compaction resumes with the whole Chat (ADR-0086). These turns and the one
    // sent while the Task is away stay far below that, so the returning page can resume its copy.
    for (let index = 0; index < 8; index += 1) {
      const text = index === 4 ? "smoke:navigation-long-message" : `Scroll restoration message ${index}`;
      await send(page, text);
      await waitForReply(page, text);
    }
    const taskPath = new URL(page.url()).pathname;
    const taskId = taskPath.split("/").at(-1);
    const list = page.locator(".message-list");
    const distanceFromEnd = () => list.evaluate((element) => (
      element.scrollHeight - element.clientHeight - element.scrollTop
    ));
    await expect.poll(distanceFromEnd).toBeLessThanOrEqual(2);
    await list.hover();
    // A wheel scrolls asynchronously. Send one gesture and wait for its
    // effect: repeating it would compound and leave the list at an unknown offset.
    await page.mouse.wheel(0, -500);
    await expect.poll(distanceFromEnd).toBeGreaterThan(100);
    // Return by more than the distance travelled so reaching the end does not
    // depend on the exact offset the first gesture settled at.
    await page.mouse.wheel(0, 5_000);
    await expect.poll(distanceFromEnd).toBeLessThanOrEqual(2);

    // Exercise shell navigation without reloading the client or its scroll cache.
    await page.evaluate(() => {
      history.pushState(null, "", "/new-task");
      dispatchEvent(new PopStateEvent("popstate"));
    });
    await expect(page.getByLabel("New task")).toBeVisible();
    await send(page, "Another Task");
    await waitForReply(page, "Another Task");
    const otherClient = await page.context().newPage();
    try {
      await otherClient.goto(`${harness.baseUrl}${taskPath}`);
      await send(otherClient, "Message received while the Task was away");
      await waitForReply(otherClient, "Message received while the Task was away");
    } finally {
      await otherClient.close();
    }
    // App Server logs a subscription before answering it, so every earlier one is already here.
    const earlierSubscriptions = (await taskSubscriptionResolutions(taskId)).length;
    await page.evaluate((path) => {
      history.pushState(null, "", path);
      dispatchEvent(new PopStateEvent("popstate"));
    }, taskPath);
    await expect(page.getByRole("textbox", { name: "Message" })).toBeVisible();
    await expect(page.getByText("Message received while the Task was away").first()).toBeVisible();
    // The returning client resumes its retained copy instead of a complete baseline.
    await expect.poll(async () => (await taskSubscriptionResolutions(taskId)).slice(earlierSubscriptions))
      .toEqual([{ outcome: "deltas", fullReason: null }]);
    await expect.poll(distanceFromEnd).toBeLessThanOrEqual(2);
    const settledDistances = await list.evaluate(async (element) => {
      const distances = [];
      for (let frame = 0; frame < 30; frame += 1) {
        await new Promise(requestAnimationFrame);
        distances.push(element.scrollHeight - element.clientHeight - element.scrollTop);
      }
      return distances;
    });
    expect(Math.max(...settledDistances.slice(-10))).toBeLessThanOrEqual(2);
  });
}

for (const viewport of [{ width: 1440, height: 900 }, { width: 390, height: 844 }]) {
  test(`returns a reader to the same message after switching Tasks at ${viewport.width}px`, async ({ page }) => {
    await page.setViewportSize(viewport);
    await openPreparedNewTask(page);
    await send(page, "Another Task");
    await waitForReply(page, "Another Task");
    const otherTaskPath = new URL(page.url()).pathname;

    await openPreparedNewTask(page);
    for (let index = 0; index < 8; index += 1) {
      // Tall replies make measured rows differ from the virtualizer's estimate.
      const text = index % 2 === 0 ? `smoke:navigation-long-message ${index}` : `Reading restoration message ${index}`;
      await send(page, text);
      await waitForReply(page, text);
    }
    const taskPath = new URL(page.url()).pathname;
    const list = page.locator(".message-list");
    const distanceFromEnd = () => list.evaluate((element) => (
      element.scrollHeight - element.clientHeight - element.scrollTop
    ));
    await expect.poll(distanceFromEnd).toBeLessThanOrEqual(2);
    await list.hover();
    await page.mouse.wheel(0, -1_500);
    await expect.poll(distanceFromEnd).toBeGreaterThan(1_000);
    // The first message row in view and its top relative to the viewport.
    const readingPlace = () => list.evaluate((element) => {
      const viewportTop = element.getBoundingClientRect().top;
      const row = [...element.querySelectorAll(".message-list-virtual-row[data-row-key]")]
        .sort((left, right) => left.getBoundingClientRect().top - right.getBoundingClientRect().top)
        .find((candidate) => candidate.getBoundingClientRect().bottom > viewportTop);
      return row
        ? { key: row.dataset.rowKey, offset: Math.round(row.getBoundingClientRect().top - viewportTop) }
        : undefined;
    });
    // Resolves once Chat has held one offset for ten consecutive frames.
    const settle = () => list.evaluate(async (element) => {
      let last = element.scrollTop;
      for (let still = 0; still < 10;) {
        await new Promise(requestAnimationFrame);
        still = element.scrollTop === last ? still + 1 : 0;
        last = element.scrollTop;
      }
    });
    await settle();
    const before = await readingPlace();
    expect(before).toBeDefined();

    // Opening a Task this page has not loaded rebuilds Chat, which forgets the
    // measured heights of the first Task's rows.
    await page.evaluate((path) => {
      history.pushState(null, "", path);
      dispatchEvent(new PopStateEvent("popstate"));
    }, otherTaskPath);
    await expect(page.getByText("Another Task").first()).toBeVisible();
    await page.evaluate((path) => {
      history.pushState(null, "", path);
      dispatchEvent(new PopStateEvent("popstate"));
    }, taskPath);

    const atReadingPlace = (place) => place?.key === before.key && Math.abs(place.offset - before.offset) <= 2;
    await expect.poll(async () => atReadingPlace(await readingPlace())).toBe(true);
    // Later measurement must not move the reader off the restored message.
    await settle();
    expect(atReadingPlace(await readingPlace())).toBe(true);
  });
}

test("keeps a reader's position when they scroll during a follow", async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 900 });
  await openPreparedNewTask(page);
  for (let index = 0; index < 8; index += 1) {
    const text = index === 4 ? "smoke:navigation-long-message" : `Follow interruption message ${index}`;
    await send(page, text);
    await waitForReply(page, text);
  }
  const list = page.locator(".message-list");
  const distanceFromEnd = () => list.evaluate((element) => (
    element.scrollHeight - element.clientHeight - element.scrollTop
  ));
  await expect.poll(distanceFromEnd).toBeLessThanOrEqual(2);
  // Chat follows a viewport resize from its own observer. This observer is
  // registered later, so it runs in the same frame directly after that follow
  // and places the reader's input before the follow has settled. Real input
  // cannot be timed into that frame from outside the page.
  await list.evaluate((element) => {
    const observer = new ResizeObserver(() => {
      if (element.clientHeight === window.readerInputHeight) return;
      observer.disconnect();
      element.dispatchEvent(new WheelEvent("wheel", { bubbles: true, deltaY: -500 }));
      element.scrollTop -= 500;
      window.readerInputApplied = true;
    });
    window.readerInputHeight = element.clientHeight;
    observer.observe(element);
  });
  await page.setViewportSize({ width: 1440, height: 850 });
  await page.waitForFunction(() => window.readerInputApplied === true);
  await expect.poll(distanceFromEnd).toBeGreaterThan(100);
  // A later layout change must not resume the follow the reader interrupted.
  await page.setViewportSize({ width: 1440, height: 800 });
  await expect.poll(() => list.evaluate((element) => element.clientHeight < window.readerInputHeight - 60))
    .toBe(true);
  const distances = await list.evaluate(async (element) => {
    const samples = [];
    for (let frame = 0; frame < 30; frame += 1) {
      await new Promise(requestAnimationFrame);
      samples.push(element.scrollHeight - element.clientHeight - element.scrollTop);
    }
    return samples;
  });
  expect(Math.min(...distances)).toBeGreaterThan(100);
});

for (const viewport of [{ width: 1440, height: 900 }, { width: 390, height: 844 }]) {
  test(`schedules a message and retains it across reload at ${viewport.width}px`, async ({ page }, testInfo) => {
    await page.setViewportSize(viewport);
    await openPreparedNewTask(page);
    await send(page, "Start scheduling test");
    await waitForReply(page, "Start scheduling test");
    const editor = page.getByRole("textbox", { name: "Message" });
    await editor.fill("Review the results tomorrow");
    await page.getByRole("button", { name: "Send later", exact: true }).click();
    const picker = page.getByRole("dialog", { name: "Send later" });
    await expect(picker).toBeVisible();
    await picker.getByLabel("Send later", { exact: true }).fill("2100-01-01T09:30");
    const bounds = await picker.boundingBox();
    expect(bounds.x).toBeGreaterThanOrEqual(0);
    expect(bounds.x + bounds.width).toBeLessThanOrEqual(viewport.width);
    await page.screenshot({ path: testInfo.outputPath(`scheduled-${viewport.width}.png`), fullPage: true });
    await picker.getByRole("button", { name: "Schedule message" }).click();
    const queue = page.getByRole("region", { name: "Queued messages", exact: true });
    await expect(queue).toContainText("Review the results tomorrow");
    await expect(queue).toContainText("Scheduled:");
    await expect(editor).toHaveText("");
    await expect(page.getByLabel("Task chat").locator("p.chat-user").filter({ hasText: "Review the results tomorrow" })).toHaveCount(0);
    await page.reload();
    await expect(queue).toContainText("Review the results tomorrow");
    await send(page, "smoke:hold");
    await expect(page.getByLabel("Task chat").getByText("Waiting for steering", { exact: true })).toBeVisible();
    await editor.fill("Ordinary queued follow-up");
    await addToQueue(page, "click");
    const ordinary = queue.locator("li").filter({ hasText: "Ordinary queued follow-up" });
    await expect(ordinary).toBeVisible();
    await ordinary.getByRole("button", { name: "Delete queued message" }).click();
    await expect(ordinary).toHaveCount(0);
    await pressStop(page, "click");
    await expect(queue).toContainText("Paused after interrupted work");
    const schedule = queue.locator("time");
    expect(await schedule.evaluate((element) => element.scrollWidth <= element.clientWidth)).toBe(true);
    await page.screenshot({ path: testInfo.outputPath(`scheduled-queue-${viewport.width}.png`), fullPage: true });
    await queue.getByRole("button", { name: "Resume queue" }).click();
    await expect(queue).not.toContainText("Paused");
    await expect(queue).toContainText("Review the results tomorrow");
    await queue.getByRole("button", { name: "Send queued message now" }).click();
    await expect(page.getByLabel("Task chat").locator("p.chat-user").filter({ hasText: "Review the results tomorrow" })).toHaveText("Review the results tomorrow");
    await expect(queue).toHaveCount(0);
  });
}

test("keeps shared typography when an App Shell supplies body defaults", async ({ page }) => {
  await openPreparedNewTask(page);

  const body = page.locator("body");
  await expect(body).toHaveCSS("font-family", /Inter Variable/);
  await expect(body).toHaveCSS("font-size", "14px");

  // VS Code supplies lower-priority body typography; OpenAIDE must own the final App Shell result.
  await page.addStyleTag({
    content: ':where(body) { font-family: "Segoe UI", sans-serif; font-size: 13px; }',
  });

  await expect(body).toHaveCSS("font-family", /Inter Variable/);
  await expect(body).toHaveCSS("font-size", "14px");
});

test("pastes Windows multiline text without blank lines and undoes it as one edit", async ({ context, page }) => {
  await context.grantPermissions(["clipboard-read", "clipboard-write"], { origin: harness.baseUrl });
  await openPreparedNewTask(page);

  const composer = page.getByRole("textbox", { name: "Message" });
  await page.evaluate(async () => navigator.clipboard.writeText("alpha\r\nbeta\r\ngamma"));
  await composer.focus();
  await page.keyboard.press("Control+V");

  await expect.poll(() => composer.evaluate((element) => element.innerText))
    .toBe("alpha\nbeta\ngamma");

  await page.keyboard.press("Control+Z");

  await expect.poll(() => composer.evaluate((element) => element.innerText)).toBe("");
});

test("keeps the New Task form stable across constrained editor heights", async ({ page }) => {
  await page.setViewportSize({ width: 1_000, height: 525 });
  await openPreparedNewTask(page);

  const heading = page.getByRole("heading", { name: "What are we working on?" });
  const tallerTop = (await heading.boundingBox())?.y;
  await page.setViewportSize({ width: 1_000, height: 520 });
  const shorterTop = (await heading.boundingBox())?.y;

  expect(tallerTop).toBeDefined();
  expect(shorterTop).toBeDefined();
  expect(Math.abs(shorterTop - tallerTop)).toBeLessThanOrEqual(10);

  const surface = page.getByLabel("New task");
  await expect(surface).toHaveJSProperty("scrollTop", 0);
  await page.setViewportSize({ width: 1_000, height: 180 });
  const constrainedGeometry = await surface.evaluate((element) => ({
    clientWidth: element.clientWidth,
    scrollWidth: element.scrollWidth,
    clientHeight: element.clientHeight,
    scrollHeight: element.scrollHeight,
  }));
  expect(constrainedGeometry.scrollWidth).toBe(constrainedGeometry.clientWidth);
  expect(constrainedGeometry.scrollHeight).toBeGreaterThan(constrainedGeometry.clientHeight);
  await surface.evaluate((element) => { element.scrollTop = element.scrollHeight; });
  expect(await surface.evaluate((element) => element.scrollTop)).toBeGreaterThan(0);
});

test("keeps wrapped Plan entries readable at desktop and narrow widths", async ({ page }) => {
  await page.setViewportSize({ width: 1_180, height: 700 });
  await openPreparedNewTask(page);
  await send(page, "smoke:long-plan-layout");
  await expect(page.getByText("Long Plan rendered", { exact: true })).toBeVisible();

  const planTrigger = page.locator(".task-plan-drawer-trigger");
  await expect(planTrigger).toBeVisible();
  if (await planTrigger.getAttribute("aria-expanded") !== "true") await planTrigger.click();
  const desktopPlan = page.locator(".task-plan-drawer[data-open='true'] .agent-plan");
  await expect(desktopPlan).toBeVisible();
  expectPlanEntriesReadable(await planEntryLayout(desktopPlan));

  await page.setViewportSize({ width: 1_800, height: 900 });
  const widePlan = page.locator(".task-plan-column .agent-plan");
  await expect(widePlan).toBeVisible();
  expectPlanEntriesReadable(await planEntryLayout(widePlan));

  await page.setViewportSize({ width: 390, height: 844 });
  const narrowPlan = page.locator(".task-plan-drawer[data-open='true'] .agent-plan");
  await expect(narrowPlan).toBeVisible();
  expectPlanEntriesReadable(await planEntryLayout(narrowPlan));
});

test("keeps User message navigation clear of the persistent Plan", async ({ page }) => {
  await page.setViewportSize({ width: 1_800, height: 900 });
  await openPreparedNewTask(page);
  await send(page, "smoke:long-plan-layout");
  await expect(page.getByText("Long Plan rendered", { exact: true })).toBeVisible();
  await send(page, "A second User message makes navigation available beside Plan.");
  await expect(page.getByLabel("Task status: Idle")).toBeVisible();

  const conversation = page.locator(".task-conversation");
  // Idle may still describe the previous turn before the second Send is projected.
  await expect(conversation.locator(".user-message-navigator")).toBeVisible();
  await expect(conversation.locator(".task-plan-column .agent-plan")).toBeVisible();
  const geometry = await conversation.evaluate((conversation) => {
    const railBounds = conversation.querySelector(".user-message-navigator")?.getBoundingClientRect();
    const planBounds = conversation.querySelector(".task-plan-column .agent-plan")?.getBoundingClientRect();
    if (!railBounds || !planBounds) throw new Error("Wide Chat ancillary geometry is incomplete.");
    return { planLeft: planBounds.left, railRight: railBounds.right };
  });
  expect(geometry.railRight).toBeLessThanOrEqual(geometry.planLeft);
});

test("creates a New Task, sends once, streams Chat, tools, and Agent title", async ({ page }) => {
  await openPreparedNewTask(page);
  await send(page, "smoke:basic");

  const chat = page.getByLabel("Task chat");
  await expect(page).toHaveURL(/\/task\/task_/);
  const userMessage = chat.locator("p.chat-user").filter({ hasText: "smoke:basic" });
  await expect(userMessage).toHaveText("smoke:basic");
  const userMessageAlignment = await userMessage.evaluate((element) => {
    const block = element.closest(".chat-user-block");
    const virtualRow = element.closest(".message-list-virtual-row");
    if (!block || !virtualRow) throw new Error("Virtualized User message structure is incomplete.");
    // The row owns the reading gutter as padding, so the message aligns to its content edge.
    const rowContentRight = virtualRow.getBoundingClientRect().right - Number.parseFloat(getComputedStyle(virtualRow).paddingRight);
    return rowContentRight - block.getBoundingClientRect().right;
  });
  expect(userMessageAlignment).toBeCloseTo(0, 0);
  await expect(chat.getByText("Smoke answer", { exact: true })).toBeVisible();
  await expect(chat.locator(".task-header-title > strong")).toHaveText("Smoke task");
  const activitySummary = page.getByRole("button", { name: "Read files once, thought" });
  await page.setViewportSize({ width: 1_440, height: 900 });
  await expect(activitySummary).toBeVisible();
  await page.setViewportSize({ width: 390, height: 844 });
  await expect(activitySummary).toBeVisible();
  await page.setViewportSize({ width: 1_440, height: 900 });
  await activitySummary.click();
  const readStep = chat.locator(".activity-step").filter({
    has: page.locator(".activity-step-semantic-action", { hasText: /^Read$/ }),
  }).filter({
    has: page.locator(".activity-step-semantic-subject", { hasText: /^README\.md$/ }),
  });
  await expect(readStep).toBeVisible();
  await expect(page.getByLabel("Task status: Idle")).toBeVisible();
  await expect(page.getByRole("textbox", { name: "Message" })).toHaveText("");
});

test("puts the created Task in place of its New Task in browser history", async ({ page }) => {
  await openPreparedNewTask(page);
  const entries = await page.evaluate(() => history.length);
  await send(page, "smoke:basic");
  await expect(page).toHaveURL(/\/task\/task_/);
  // Back from the new Task must not land on the spent, empty New Task.
  expect(await page.evaluate(() => history.length)).toBe(entries);
});

test("navigates User messages with a desktop rail and mobile header picker", async ({ page }) => {
  await page.setViewportSize({ width: 1_440, height: 760 });
  await openPreparedNewTask(page);
  const prompts = Array.from(
    { length: 21 },
    (_, index) => index === 14
      ? `smoke:navigation-long-message ${"This is a deliberately oversized User message for preview coverage. ".repeat(60)}`
      : index === 0
        ? "update it"
        : `Navigation question ${index + 1}: preserve the reader's place in this long Task Chat.`,
  );
  for (const prompt of prompts.slice(0, 5)) {
    await send(page, prompt);
    await expect(page.getByLabel("Task status: Idle")).toBeVisible();
  }

  const rail = page.locator(".user-message-navigator");
  await expect(rail).toBeVisible();
  const shortRailAlignment = await rail.evaluate((element) => {
    const markers = [...element.querySelectorAll(".user-message-position-marker")];
    const firstMarker = markers.at(0)?.getBoundingClientRect();
    const lastMarker = markers.at(-1)?.getBoundingClientRect();
    const railBounds = element.getBoundingClientRect();
    if (!firstMarker || !lastMarker) throw new Error("User-message markers are missing.");
    return {
      markerCenter: (firstMarker.top + lastMarker.bottom) / 2,
      railCenter: (railBounds.top + railBounds.bottom) / 2,
    };
  });
  expect(shortRailAlignment.markerCenter).toBeCloseTo(shortRailAlignment.railCenter, 0);

  for (const prompt of prompts.slice(5)) {
    await send(page, prompt);
    await expect(page.getByLabel("Task status: Idle")).toBeVisible();
  }

  await expect(rail.locator(".user-message-position-marker")).toHaveCount(prompts.length);
  const railScroll = rail.locator(".user-message-navigator-scroll");
  await railScroll.evaluate((element) => {
    element.scrollTop = 0;
    element.dispatchEvent(new Event("scroll"));
  });
  await expect(railScroll).toHaveAttribute("data-at-scroll-start", "true");
  await railScroll.evaluate((element) => {
    element.scrollTop = element.scrollHeight;
    element.dispatchEvent(new Event("scroll"));
  });
  await expect(railScroll).toHaveAttribute("data-at-scroll-end", "true");
  const railAndChat = await page.locator(".message-list-shell").evaluate((shell) => {
    const railBounds = shell.querySelector(".user-message-navigator")?.getBoundingClientRect();
    const firstMessageBounds = shell.querySelector(".chat-agent-block, .chat-user-block")?.getBoundingClientRect();
    const messageListBounds = shell.querySelector(".message-list")?.getBoundingClientRect();
    if (!railBounds || !firstMessageBounds || !messageListBounds) {
      throw new Error("User-message navigation geometry is incomplete.");
    }
    return {
      messageRight: firstMessageBounds.right,
      railLeft: railBounds.left,
      railRight: railBounds.right,
      railTop: railBounds.top,
      scrollRight: messageListBounds.right,
    };
  });
  expect(railAndChat.railLeft).toBeGreaterThanOrEqual(railAndChat.messageRight);
  expect(railAndChat.railRight).toBeLessThan(railAndChat.scrollRight - 12);
  expect(railAndChat.railTop).toBeGreaterThanOrEqual(0);

  const markers = rail.locator(".user-message-position-marker");
  await page.locator(".task-header").hover();
  const restingWidth = (await markers.first().locator("span").boundingBox())?.width;
  await markers.first().hover();
  const preview = rail.locator(".user-message-navigator-preview");
  await expect.poll(async () => Number.parseFloat(await preview.evaluate(
    (element) => getComputedStyle(element).opacity,
  ))).toBeGreaterThan(0.9);
  await expect(preview).toContainText(prompts[0]);
  const shortPreviewBounds = await preview.boundingBox();
  const shortMarkerBounds = await markers.first().locator("span").boundingBox();
  expect(shortPreviewBounds).toBeDefined();
  expect(shortMarkerBounds).toBeDefined();
  expect(shortPreviewBounds.x + shortPreviewBounds.width)
    .toBeLessThan(shortMarkerBounds.x + shortMarkerBounds.width);
  expect(shortMarkerBounds.y + shortMarkerBounds.height / 2)
    .toBeGreaterThan(shortPreviewBounds.y);
  expect(shortMarkerBounds.y + shortMarkerBounds.height / 2)
    .toBeLessThan(shortPreviewBounds.y + shortPreviewBounds.height);

  await markers.nth(14).hover();
  await expect(preview).toContainText("deliberately oversized User message");
  const longPreviewBounds = await preview.boundingBox();
  expect(longPreviewBounds).toBeDefined();
  expect(longPreviewBounds.width).toBeGreaterThan(shortPreviewBounds.width);
  expect(await preview.locator(".user-message-navigator-preview-content").evaluate(
    (element) => element.scrollHeight > element.clientHeight,
  )).toBe(true);

  await markers.first().hover();
  const expandedWidth = (await markers.first().locator("span").boundingBox())?.width;
  const railCursorStates = await rail.evaluate((element) => ({
    gap: getComputedStyle(element.querySelector(".user-message-position-track")).cursor,
    line: getComputedStyle(element.querySelector(".user-message-position-marker > span")).cursor,
    marker: getComputedStyle(element.querySelector(".user-message-position-marker")).cursor,
    scrollSurface: getComputedStyle(element.querySelector(".user-message-navigator-scroll")).cursor,
  }));
  expect(new Set(Object.values(railCursorStates))).toEqual(new Set(["pointer"]));
  expect(restingWidth).toBeDefined();
  expect(expandedWidth).toBeGreaterThan(restingWidth);
  await page.locator(".task-header").hover();
  await expect.poll(async () => Number.parseFloat(await preview.evaluate(
    (element) => getComputedStyle(element).opacity,
  ))).toBeLessThan(0.1);
  await expect.poll(async () => (await markers.first().locator("span").boundingBox())?.width)
    .toBeCloseTo(restingWidth, 0);

  await page.reload();
  await expect(rail.locator(".user-message-position-marker")).toHaveCount(prompts.length);
  const cdp = await page.context().newCDPSession(page);
  await cdp.send("Emulation.setCPUThrottlingRate", { rate: 2 });
  await prepareUserMessageNavigationObservation(page, 0, prompts[0]);
  await markers.first().click();
  const distantNavigation = await page.evaluate(() => window.__openaideNavigationFinished);
  const distantPaintedPositions = expectSmoothNavigation(distantNavigation, 18);

  await prepareUserMessageNavigationObservation(page, 1, prompts[1]);
  await markers.nth(1).click();
  const adjacentNavigation = await page.evaluate(() => window.__openaideNavigationFinished);
  const adjacentPaintedPositions = expectSmoothNavigation(adjacentNavigation, 12);
  // Navigation uses the same painted-step budget for nearby and distant
  // messages. Under throttling, a costly range may stretch a frame instead
  // of skipping it and exposing an empty virtualized viewport.
  expect(Math.abs(adjacentPaintedPositions - distantPaintedPositions)).toBeLessThanOrEqual(2);
  await cdp.send("Emulation.setCPUThrottlingRate", { rate: 1 });

  const fourthMarker = markers.nth(3);
  await fourthMarker.click();
  await expect(page.locator(
    '.message-list-virtual-row[data-user-message-navigation-target="true"] .chat-user',
  )).toHaveText(prompts[3]);
  await fourthMarker.press("ArrowUp");
  await expect(page.locator(
    '.message-list-virtual-row[data-user-message-navigation-target="true"] .chat-user',
  )).toHaveText(prompts[2]);
  await expect(fourthMarker).toBeFocused();
  await fourthMarker.press("End");
  await expect(rail.locator('.user-message-position-marker[aria-current="true"]')).toHaveAttribute(
    "aria-label",
    new RegExp(`User message 21 of 21: ${prompts.at(-1)}`),
  );

  await page.setViewportSize({ width: 390, height: 760 });
  await expect(rail).toHaveCount(0);
  // On a phone the picker is a row in the Task bar's More menu, just under the bar.
  await page.getByRole("button", { name: "More Task actions" }).click();
  const mobilePicker = page.getByRole("button", { name: "Jump to a message", exact: true });
  await expect(mobilePicker).toBeVisible();
  const pickerBounds = await mobilePicker.boundingBox();
  const barBounds = await page.locator(".mobile-workbench-bar").boundingBox();
  expect(pickerBounds.width).toBeGreaterThanOrEqual(44);
  expect(pickerBounds.height).toBeGreaterThanOrEqual(44);
  expect(pickerBounds.y).toBeGreaterThanOrEqual(barBounds.y + barBounds.height);
  expect(pickerBounds.y + pickerBounds.height).toBeLessThanOrEqual(760);
  await mobilePicker.click();
  // The list replaces the menu's rows rather than opening over them.
  const dialog = page.getByRole("group", { name: "Jump to a message" });
  await expect(dialog).toBeVisible();
  await expect(page.getByRole("switch", { name: "Auto-approve permissions" })).toHaveCount(0);
  const dialogBounds = await dialog.boundingBox();
  expect(dialogBounds.x).toBeGreaterThanOrEqual(0);
  expect(dialogBounds.x + dialogBounds.width).toBeLessThanOrEqual(390);
  expect(dialogBounds.y + dialogBounds.height).toBeLessThanOrEqual(760);
  const mobileMessages = dialog.locator(".user-message-picker-list button[title]");
  await expect(mobileMessages).toHaveCount(21);
  await prepareUserMessageNavigationObservation(page, 2, prompts[2], ".user-message-picker-list button[title]");
  await mobileMessages.nth(2).click();
  const narrowNavigation = await page.evaluate(() => window.__openaideNavigationFinished);
  expectSmoothNavigation(narrowNavigation, 18, false);
  await expect(dialog).toHaveCount(0);
  await expect(page.locator('.message-list-virtual-row[data-user-message-navigation-target="true"] .chat-user')).toHaveText(prompts[2]);
  // The menu closed with the jump, so it does not cover the message.
  await expect(page.locator("#mobile-task-more")).toBeHidden();
  await page.getByRole("button", { name: "More Task actions", exact: true }).click();
  await mobilePicker.click();
  await page.keyboard.press("Escape");
  await expect(dialog).toHaveCount(0);
});

async function prepareUserMessageNavigationObservation(page, markerIndex, destination, selector = ".user-message-position-marker") {
  await page.evaluate(({ destination, index, selector }) => {
    const messageList = document.querySelector(".message-list");
    const destinationMarker = document.querySelectorAll(selector)[index];
    if (!messageList || !destinationMarker) throw new Error("Task Chat navigation surface is missing.");
    destinationMarker.addEventListener("click", () => {
      const startedAt = performance.now();
      const initialScrollTop = messageList.scrollTop;
      const samples = [{
        at: 0,
        indicatorTop: currentIndicatorTop(),
        indicatorTransitioning: indicatorIsTransitioning(),
        scrollTop: initialScrollTop,
        visibleRows: visibleChatRowCount(messageList),
      }];
      window.__openaideNavigationFinished = new Promise((resolve) => {
        let hasMoved = false;
        let previousScrollTop = initialScrollTop;
        let stableFrames = 0;
        const observeDestination = () => {
          samples.push({
            at: performance.now() - startedAt,
            indicatorTop: currentIndicatorTop(),
            indicatorTransitioning: indicatorIsTransitioning(),
            scrollTop: messageList.scrollTop,
            visibleRows: visibleChatRowCount(messageList),
          });
          hasMoved ||= Math.abs(messageList.scrollTop - initialScrollTop) > 0.5;
          // Found by its text: the App's target mark ends on a timer, which a
          // throttled scroll can outlast before the row has even mounted.
          const target = [...messageList.querySelectorAll(".chat-user")]
            .find((message) => message.textContent.trim() === destination);
          const listBounds = messageList.getBoundingClientRect();
          const targetBounds = target?.getBoundingClientRect();
          const destinationVisible = targetBounds
            && targetBounds.bottom > listBounds.top
            && targetBounds.top < listBounds.bottom;
          stableFrames = hasMoved && destinationVisible && Math.abs(messageList.scrollTop - previousScrollTop) < 0.5
            ? stableFrames + 1
            : 0;
          previousScrollTop = messageList.scrollTop;
          if (stableFrames >= 2) {
            resolve({
              duration: performance.now() - startedAt,
              finalScrollTop: messageList.scrollTop,
              initialScrollTop,
              samples,
            });
          } else {
            requestAnimationFrame(observeDestination);
          }
        };
        requestAnimationFrame(observeDestination);
      });
    }, { capture: true, once: true });

    function visibleChatRowCount(viewport) {
      const bounds = viewport.getBoundingClientRect();
      return [...viewport.querySelectorAll(".message-list-virtual-row")].filter((row) => {
        const rowBounds = row.getBoundingClientRect();
        return rowBounds.bottom > bounds.top && rowBounds.top < bounds.bottom;
      }).length;
    }

    function currentIndicatorTop() {
      return document.querySelector(".user-message-current-indicator")?.getBoundingClientRect().top;
    }

    function indicatorIsTransitioning() {
      return document.querySelector(".user-message-current-indicator")?.getAnimations()
        .some((animation) => animation.transitionProperty === "transform") ?? false;
    }
  }, { destination, index: markerIndex, selector });
}

function expectSmoothNavigation(navigation, minimumPaintedPositions, hasRail = true) {
  const lowerBound = Math.min(navigation.initialScrollTop, navigation.finalScrollTop);
  const upperBound = Math.max(navigation.initialScrollTop, navigation.finalScrollTop);
  const intermediateSamples = navigation.samples.filter(
    ({ scrollTop }) => scrollTop > lowerBound + 1 && scrollTop < upperBound - 1,
  );
  const paintedPositions = new Set(
    intermediateSamples.map(({ scrollTop }) => Math.round(scrollTop)),
  ).size;
  expect(paintedPositions).toBeGreaterThanOrEqual(minimumPaintedPositions);
  expect(intermediateSamples.filter(({ visibleRows }) => visibleRows === 0),
    "Every intermediate navigation frame must contain Chat rows").toEqual([]);
  if (hasRail) {
    // A running transform transition proves the selector animates, and its
    // resting place proves it moved. Counting its positions cannot prove more:
    // the easing covers most of the distance early, so under throttling one
    // long frame can skip every intermediate position.
    expect(navigation.samples.some(({ indicatorTransitioning }) => indicatorTransitioning),
      "The current-message indicator must move by its transform transition").toBe(true);
    expect(new Set(navigation.samples
      .map(({ indicatorTop }) => Math.round(indicatorTop ?? 0))
      .filter(Boolean)).size, "The current-message indicator must leave its first position")
      .toBeGreaterThan(1);
  }
  return paintedPositions;
}

test("keeps an Agent link clickable while its message is streaming", async ({ page }) => {
  await openPreparedNewTask(page);
  await harness.hold("streaming-link-pressed");
  await harness.hold("streaming-link-clicked");
  await send(page, "smoke:streaming-link-click");

  const link = page.getByRole("link", { name: "Streaming link" });
  await expect(link).toBeVisible();
  await page.evaluate(() => {
    window.__openaideStreamingLinkClicks = 0;
    document.addEventListener("click", (event) => {
      if (event.target instanceof Element && event.target.closest("a")?.textContent === "Streaming link") {
        event.preventDefault();
        window.__openaideStreamingLinkClicks += 1;
      }
    }, { once: true });
  });

  const bounds = await link.boundingBox();
  expect(bounds).not.toBeNull();
  const point = { x: bounds.x + bounds.width / 2, y: bounds.y + bounds.height / 2 };
  await page.mouse.move(point.x, point.y);
  await page.mouse.down();
  await harness.release("streaming-link-pressed");
  await expect(page.getByText("Second paragraph arrives while the link is pressed.", { exact: true })).toBeVisible();
  await page.mouse.up();

  await expect.poll(() => page.evaluate(() => window.__openaideStreamingLinkClicks)).toBe(1);
  await harness.release("streaming-link-clicked");
});

// Focus stands in for the software keyboard: Android closes it when the Composer loses focus.
test("keeps the Composer focused through touch taps on Chat, blank space, and Stop and releases it on delivery", async ({ browser }) => {
  const context = await browser.newContext({
    hasTouch: true,
    isMobile: true,
    viewport: { width: 390, height: 844 },
  });
  const page = await context.newPage();
  try {
    await openPreparedNewTask(page);
    await send(page, "Touch focus message");
    await waitForReply(page, "Touch focus message");

    const editor = page.getByRole("textbox", { name: "Message" });
    await editor.tap();
    await expect(editor).toBeFocused();

    await page.evaluate(() => {
      window.__openaideChatTap = new Promise((resolve) => {
        document.addEventListener("click", resolve, { once: true });
      });
    });
    await page.locator(".chat-user").first().tap();
    // Focus would move on the tap's mousedown, so the click orders this check after it.
    await page.evaluate(() => window.__openaideChatTap.then(() => undefined));
    await expect(editor).toBeFocused();

    // The strip under the card, the disabled Send button, and the card's blank edge.
    const composer = await page.locator(".task-surface .composer").boundingBox();
    const sendButton = await page.getByLabel("Send message").boundingBox();
    for (const point of [
      { x: composer.x + composer.width / 2, y: composer.y + composer.height + 3 },
      { x: sendButton.x + sendButton.width / 2, y: sendButton.y + sendButton.height / 2 },
      { x: composer.x + composer.width - 3, y: composer.y + composer.height - 2 },
    ]) {
      await page.evaluate(() => {
        window.__openaideChatTap = new Promise((resolve) => {
          document.addEventListener("click", resolve, { once: true });
        });
      });
      await page.touchscreen.tap(point.x, point.y);
      await page.evaluate(() => window.__openaideChatTap.then(() => undefined));
      await expect(editor).toBeFocused();
    }

    await editor.pressSequentially("Touch follow-up");
    await page.getByLabel("Send message").tap();
    await expect(page.locator(".chat-user", { hasText: "Touch follow-up" })).toBeVisible();
    await expect(editor).not.toBeFocused();
    await waitForReply(page, "Touch follow-up");

    await send(page, "smoke:hold");
    await expect(page.getByLabel("Task chat").getByText("Waiting for steering", { exact: true })).toBeVisible();
    await editor.tap();
    await editor.pressSequentially("Touch queued follow-up");
    await addToQueue(page, "tap");
    const queue = page.getByRole("region", { name: "Queued messages", exact: true });
    await expect(queue).toContainText("Touch queued follow-up");
    await expect(editor).not.toBeFocused();

    await editor.tap();
    await expect(editor).toBeFocused();
    await pressStop(page, "tap");
    await expect(queue).toContainText("Paused after interrupted work");
    await expect(editor).toBeFocused();
  } finally {
    await context.close();
  }
});

// Android hides the keyboard on Back but leaves the Composer focused; the Android app reports the
// hiding with this event.
test("releases the Composer when the app reports the software keyboard hidden, so a Chat tap leaves it closed", async ({ browser }) => {
  const context = await browser.newContext({
    hasTouch: true,
    isMobile: true,
    viewport: { width: 390, height: 844 },
  });
  const page = await context.newPage();
  try {
    await openPreparedNewTask(page);
    await send(page, "Keyboard hidden message");
    await waitForReply(page, "Keyboard hidden message");

    const editor = page.getByRole("textbox", { name: "Message" });
    await editor.tap();
    await page.setViewportSize({ width: 390, height: 544 });
    await page.setViewportSize({ width: 390, height: 844 });
    await expect(editor).toBeFocused();
    await page.evaluate(() => window.dispatchEvent(new Event("openaide:keyboardHidden")));
    await expect(editor).not.toBeFocused();

    await page.locator(".chat-user").first().tap();
    await expect(editor).not.toBeFocused();
  } finally {
    await context.close();
  }
});

test("keeps the context in one usage button in the Composer row on a phone and on a computer", async ({ page }) => {
  await page.setViewportSize({ width: 360, height: 640 });
  await openPreparedNewTask(page);
  await send(page, "smoke:context-usage-curve");
  await expect(page.getByText("Context usage rendered", { exact: true })).toBeVisible();

  const editor = page.getByRole("textbox", { name: "Message" });
  const composer = page.locator(".composer");
  const initialHeight = await composer.evaluate((element) => element.getBoundingClientRect().height);
  // The empty-draft placeholder starts where the caret does, so the caret never cuts its first letter.
  const placeholderOffset = await editor.evaluate((element) => {
    const box = getComputedStyle(element);
    const placeholder = getComputedStyle(element, "::before");
    return [placeholder.left === box.paddingLeft, placeholder.top === box.paddingTop, placeholder.content !== "none"];
  });
  expect(placeholderOffset).toEqual([true, true, true]);
  await editor.fill(Array.from({ length: 80 }, (_, index) => `line ${index + 1}`).join("\n"));

  const mobileMeter = page.locator(".composer-actions .context-usage-compact");
  await expect(mobileMeter).toBeVisible();
  const mobileBounds = await mobileMeter.boundingBox();
  const mobileComposer = await composer.boundingBox();
  // The meter leaves the Composer footer at its controls' height, and its hit area still spans
  // the 44px touch target.
  const mobileFooter = await page.locator(".composer-footer").boundingBox();
  const sendButton = await page.locator(".composer-send-circle").boundingBox();
  // With a draft the meter gives its number's room to the send options and keeps its ring as wide
  // as the round controls.
  expect(mobileBounds.width).toBeGreaterThanOrEqual(sendButton.width);
  expect(mobileFooter.height).toBe(sendButton.height);
  // The Composer card sits 8px from the screen's sides and bottom edge, and the shaped end controls
  // sit the same 12px inside its bottom and side edges.
  const mobileComposerBottom = mobileComposer.y + mobileComposer.height;
  expect(mobileComposerBottom).toBeCloseTo(632, 0);
  expect(mobileComposer.x).toBeCloseTo(8, 0);
  expect(360 - (mobileComposer.x + mobileComposer.width)).toBeCloseTo(8, 0);
  // No control's touch area reaches over the draft: a tap anywhere along its edges lands in it.
  const editorEdgesCovered = await editor.evaluate((element) => {
    const bounds = element.getBoundingClientRect();
    const covered = [];
    for (let x = bounds.left + 2; x < bounds.right - 1; x += 8) {
      for (const y of [bounds.top + 2, bounds.bottom - 2]) {
        if (!element.contains(document.elementFromPoint(x, y))) covered.push([Math.round(x), Math.round(y)]);
      }
    }
    return covered;
  });
  expect(editorEdgesCovered).toEqual([]);
  const addButton = await page.locator(".composer-add-button").boundingBox();
  expect(addButton.height).toBe(40);
  expect(sendButton.height).toBe(40);
  expect(addButton.x - mobileComposer.x).toBeCloseTo(12, 0);
  expect(mobileComposer.x + mobileComposer.width - (sendButton.x + sendButton.width)).toBeCloseTo(12, 0);
  expect(mobileComposerBottom - (sendButton.y + sendButton.height)).toBeCloseTo(12, 0);
  expect(mobileComposerBottom - (addButton.y + addButton.height)).toBeCloseTo(12, 0);
  const meterTouchTarget = await mobileMeter.evaluate((element) => {
    const bounds = element.getBoundingClientRect();
    const middle = bounds.y + bounds.height / 2;
    return [middle - 21.5, middle + 21.5].map((y) => element.contains(document.elementFromPoint(bounds.x + bounds.width / 2, y)));
  });
  expect(meterTouchTarget).toEqual([true, true]);
  expect(mobileBounds.x).toBeGreaterThanOrEqual(mobileComposer.x);
  expect(mobileBounds.x + mobileBounds.width).toBeLessThanOrEqual(mobileComposer.x + mobileComposer.width);
  await mobileMeter.click();
  const mobileDetails = page.getByRole("dialog", { name: "Usage details" });
  await expect(mobileDetails).toBeVisible();
  const mobileDetailsBounds = await mobileDetails.boundingBox();
  expect(mobileDetailsBounds.x).toBeGreaterThanOrEqual(0);
  expect(mobileDetailsBounds.x + mobileDetailsBounds.width).toBeLessThanOrEqual(360);
  expect(mobileDetailsBounds.y + mobileDetailsBounds.height).toBeLessThanOrEqual(mobileComposer.y);
  await page.keyboard.press("Escape");
  await expect(mobileDetails).toHaveCount(0);
  await expect(editor).toContainText("line 80");
  await page.setViewportSize({ width: 1_200, height: 800 });
  // A computer keeps the same button in the row, at mouse size, and opens the details right above it.
  const desktopMeter = page.locator(".composer[data-desktop] .composer-actions .context-usage-compact");
  await expect(desktopMeter).toBeVisible();
  await expect(desktopMeter).toHaveText("12%");
  const composerHeight = await composer.evaluate((element) => element.getBoundingClientRect().height);
  expect(composerHeight).toBeGreaterThan(initialHeight);
  await desktopMeter.click();
  const desktopDetails = page.getByRole("dialog", { name: "Usage details" });
  await expect(desktopDetails).toBeVisible();
  await expect(desktopDetails).toContainText("12% used");
  const meterBounds = await desktopMeter.boundingBox();
  const desktopDetailsBounds = await desktopDetails.boundingBox();
  expect(desktopDetailsBounds.y + desktopDetailsBounds.height).toBeLessThanOrEqual(meterBounds.y);
  expect(desktopDetailsBounds.x + desktopDetailsBounds.width).toBeLessThanOrEqual(1_200);
  await page.keyboard.press("Escape");
  await expect(desktopDetails).toHaveCount(0);
  await expect(editor).toContainText("line 80");
});

test("keeps collapsed tool rows equally spaced with and without details", async ({ page }) => {
  await page.setViewportSize({ width: 480, height: 320 });
  await openPreparedNewTask(page);
  await send(page, "smoke:activity-row-spacing");
  const chat = page.getByLabel("Task chat");
  await expect(chat.getByText("Activity rows rendered", { exact: true })).toBeVisible();

  const activity = chat.locator(".activity-group").filter({
    hasText: "Wait for subagents",
  });
  const activityTrigger = activity.locator(":scope > .activity-disclosure-trigger");
  const openingOverlap = await maximumVirtualRowOverlapDuring(page, async () => {
    await activityTrigger.click();
  });
  expect(openingOverlap).toBeLessThanOrEqual(0.5);
  const rows = activity.locator(".activity-step");
  await expect(rows).toHaveCount(2);

  const heights = await rows.evaluateAll((elements) =>
    elements.map((element) => element.getBoundingClientRect().height));
  expect(heights).toEqual([38, 38]);
  // A step with nothing to open keeps the words in the same column as one that opens.
  const titleStarts = await rows.evaluateAll((elements) =>
    elements.map((element) => element.querySelector(".activity-step-title")?.getBoundingClientRect().left));
  expect(titleStarts[1]).toBeCloseTo(titleStarts[0], 0);

  const constrainedGeometry = await activity.evaluate((element) => ({
    clientWidth: element.clientWidth,
    scrollWidth: element.scrollWidth,
  }));
  expect(constrainedGeometry.scrollWidth).toBe(constrainedGeometry.clientWidth);

  await page.setViewportSize({ width: 1_200, height: 800 });
  const desktopHeights = await rows.evaluateAll((elements) =>
    elements.map((element) => element.getBoundingClientRect().height));
  expect(desktopHeights).toEqual([28, 28]);

  await rows.first().getByRole("button").click();
  await expect(rows.first().getByText("fixture output", { exact: true })).toBeVisible();

  const closingOverlap = await maximumVirtualRowOverlapDuring(page, async () => {
    await activityTrigger.click();
  });
  expect(closingOverlap).toBeLessThanOrEqual(0.5);
});

test("copies fenced Markdown code independently at desktop and constrained widths", async ({ context, page }) => {
  await context.grantPermissions(["clipboard-read", "clipboard-write"], { origin: harness.baseUrl });
  await openPreparedNewTask(page);
  await send(page, "smoke:code-block-copy");
  await expect(page.getByLabel("Task status: Idle")).toBeVisible();

  const codeBlocks = page.locator(".agent-markdown-code-block");
  await expect(codeBlocks).toHaveCount(2);
  await expect(page.getByRole("button", { name: "Copy code" })).toHaveCount(2);
  await codeBlocks.nth(1).getByRole("button", { name: "Copy code" }).click();
  await expect(codeBlocks.nth(1).getByRole("button", { name: "Code copied" })).toBeVisible();
  expect(await page.evaluate(() => navigator.clipboard.readText())).toBe("def second():\n    return 2");
  await expect(codeBlocks.nth(0).getByRole("button", { name: "Copy code" })).toBeVisible();

  await page.setViewportSize({ width: 360, height: 640 });
  const geometry = await codeBlocks.nth(1).evaluate((element) => {
    const pre = element.querySelector("pre");
    const button = element.querySelector("button");
    const code = element.querySelector("code");
    if (!pre || !button || !code) throw new Error("Code block structure is incomplete.");
    const preBounds = pre.getBoundingClientRect();
    const buttonBounds = button.getBoundingClientRect();
    const codeBounds = code.getBoundingClientRect();
    return {
      blockClientWidth: element.clientWidth,
      blockScrollWidth: element.scrollWidth,
      buttonDoesNotOverlapCode:
        buttonBounds.right <= codeBounds.left
        || buttonBounds.left >= codeBounds.right
        || buttonBounds.bottom <= codeBounds.top
        || buttonBounds.top >= codeBounds.bottom,
      buttonInsidePre: buttonBounds.right <= preBounds.right && buttonBounds.left >= preBounds.left,
      firstLineInset: codeBounds.top - preBounds.top,
    };
  });
  expect(geometry.blockScrollWidth).toBe(geometry.blockClientWidth);
  expect(geometry.firstLineInset).toBeLessThanOrEqual(12);
  expect(geometry.buttonDoesNotOverlapCode).toBe(true);
  expect(geometry.buttonInsidePre).toBe(true);
});

test("keeps a wide box diagram's lines and columns intact on a phone", async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 });
  await openPreparedNewTask(page);
  await send(page, "smoke:wide-diagram");

  // The Agent sends the diagram in one chunk, so its closing row marks the complete reply.
  const block = page.locator(".agent-markdown-code-block").filter({ hasText: "└────────────────────┘" });
  await expect(block).toBeVisible();
  const layout = await block.evaluate(async (element) => {
    await document.fonts.ready;
    const pre = element.querySelector("pre");
    const text = pre?.querySelector("code")?.firstChild;
    if (!pre || !text) throw new Error("Code block structure is incomplete.");
    const range = document.createRange();
    const charBounds = (offset) => {
      range.setStart(text, offset);
      range.setEnd(text, offset + 1);
      return range.getBoundingClientRect();
    };
    const lines = text.data.replace(/\n$/, "").split("\n");
    // One cell width from the first line, which mixes box-drawing glyphs only.
    const firstLine = lines[0];
    const cell = (charBounds(firstLine.length - 1).right - charBounds(0).left) / firstLine.length;
    let offset = 0;
    let wrappedLines = 0;
    let columnDrift = 0;
    for (const line of lines) {
      const origin = charBounds(offset);
      for (let index = 0; index < line.length; index += 1) {
        const bounds = charBounds(offset + index);
        if (Math.abs(bounds.top - origin.top) > 1) {
          wrappedLines += 1;
          break;
        }
        columnDrift = Math.max(columnDrift, Math.abs(bounds.left - origin.left - index * cell));
      }
      offset += line.length + 1;
    }
    return {
      columnDrift,
      lineCount: lines.length,
      pageOverflows: document.documentElement.scrollWidth > document.documentElement.clientWidth,
      preScrolls: pre.scrollWidth > pre.clientWidth,
      wrappedLines,
    };
  });
  expect(layout.lineCount).toBe(8);
  // Wrapping folds each row at its spaces and scrambles the boxes; the block scrolls instead.
  expect(layout.wrappedLines).toBe(0);
  expect(layout.preScrolls).toBe(true);
  expect(layout.pageOverflows).toBe(false);
  // Letters, arrows, and box-drawing glyphs share one cell width, so every column lines up.
  expect(layout.columnDrift).toBeLessThanOrEqual(0.5);

  // On touch the Copy button always shows over the first line, so code must never peek out
  // beside it, and scrolling to the end must bring that line's last character clear of it.
  // The corner is the box around the block's action buttons, Wrap and Copy.
  const copyClearance = await block.evaluate((element) => {
    const corner = (host) => {
      const rects = [...host.querySelectorAll("button")].map((button) => button.getBoundingClientRect());
      return { left: Math.min(...rects.map((rect) => rect.left)), right: Math.max(...rects.map((rect) => rect.right)) };
    };
    const pre = element.querySelector("pre");
    const text = pre?.querySelector("code")?.firstChild;
    if (!pre || !text) throw new Error("Code block structure is incomplete.");
    const firstLineLength = text.data.indexOf("\n");
    const range = document.createRange();
    range.setStart(text, firstLineLength - 1);
    range.setEnd(text, firstLineLength);
    const visibleRight = pre.getBoundingClientRect().left + pre.clientLeft + pre.clientWidth;
    const cornerAtStart = corner(element);
    pre.scrollLeft = pre.scrollWidth;
    const lastCharacterAtEnd = range.getBoundingClientRect();
    const cornerAtEnd = corner(element);
    pre.scrollLeft = 0;
    return {
      gapRightOfCorner: visibleRight - cornerAtStart.right,
      lastCharacterClearance: cornerAtEnd.left - lastCharacterAtEnd.right,
    };
  });
  expect(copyClearance.gapRightOfCorner).toBeLessThanOrEqual(0.5);
  expect(copyClearance.lastCharacterClearance).toBeGreaterThanOrEqual(0);

  // Wrapping is the reader's choice for this one block: it folds to the screen, keeps every
  // character clear of the corner, and goes back to the source lines when switched off.
  const wrapButton = block.getByRole("button", { name: "Wrap lines" });
  await wrapButton.click();
  await expect(wrapButton).toHaveAttribute("aria-pressed", "true");
  const wrappedLayout = await block.evaluate((element) => {
    const rects = [...element.querySelectorAll("button")].map((button) => button.getBoundingClientRect());
    const corner = { bottom: Math.max(...rects.map((rect) => rect.bottom)), left: Math.min(...rects.map((rect) => rect.left)) };
    const pre = element.querySelector("pre");
    const text = pre?.querySelector("code")?.firstChild;
    if (!pre || !text) throw new Error("Code block structure is incomplete.");
    const range = document.createRange();
    let charactersUnderCorner = 0;
    for (let offset = 0; offset < text.data.length; offset += 1) {
      range.setStart(text, offset);
      range.setEnd(text, offset + 1);
      const bounds = range.getBoundingClientRect();
      if (bounds.width > 0 && bounds.top < corner.bottom && bounds.right > corner.left) charactersUnderCorner += 1;
    }
    return { charactersUnderCorner, preScrolls: pre.scrollWidth > pre.clientWidth };
  });
  expect(wrappedLayout.preScrolls).toBe(false);
  expect(wrappedLayout.charactersUnderCorner).toBe(0);

  await wrapButton.click();
  await expect(wrapButton).toHaveAttribute("aria-pressed", "false");
  expect(await block.evaluate((element) => {
    const pre = element.querySelector("pre");
    return pre ? pre.scrollWidth > pre.clientWidth : false;
  })).toBe(true);
});

test("flashes copied inline code only at the click and leaves the bubble to confirm", async ({ context, page }) => {
  await context.grantPermissions(["clipboard-read", "clipboard-write"], { origin: harness.baseUrl });
  await page.setViewportSize({ width: 1_200, height: 800 });
  await openPreparedNewTask(page);
  await send(page, "smoke:code-block-copy");
  await expect(page.getByLabel("Task status: Idle")).toBeVisible();

  const chip = page.locator("code.agent-inline-code-copy", { hasText: "inline" });
  await chip.hover();
  const hoverBackground = await chip.evaluate(async (element) => {
    await Promise.all(element.getAnimations().map((animation) => animation.finished));
    return getComputedStyle(element).backgroundColor;
  });
  await chip.click();
  expect(await page.evaluate(() => navigator.clipboard.readText())).toBe("inline");
  // The tint settles back to the hover look while the "Copied" bubble is still showing.
  await expect.poll(() => chip.evaluate((element) =>
    `${element.dataset.copyState}|${getComputedStyle(element).backgroundColor}`,
  )).toBe(`copied|${hoverBackground}`);
});

test("keeps a reply's duration below an ending that has no line to share", async ({ page }) => {
  await page.setViewportSize({ width: 1_200, height: 800 });
  await openPreparedNewTask(page);
  await send(page, "smoke:footer-after-list");
  await expect(page.getByLabel("Task status: Idle")).toBeVisible();
  const reply = page.locator(".chat-agent-block").filter({ hasText: "Two questions are still open" });
  // The footer reserves its row only once the settled duration is shown.
  await expect(reply.locator(".chat-action-time")).toHaveCount(1);
  const footerClearsText = () => reply.evaluate((block) => {
    const text = block.querySelector(":scope > .chat-agent");
    const footer = block.querySelector(":scope > .chat-message-actions");
    if (!text || !footer) throw new Error("Reply structure is incomplete.");
    return footer.getBoundingClientRect().top >= text.getBoundingClientRect().bottom - 0.5;
  });

  await reply.hover();
  expect(await footerClearsText()).toBe(true);
  await page.setViewportSize({ width: 360, height: 640 });
  expect(await footerClearsText()).toBe(true);
});

test("fits and inspects a Mermaid diagram inline and expanded without source dead space", async ({ page }) => {
  await page.setViewportSize({ width: 1_200, height: 800 });
  await openPreparedNewTask(page);
  await send(page, "smoke:mermaid-preview");
  await expect(page.getByLabel("Task status: Idle")).toBeVisible();

  const diagram = page.locator(".agent-mermaid");
  await expect(diagram.locator(".agent-mermaid-image")).toBeVisible();
  const copySource = diagram.getByRole("button", { name: "Copy source" });
  await expect(copySource).toBeVisible();
  expect((await copySource.boundingBox())?.width).toBeLessThanOrEqual(30);
  await expectPreviewToFit(page, diagram.locator(".attachment-preview-stage"));
  const inlineImage = diagram.locator(".agent-mermaid-image");
  const inlineBounds = await inlineImage.boundingBox();
  expect(inlineBounds).not.toBeNull();
  await page.mouse.move(
    inlineBounds.x + inlineBounds.width / 2,
    inlineBounds.y + inlineBounds.height / 2,
  );
  await page.mouse.wheel(0, -100);
  await expect(diagram.getByRole("button", { name: "Reset diagram zoom" })).toHaveText("125%");
  await expect.poll(
    async () => (await inlineImage.boundingBox())?.width,
  ).toBeGreaterThan(inlineBounds.width);
  const inlineAfter = await inlineImage.evaluate((element) => getComputedStyle(element).transform);
  await page.mouse.down();
  await page.mouse.move(
    inlineBounds.x + inlineBounds.width / 2 + 40,
    inlineBounds.y + inlineBounds.height / 2 + 25,
  );
  await page.mouse.up();
  await expect.poll(
    () => inlineImage.evaluate((element) => getComputedStyle(element).transform),
  ).not.toBe(inlineAfter);
  await diagram.getByRole("button", { name: "Reset diagram zoom" }).click();
  const zoomIn = diagram.getByRole("button", { name: "Zoom diagram in" });
  for (let step = 0; step < 16; step += 1) await zoomIn.click();
  await expect(diagram.getByRole("button", { name: "Reset diagram zoom" })).toHaveText("500%");
  await expect(zoomIn).toBeEnabled();
  await zoomIn.click();
  await expect(diagram.getByRole("button", { name: "Reset diagram zoom" })).toHaveText("750%");
  await diagram.getByRole("button", { name: "Reset diagram zoom" }).click();

  await diagram.getByRole("button", { name: "View diagram source" }).click();
  const sourceGeometry = await diagram.evaluate((element) => {
    const code = element.querySelector("code");
    const source = element.querySelector(".agent-mermaid-source");
    const actions = element.querySelector(".agent-mermaid-source-actions");
    if (!code || !source || !actions) throw new Error("Mermaid source structure is incomplete.");
    const firstLine = document.createRange();
    const firstLineLength = code.textContent?.indexOf("\n") ?? -1;
    firstLine.setStart(code.firstChild, 0);
    firstLine.setEnd(code.firstChild, firstLineLength < 0 ? code.textContent.length : firstLineLength);
    const codeBounds = firstLine.getBoundingClientRect();
    const sourceBounds = source.getBoundingClientRect();
    const actionsBounds = actions.getBoundingClientRect();
    return {
      firstLineInset: codeBounds.top - sourceBounds.top,
      firstLineDoesNotOverlapActions:
        codeBounds.right <= actionsBounds.left
        || codeBounds.left >= actionsBounds.right
        || codeBounds.bottom <= actionsBounds.top
        || codeBounds.top >= actionsBounds.bottom,
    };
  });
  expect(sourceGeometry.firstLineInset).toBeLessThanOrEqual(20);
  expect(sourceGeometry.firstLineDoesNotOverlapActions).toBe(true);

  await diagram.getByRole("button", { name: "Show diagram" }).click();
  await diagram.getByRole("button", { name: "Expand diagram" }).click();
  const preview = page.getByRole("dialog", { name: "Mermaid diagram preview" });
  await expect(preview.locator(".attachment-preview-image")).toBeVisible();
  await expectPreviewToFit(page, preview.locator(".attachment-preview-stage"));

  const image = preview.locator(".attachment-preview-image");
  const before = await image.boundingBox();
  expect(before).not.toBeNull();
  const focus = { x: before.x + before.width / 2, y: before.y + before.height / 2 };
  await page.mouse.move(focus.x, focus.y);
  await page.mouse.wheel(0, -100);
  await expect(page.getByRole("button", { name: "Reset diagram zoom" })).toHaveText("125%");
  const after = await image.boundingBox();
  expect(after).not.toBeNull();
  expect(after.x + after.width / 2).toBeCloseTo(focus.x, 0);
  expect(after.y + after.height / 2).toBeCloseTo(focus.y, 0);

  await preview.getByRole("button", { name: "Reset diagram zoom" }).click();
  const previewZoomIn = preview.getByRole("button", { name: "Zoom diagram in" });
  for (let step = 0; step < 16; step += 1) await previewZoomIn.click();
  await expect(preview.getByRole("button", { name: "Reset diagram zoom" })).toHaveText("500%");
  await expect(previewZoomIn).toBeEnabled();
  await previewZoomIn.click();
  await expect(preview.getByRole("button", { name: "Reset diagram zoom" })).toHaveText("750%");

  await page.getByRole("button", { name: "Close diagram preview" }).click();
  await page.setViewportSize({ width: 390, height: 844 });
  await diagram.getByRole("button", { name: "Expand diagram" }).click();
  const narrowPreview = page.getByRole("dialog", { name: "Mermaid diagram preview" });
  await expect(narrowPreview.locator(".attachment-preview-image")).toBeVisible();
  await expectPreviewToFit(page, narrowPreview.locator(".attachment-preview-stage"));
  const dialogGeometry = await narrowPreview.evaluate((element) => ({
    clientWidth: element.clientWidth,
    scrollWidth: element.scrollWidth,
  }));
  expect(dialogGeometry.scrollWidth).toBe(dialogGeometry.clientWidth);
});

test("waits for the Agent message to complete before rendering Mermaid", async ({ page }) => {
  await openPreparedNewTask(page);
  await send(page, "smoke:mermaid-preview");
  await expect(page.getByLabel("Task status: Idle")).toBeVisible();
  const chat = page.getByLabel("Task chat");
  // A diagram still loading shows its source, which the streaming check below would also match.
  await expect(chat.locator('.agent-mermaid[data-mode="diagram"]')).toHaveCount(1);

  await harness.hold("mermaid-streaming");
  await send(page, "smoke:mermaid-streaming");

  await expect(chat.locator("code.language-mermaid")).toBeVisible();
  await expect(chat.locator(".agent-mermaid")).toHaveCount(1);
  await harness.release("mermaid-streaming");
  await expect(page.getByLabel("Task status: Idle")).toBeVisible();
  await expect(chat.locator(".agent-mermaid")).toHaveCount(2);
});

async function expectPreviewToFit(page, stage) {
  await expect.poll(async () => stage.evaluate((stageElement) => {
    const image = stageElement.querySelector("img");
    if (!image) return false;
    const stageBounds = stageElement.getBoundingClientRect();
    const imageBounds = image.getBoundingClientRect();
    return imageBounds.left >= stageBounds.left
      && imageBounds.right <= stageBounds.right
      && imageBounds.top >= stageBounds.top
      && imageBounds.bottom <= stageBounds.bottom;
  })).toBe(true);
}

test("quotes selected rendered Chat text into the Composer at desktop and narrow widths", async ({ page }) => {
  await page.setViewportSize({ width: 1_200, height: 800 });
  await openPreparedNewTask(page);
  await send(page, "smoke:quote-selection");
  await expect(page.getByLabel("Task status: Idle")).toBeVisible();

  const chat = page.getByLabel("Task chat");
  const agent = chat.locator('[data-quote-source="agent"]').filter({ hasText: "linked text" });
  const quote = page.getByRole("button", { name: "Quote selected text" });
  const lastLine = agent.getByText("Final paragraph ends here");
  const position = { x: 10, y: 10 };
  // Task idle can precede the final text reveal. Select only after Chat
  // finishes replacing the streaming Markdown with its completed rendering.
  await expect(lastLine).toBeVisible();
  await expect(chat.locator('[aria-busy="true"]').filter({ hasText: "Final paragraph ends here" })).toHaveCount(0);
  await lastLine.dblclick({ position });
  await expect(quote).toBeVisible();
  await page.keyboard.press("Escape");
  await lastLine.click({ position, clickCount: 3 });
  await expect(quote).toBeVisible();
  await page.keyboard.press("Escape");

  const linkSelectionEnd = await selectRenderedText(agent.getByRole("link", { name: "linked text" }));
  await expect(quote).toBeVisible();
  const quoteAtSelectionEnd = await quote.boundingBox();
  expect(quoteAtSelectionEnd).not.toBeNull();
  expect(Math.abs(quoteAtSelectionEnd.x + quoteAtSelectionEnd.width / 2 - linkSelectionEnd.left)).toBeLessThanOrEqual(1);
  expect(Math.abs(quoteAtSelectionEnd.y + quoteAtSelectionEnd.height + 8 - linkSelectionEnd.top)).toBeLessThanOrEqual(1);
  await quote.click();

  const composer = page.getByRole("textbox", { name: "Message" });
  await expect.poll(() => composer.evaluate(composerText)).toBe("> linked text\n");
  await expect(composer).toBeFocused();

  await selectRenderedText(agent.locator("p code").first());
  await expect(quote).toBeVisible();
  await quote.click();
  await expect.poll(() => composer.evaluate(composerText)).toBe("> linked text\n> inline\n");

  await page.setViewportSize({ width: 360, height: 640 });
  await selectRenderedText(agent.locator("pre code").first());
  await expect(quote).toBeVisible();
  const quoteBounds = await quote.boundingBox();
  expect(quoteBounds).not.toBeNull();
  expect(quoteBounds.x).toBeGreaterThanOrEqual(0);
  expect(quoteBounds.x + quoteBounds.width).toBeLessThanOrEqual(360);
  expect(quoteBounds.height).toBeGreaterThanOrEqual(36);
  await quote.click();

  await expect.poll(() => composer.evaluate(composerText)).toBe(
    "> linked text\n> inline\n> const selected = true;\n> const next = 2;\n",
  );

  // A touch long-press ends in pointercancel, and the platform selection
  // toolbar then covers the selection: Quote rests on Chat's lower edge.
  const link = agent.getByRole("link", { name: "linked text" });
  await link.dispatchEvent("pointerdown", { bubbles: true, pointerType: "touch" });
  await selectRenderedText(link);
  await link.dispatchEvent("pointercancel", { bubbles: true, pointerType: "touch" });
  await expect(quote).toBeVisible();
  const dockedBounds = await quote.boundingBox();
  const selectedBounds = await link.boundingBox();
  const composerBounds = await composer.boundingBox();
  expect(dockedBounds).not.toBeNull();
  expect(selectedBounds).not.toBeNull();
  expect(composerBounds).not.toBeNull();
  expect(dockedBounds.y).toBeGreaterThan(selectedBounds.y + selectedBounds.height);
  expect(dockedBounds.y + dockedBounds.height).toBeLessThanOrEqual(composerBounds.y);
  expect(dockedBounds.x).toBeGreaterThanOrEqual(0);
  await quote.click();
  await expect.poll(() => composer.evaluate(composerText)).toBe(
    "> linked text\n> inline\n> const selected = true;\n> const next = 2;\n> linked text\n",
  );
});

test("keeps a Task actions popup interactive after the pointer leaves its row", async ({ page }) => {
  await openPreparedNewTask(page);
  await send(page, "smoke:basic");
  await expect(page.getByLabel("Task status: Idle")).toBeVisible();

  const row = page.getByRole("listitem").filter({ hasText: "Smoke task" }).first();
  await page.evaluate(() => {
    window.__taskPreviewInsertions = 0;
    const observer = new MutationObserver((records) => {
      for (const record of records) {
        for (const node of record.addedNodes) {
          if (node instanceof Element
            && (node.matches(".task-preview-popover") || node.querySelector(".task-preview-popover"))) {
            window.__taskPreviewInsertions += 1;
          }
        }
      }
    });
    observer.observe(document.body, { childList: true, subtree: true });
  });
  await row.hover();
  // timing: absence — the hover preview has time to arm before the menu opens.
  await page.waitForTimeout(250);
  await row.getByRole("button", { name: "Task actions for Smoke task" }).click();
  // timing: absence — outlasts the preview delay; the open menu must keep it closed.
  await page.waitForTimeout(1_100);

  const menu = page.getByRole("menu", { name: "Task actions for Smoke task" });
  await expect(menu).toBeVisible();
  expect(await page.evaluate(() => window.__taskPreviewInsertions)).toBe(0);
  await expect(menu).toHaveCSS("transition-duration", "0.045s");
  await expect(page.locator(".task-preview-popover")).toHaveCount(0);
  await expect(page.locator("#openaide-popup-layer").getByRole("menu")).toHaveCount(1);
  const bounds = await menu.boundingBox();
  expect(bounds).not.toBeNull();

  await page.mouse.move(bounds.x + bounds.width / 2, bounds.y + bounds.height + 8);
  await page.mouse.move(bounds.x + bounds.width / 2, bounds.y + bounds.height - 2);
  const hitRole = await page.evaluate(({ x, y }) =>
    document.elementFromPoint(x, y)?.closest("[role]")?.getAttribute("role"), {
    x: bounds.x + bounds.width / 2,
    y: bounds.y + bounds.height - 2,
  });
  expect(hitRole).toBe("menu");

  const taskUrl = page.url();
  await page.mouse.click(bounds.x + 2, bounds.y + 2);
  await expect(page).toHaveURL(taskUrl);
  await expect(menu).toBeVisible();
});

test("shows a complete long Task title in a compact hover preview", async ({ page }) => {
  const title = "A deliberately long task title segment that remains readable in the compact hover preview. ".repeat(12).trim();
  await openPreparedNewTask(page);
  await send(page, "smoke:long-title");
  await expect(page.getByLabel("Task status: Idle")).toBeVisible();
  await page.setViewportSize({ width: 1_662, height: 215 });

  const row = page.getByRole("listitem").filter({ hasText: title }).first();
  await row.hover();
  const preview = page.locator(".task-preview-popover");
  await expect(preview).toBeVisible();
  await expect(preview.locator("header strong")).toHaveText(title);

  const geometry = await preview.evaluate((element) => {
    const titleElement = element.querySelector("header strong");
    const bounds = element.getBoundingClientRect();
    return {
      bottom: bounds.bottom,
      height: bounds.height,
      titleClientHeight: titleElement.clientHeight,
      titleClientWidth: titleElement.clientWidth,
      titleScrollTop: titleElement.scrollTop,
      titleScrollHeight: titleElement.scrollHeight,
      titleScrollWidth: titleElement.scrollWidth,
      width: bounds.width,
    };
  });
  expect(geometry.width).toBeLessThanOrEqual(380);
  expect(geometry.bottom).toBeLessThanOrEqual(207);
  expect(geometry.titleScrollWidth).toBeLessThanOrEqual(geometry.titleClientWidth);
  expect(geometry.titleClientHeight).toBeLessThanOrEqual(110);
  expect(geometry.titleScrollHeight).toBeGreaterThan(geometry.titleClientHeight);
  const titleWrap = preview.locator(".task-preview-title-wrap");
  await expect(titleWrap).toHaveAttribute("data-more-below", "true");
  await expect.poll(() => titleWrap.evaluate((element) => getComputedStyle(element, "::after").opacity)).toBe("1");
  await preview.locator(".task-preview-title").evaluate((element) => {
    element.scrollTop = element.scrollHeight;
    element.dispatchEvent(new Event("scroll"));
  });
  expect(await preview.locator(".task-preview-title").evaluate((element) => element.scrollTop)).toBeGreaterThan(0);
  await expect(titleWrap).toHaveAttribute("data-more-below", "false");
  await expect.poll(() => titleWrap.evaluate((element) => getComputedStyle(element, "::after").opacity)).toBe("0");
  await expect(preview.locator("small").filter({ hasText: /^Project$/ })).toBeVisible();
  await expect(preview.locator("small").filter({ hasText: /^Location$/ })).toBeVisible();
});

test("recovers an open Task composer once after client liveness expires", async ({ page }) => {
  // The fault is injected at the HTTP probe route, which only the HTTP carrier
  // crosses; the default WebSocket carrier would never reach it.
  const defaultHarness = harness;
  const httpHarness = await startFullStackHarness({ webTransport: "http" });
  harness = httpHarness;
  try {
    await recoversComposerAfterLivenessExpiry(page);
  } finally {
    harness = defaultHarness;
    await httpHarness.close();
  }
});

async function recoversComposerAfterLivenessExpiry(page) {
  await openPreparedNewTask(page);
  await send(page, "smoke:basic");

  const editor = page.getByRole("textbox", { name: "Message" });
  await expect(page.getByLabel("Task status: Idle")).toBeVisible();
  await editor.fill("draft survives recovery");
  await startComposerConnectionTrace(page);
  const stopExpiryFault = await reportClientLivenessExpiredOnNextHeartbeat(page);
  try {
    const transitions = await waitForComposerConnectionRecovery(page);
    expect(transitions).toEqual([
      "ready",
      "reconnecting",
      "ready",
    ]);
    await expect(editor).toHaveAttribute("data-placeholder", "Send follow-up");
    await expect(editor).toHaveText("draft survives recovery");
  } finally {
    await stopExpiryFault();
  }
}

test("keeps a live permission visible while later ACP updates arrive and resolves it", async ({ page }) => {
  await openPreparedNewTask(page);
  await send(page, "smoke:permission");

  const permission = page.getByLabel("Permission request");
  await expect(permission).toBeVisible();
  await expect(page.getByLabel("Task chat").getByText("Permission is still pending", { exact: true })).toBeVisible();
  await expect(permission).toBeVisible();
  await permission.getByRole("button", { name: "Allow once" }).click();

  await expect(permission).toBeHidden();
  await expect(page.getByLabel("Task chat").locator(".chat-agent").last()).toContainText("Permission result: allow-once");
  await expect(page.getByLabel("Task status: Idle")).toBeVisible();
});

test("redelivers a pending permission after a page reload", async ({ page }) => {
  await openPreparedNewTask(page);
  await send(page, "smoke:permission reload");
  await expect(page.getByLabel("Permission request")).toBeVisible();
  await page.reload();

  const permission = page.getByLabel("Permission request");
  await expect(permission).toBeVisible();
  await expect(page.getByLabel("Task chat").locator("p.chat-user")).toHaveCount(1);
  await permission.getByRole("button", { name: "Reject" }).click();
  await expect(permission).toBeHidden();
  await expect(page.getByLabel("Task chat").locator(".chat-agent").last()).toContainText("Permission result: reject-once");
});

test("settles the task when an accepted steering message ends", async ({ page }) => {
  await openPreparedNewTask(page);
  await send(page, "smoke:hold");
  await expect(page.getByLabel("Task chat").getByText("Waiting for steering", { exact: true })).toBeVisible();
  await expect(page.getByLabel("Task status: Running")).toBeVisible();

  await send(page, "follow up");
  await expect(page.getByLabel("Task chat").locator("p.chat-user").filter({ hasText: "follow up" })).toHaveText("follow up");
  await expect(page.getByLabel("Task chat").getByText("Steering received: follow up", { exact: true })).toBeVisible();
  await expect(page.getByLabel("Task status: Idle")).toBeVisible();
  await expect(page.getByLabel("Stop task")).toBeHidden();
});

test("retains an unsent prepared New Task across ordinary navigation", async ({ page }) => {
  await openPreparedNewTask(page);
  const editor = page.getByRole("textbox", { name: "Message" });
  await editor.fill("keep this draft");

  await page.getByRole("button", { name: "Settings", exact: true }).click();
  await expect(page.getByRole("main", { name: "Settings" })).toBeVisible();
  await page.getByRole("button", { name: "Close settings" }).click();

  await expect(page.getByLabel("New task")).toBeVisible();
  await expect(page.getByRole("textbox", { name: "Message" })).toHaveText("keep this draft");
  await expect(page.getByRole("list", { name: "Tasks" }).getByText("keep this draft", { exact: true })).toHaveCount(0);
});

test("applies Agent options and inserts prepared slash commands", async ({ page }) => {
  await openPreparedNewTask(page);
  await page.getByRole("button", { name: "Balanced", exact: true }).click();
  await page.getByRole("menu", { name: "Test mode" })
    .getByRole("menuitemradio", { name: "Verbose" })
    .click();
  await expect(page.getByRole("button", { name: "Verbose", exact: true })).toBeVisible();

  const editor = page.getByRole("textbox", { name: "Message" });
  await editor.fill("/");
  const commands = page.getByRole("listbox", { name: "Slash commands" });
  await expect(commands.getByRole("option", { name: /permission/ })).toBeVisible();
  const [composerBounds, commandBounds] = await Promise.all([
    page.locator(".composer").boundingBox(),
    commands.boundingBox(),
  ]);
  expect(composerBounds).not.toBeNull();
  expect(commandBounds).not.toBeNull();
  expect(commandBounds.width).toBeLessThanOrEqual(composerBounds.width);
  await commands.getByRole("option", { name: /permission/ }).click();
  await expect(editor).toHaveText("/permission ");
});

// 390×440 is a phone with its keyboard open: the page has shrunk to the space above the
// keyboard and the New task Composer sits in the middle of it, with less room below than above.
for (const viewport of [{ width: 1440, height: 900 }, { width: 390, height: 440 }]) {
  test(`opens the slash-command list where it fits on the New task page at ${viewport.width}×${viewport.height}`, async ({ page }) => {
    await page.setViewportSize(viewport);
    await page.goto(`${harness.baseUrl}/new-task`);
    await expect(page.getByRole("button", { name: "Options", exact: true })).toBeVisible();
    await page.getByRole("textbox", { name: "Message" }).fill("/");
    const commands = page.getByRole("listbox", { name: "Slash commands" });
    await expect(commands.getByRole("option")).toHaveCount(3);
    // The list is placed after it renders, so poll the settled geometry.
    await expect.poll(async () => {
      const [surface, composer, list] = await Promise.all([
        page.locator(".new-task-surface").boundingBox(),
        page.locator(".composer").boundingBox(),
        commands.boundingBox(),
      ]);
      return {
        belowPageTop: list.y >= surface.y,
        abovePageBottom: list.y + list.height <= surface.y + surface.height,
        besideComposer: list.y + list.height <= composer.y || list.y >= composer.y + composer.height,
      };
    }).toEqual({ belowPageTop: true, abovePageBottom: true, besideComposer: true });
  });
}

test("closes the slash-command list on the platform Back action without leaving the Task", async ({ page }) => {
  await openPreparedNewTask(page);
  const editor = page.getByRole("textbox", { name: "Message" });
  await editor.fill("/");
  const commands = page.getByRole("listbox", { name: "Slash commands" });
  await expect(commands).toBeVisible();
  const handled = await page.evaluate(() => !window.dispatchEvent(new Event("openaide:back", { cancelable: true })));
  expect(handled).toBe(true);
  await expect(commands).toHaveCount(0);
  await expect(editor).toHaveText("/");
});

test("keeps text typed at a slash-command boundary outside the highlighted token", async ({ page }) => {
  await openPreparedNewTask(page);
  const editor = page.getByRole("textbox", { name: "Message" });
  await editor.fill("/");
  await page.getByRole("listbox", { name: "Slash commands" })
    .getByRole("option", { name: /permission/ })
    .click();

  const command = editor.locator(".composer-command-token");
  await command.evaluate((token) => {
    const selection = window.getSelection();
    const range = document.createRange();
    range.selectNodeContents(token);
    range.collapse(false);
    selection?.removeAllRanges();
    selection?.addRange(range);
  });
  await page.keyboard.type(" details");

  await expect(command).toHaveText("/permission");
  await expect(editor).toHaveText("/permission details ");
});

test("sends an attachment-only first message through the real resolver boundary", async ({ page }) => {
  await openPreparedNewTask(page);
  await page.getByRole("button", { name: "Add context" }).click();
  const attachImages = page.getByRole("menu", { name: "Add context" })
    .getByRole("menuitem", { name: /Attach images/ });
  await expect(attachImages).toBeEnabled();
  const [chooser] = await Promise.all([
    page.waitForEvent("filechooser"),
    attachImages.click(),
  ]);
  await chooser.setFiles({
    name: "pixel.png",
    mimeType: "image/png",
    buffer: Buffer.from("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAusB9Wl2nXcAAAAASUVORK5CYII=", "base64"),
  });

  await expect(page.getByLabel("Attached context").getByLabel("Open pixel.png")).toBeVisible();
  await expect(page.getByLabel("Send message")).toBeEnabled();
  await page.getByLabel("Send message").click();
  await expect(page).toHaveURL(/\/task\/task_/);
  await expect(page.getByLabel("Task chat").getByLabel("Open Image")).toBeVisible();
  await expect(page.getByLabel("Task status: Idle")).toBeVisible();
});

for (const viewport of [{ width: 1440, height: 900 }, { width: 390, height: 844 }]) {
  test(`reserves stored images' height before they load at ${viewport.width}px`, async ({ page }) => {
    await page.setViewportSize(viewport);
    await openPreparedNewTask(page);
    await page.getByRole("button", { name: "Add context" }).click();
    const [chooser] = await Promise.all([
      page.waitForEvent("filechooser"),
      page.getByRole("menuitem", { name: /Attach images/ }).click(),
    ]);
    await chooser.setFiles({ name: "wide.png", mimeType: "image/png", buffer: encodedPng(400, 100) });
    await expect(page.getByLabel("Attached context").getByLabel("Open wide.png")).toBeVisible();
    await page.getByRole("textbox", { name: "Message" }).fill("smoke:agent-image");
    await page.getByLabel("Send message").click();
    await expect(page.getByLabel("Task chat").getByLabel("Open Agent image")).toBeVisible();

    // Reload so both images load from App Server again; record each loading frame as it mounts.
    await page.addInitScript(() => {
      window.__loadingImageHeights = {};
      new MutationObserver(() => {
        for (const frame of document.querySelectorAll(".chat-stored-image[data-image-state=loading]")) {
          const heights = window.__loadingImageHeights[frame.ariaLabel] ??= [];
          heights.push(frame.getBoundingClientRect().height);
        }
      }).observe(document, { childList: true, subtree: true });
    });
    await page.reload();
    const chat = page.getByLabel("Task chat");
    // The sent image is 4:1 and the Agent image 1:2, each at most 240px tall.
    for (const [label, aspect] of [["Image", 4], ["Agent image", 0.5]]) {
      const opened = chat.getByLabel(`Open ${label}`);
      await expect(opened.locator("img")).toBeVisible();
      await expect.poll(() => opened.locator("img").evaluate((image) => image.complete)).toBe(true);
      const loaded = await opened.evaluate((frame) => frame.getBoundingClientRect().height);
      const imageBox = await opened.locator("img").boundingBox();
      expect(Math.abs(imageBox.height - Math.min(imageBox.width / aspect, 240))).toBeLessThanOrEqual(1);
      const loading = await page.evaluate((key) => window.__loadingImageHeights[key], `Loading ${label}`);
      expect(loading?.length).toBeGreaterThan(0);
      for (const height of loading) expect(Math.abs(height - loaded)).toBeLessThanOrEqual(1);
    }
  });
}

test("uploads Images larger than the inline limits and sends them by handle", async ({ page }) => {
  await openPreparedNewTask(page);
  await page.getByRole("button", { name: "Add context" }).click();
  const [chooser] = await Promise.all([
    page.waitForEvent("filechooser"),
    page.getByRole("menuitem", { name: /Attach images/ }).click(),
  ]);
  // Bytes after a PNG's end chunk are ignored by decoders; they make each photo-sized, together
  // past the 5 MiB per-Image and 8 MiB per-message inline limits.
  const photo = (width) => Buffer.concat([encodedPng(width, 100), Buffer.alloc(6 * 1024 * 1024, 7)]);
  await chooser.setFiles([
    { name: "first.png", mimeType: "image/png", buffer: photo(400) },
    { name: "second.png", mimeType: "image/png", buffer: photo(200) },
  ]);

  const attached = page.getByLabel("Attached context");
  await expect(attached.getByLabel("Open first.png")).toBeVisible();
  await expect(attached.getByLabel("Open second.png")).toBeVisible();
  await expect(attached.getByLabel("Open first.png").locator("img")).toHaveAttribute("src", /^blob:/);
  await page.getByRole("textbox", { name: "Message" }).fill("Two photos");
  await expect(page.getByLabel("Send message")).toBeEnabled();
  await page.getByLabel("Send message").click();
  await expect(page).toHaveURL(/\/task\/task_/);
  await expect(page.getByLabel("Task chat").getByLabel("Open Image")).toHaveCount(2);
  await expect(page.getByLabel("Task status: Idle")).toBeVisible();
});

test("uploads a 2 MiB file and sends it with the first New Task message", async ({ page }) => {
  await openPreparedNewTask(page);
  await page.getByRole("button", { name: "Add context" }).click();
  const attachFiles = page.getByRole("menu", { name: "Add context" })
    .getByRole("menuitem", { name: /Attach files/ });
  await expect(attachFiles).toBeEnabled();
  const [chooser] = await Promise.all([
    page.waitForEvent("filechooser"),
    attachFiles.click(),
  ]);
  await chooser.setFiles({
    name: "two-megabytes.bin",
    mimeType: "application/octet-stream",
    buffer: Buffer.alloc(2 * 1024 * 1024, 7),
  });

  const attached = page.getByLabel("Attached context");
  await expect(attached.getByRole("button", { name: "Remove two-megabytes.bin" })).toBeVisible();
  await expect(attached.getByLabel("Uploading two-megabytes.bin")).toHaveCount(0);
  await expect(attached.getByText("two-megabytes.bin", { exact: true })).toBeVisible();
  await page.getByRole("textbox", { name: "Message" }).fill("smoke:file attachment");
  await page.getByLabel("Send message").click();

  await expect(page).toHaveURL(/\/task\/task_/);
  await expect(page.getByLabel("Task chat").locator("p.chat-user")).toHaveText("smoke:file attachment");
  await expect(page.getByText("Reselect attachments from the file browser before sending.")).toHaveCount(0);
  await expect(page.getByLabel("Task status: Idle")).toBeVisible();

  const downloadPromise = page.waitForEvent("download");
  await page.getByRole("button", { name: "Download two-megabytes.bin" }).click();
  const download = await downloadPromise;
  expect(download.suggestedFilename()).toBe("two-megabytes.bin");
  const stream = await download.createReadStream();
  let downloadedBytes = 0;
  for await (const chunk of stream) downloadedBytes += chunk.length;
  expect(downloadedBytes).toBe(2 * 1024 * 1024);
});

for (const width of [390, 1180]) {
  test(`keeps selected images after picker menu dismissal at ${width}px`, async ({ page }, testInfo) => {
    await page.setViewportSize({ width, height: 844 });
    await openPreparedNewTask(page);
    await page.getByRole("button", { name: "Add context" }).click();
    const [chooser] = await Promise.all([
      page.waitForEvent("filechooser"),
      page.getByRole("menuitem", { name: /Attach images/ }).click(),
    ]);
    await page.keyboard.press("Escape");
    await expect(page.getByRole("menu", { name: "Add context" })).toHaveCount(0);
    await chooser.setFiles({
      name: "pixel.png", mimeType: "image/png",
      buffer: Buffer.from("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=", "base64"),
    });
    await expect(page.getByLabel("Attached context").locator(".composer-attachment-tile")).toHaveCount(1);
    await page.screenshot({ path: testInfo.outputPath(`image-attachment-${width}.png`) });
  });
}

test("keeps Images and files in one composer attachment list", async ({ page }) => {
  await openPreparedNewTask(page);
  await page.getByRole("button", { name: "Add context" }).click();
  const attachImages = page.getByRole("menuitem", { name: /Attach images/ });
  await expect(attachImages).toBeEnabled();
  let [chooser] = await Promise.all([
    page.waitForEvent("filechooser"),
    attachImages.click(),
  ]);
  await chooser.setFiles({
    name: "pixel.png",
    mimeType: "image/png",
    buffer: Buffer.from("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=", "base64"),
  });
  await expect(page.getByRole("menu", { name: "Add context" })).toHaveCount(0);
  await page.getByRole("button", { name: "Add context" }).click();
  const attachFiles = page.getByRole("menuitem", { name: /Attach files/ });
  await expect(attachFiles).toBeEnabled();
  [chooser] = await Promise.all([
    page.waitForEvent("filechooser"),
    attachFiles.click(),
  ]);
  await chooser.setFiles({
    name: "notes.md",
    mimeType: "text/markdown",
    buffer: Buffer.from("attachment list"),
  });

  const list = page.getByLabel("Attached context").locator(".composer-attachment-list");
  await expect(list).toHaveCount(1);
  await expect(list.locator(".composer-attachment-tile")).toHaveCount(2);
  const tops = await list.locator(".composer-attachment-tile").evaluateAll((tiles) =>
    tiles.map((tile) => Math.round(tile.getBoundingClientRect().top)));
  expect(new Set(tops).size).toBe(1);
});

for (const outcome of ["stop", "fail"]) {
  test(`keeps Codex progress folded after ${outcome} during the final answer`, async ({ page }) => {
    await openPreparedNewTask(page);
    await harness.hold("message-phase");
    try {
      await send(page, `smoke:message-phase ${outcome}`);
      await expect(page.getByText("The guide is ready.", { exact: true })).toBeVisible();
      if (outcome === "stop") await pressStop(page, "click");
    } finally {
      await harness.release("message-phase");
    }
    await expect(page.getByLabel("Task status: Idle")).toHaveCount(1);
    await expect(page.getByText("The guide is ready.", { exact: true })).toBeVisible();
    await expect(page.getByRole("button", { name: "Read files once, 2 progress updates" }))
      .toHaveAttribute("aria-expanded", "false");
    await expect(page.getByRole("paragraph").filter({ hasText: "Checking the project." })).toHaveCount(0);
  });
}

test("closes one permission for every client when either client answers", async ({ page, context }) => {
  await openPreparedNewTask(page);
  await send(page, "smoke:permission multi-client");
  await expect(page.getByLabel("Permission request")).toBeVisible();

  const secondPage = await context.newPage();
  await secondPage.goto(page.url());
  await expect(secondPage.getByLabel("Permission request")).toBeVisible();
  await secondPage.getByLabel("Permission request").getByRole("button", { name: "Allow once" }).click();

  await expect(secondPage.getByLabel("Permission request")).toBeHidden();
  await expect(page.getByLabel("Permission request")).toBeHidden();
  await expect(page.getByLabel("Task chat").locator(".chat-agent").last()).toContainText("Permission result: allow-once");
});

test("renders, validates, submits, and persists an Agent question", async ({ page }) => {
  await openPreparedNewTask(page);
  await send(page, "smoke:question");

  const question = page.getByRole("form", { name: "Question" });
  await expect(question).toBeVisible();
  await question.getByLabel("Project name").fill("Alpha");
  await question.getByRole("button", { name: "Submit" }).click();

  await expect(question).toBeHidden();
  const answered = page.getByLabel("Question answered");
  await expect(answered).toBeVisible();
  await expect(answered).toContainText("Alpha");
  await expect(page.getByLabel("Task chat").locator(".chat-agent").last()).toContainText("Question result: Alpha");
  await expect(page.getByLabel("Task status: Idle")).toBeVisible();
});

/**
 * Presses Stop. On a phone, Send turns into Stop once the draft is sent or queued, and that Stop
 * ignores presses for its first 400 ms, so a second tap meant for Send cannot stop the Agent.
 */
async function pressStop(page, action) {
  // timing: expiry — waits out the 400 ms guard; the Agent is held at its steering gate, so nothing else changes meanwhile.
  await page.waitForTimeout(500);
  await page.getByLabel("Stop task")[action]();
}

/**
 * Opens the ways to send other than now and picks Add to queue. They sit behind the dot on Send on
 * a computer and behind the circle beside Send on a phone, which also holds Stop while the Agent works.
 */
async function addToQueue(page, action) {
  const options = /^Add to queue(,| or)/;
  await page.getByRole("button", { name: options })[action]();
  await page.getByRole("dialog", { name: options }).getByRole("button", { name: /^Add to queue/ })[action]();
}

/** Samples every animation frame so transient virtual-row collisions cannot self-heal unnoticed. */
async function maximumVirtualRowOverlapDuring(page, action) {
  await page.evaluate(() => {
    const state = { active: true, maximum: 0 };
    window.__openaideVirtualRowOverlap = state;
    // Measured once each frame is drawn: an opening row grows during the frame's layout, and the
    // virtualizer moves the rows below it from its ResizeObserver, after animation frame callbacks
    // and before paint. Measured inside the callback, the row has grown and the next one not yet moved.
    const drawn = new MessageChannel();
    drawn.port1.onmessage = () => {
      const rows = [...document.querySelectorAll(".message-list-virtual-row")]
        .map((element) => ({
          index: Number(element.getAttribute("data-index")),
          bounds: element.getBoundingClientRect(),
        }))
        .sort((left, right) => left.index - right.index);
      for (let index = 0; index < rows.length - 1; index += 1) {
        state.maximum = Math.max(
          state.maximum,
          rows[index].bounds.bottom - rows[index + 1].bounds.top,
        );
      }
      if (state.active) requestAnimationFrame(sample);
    };
    const sample = () => drawn.port2.postMessage(undefined);
    requestAnimationFrame(sample);
  });

  await action();
  // timing: absence — frames sampled after the action; more frames only strengthen it.
  await page.waitForTimeout(300);
  return page.evaluate(() => {
    window.__openaideVirtualRowOverlap.active = false;
    return window.__openaideVirtualRowOverlap.maximum;
  });
}

async function planEntryLayout(plan) {
  return plan.locator(".agent-plan-entries").evaluate((list) => {
    const bounds = [...list.querySelectorAll(".agent-plan-entry-content")]
      .map((element) => element.getBoundingClientRect());
    return {
      clientHeight: list.clientHeight,
      clientWidth: list.clientWidth,
      maximumOverlap: bounds.slice(0, -1).reduce(
        (maximum, current, index) => Math.max(maximum, current.bottom - bounds[index + 1].top),
        0,
      ),
      scrollHeight: list.scrollHeight,
      scrollWidth: list.scrollWidth,
    };
  });
}

function expectPlanEntriesReadable(layout) {
  expect(layout.maximumOverlap).toBeLessThanOrEqual(0.5);
  expect(layout.scrollWidth).toBe(layout.clientWidth);
  expect(layout.scrollHeight).toBeGreaterThan(layout.clientHeight);
}

async function openPreparedNewTask(page) {
  await page.goto(`${harness.baseUrl}/new-task`);
  await expect(page.getByLabel("New task")).toBeVisible();
  const context = page.getByLabel("Task start context");
  const currentAgent = context.locator(".new-task-context-anchor-agent > button");
  if ((await currentAgent.textContent())?.trim() !== "OpenAIDE Test Agent") {
    await currentAgent.click();
    await page.getByRole("menu", { name: "Agent" })
      .getByRole("menuitemradio", { name: /OpenAIDE Test Agent/ })
      .click({ force: true });
  }
  await expect(page.getByRole("textbox", { name: "Message" }))
    .toHaveAttribute("contenteditable", "plaintext-only");
  const options = page.getByRole("button", { name: "Options", exact: true });
  if (await options.isVisible()) await options.click();
  // Drafting is allowed before preparation finishes. Wait for the fixture's live
  // session catalog before clicking controls whose capabilities are still loading.
  // A computer shows the mode itself; a phone keeps every option behind one chip that counts them.
  const mode = page.getByRole("button", { name: /^(Balanced|Verbose|Options · 1)$/ });
  await expect(mode).toBeVisible();
  await expect(mode).toBeEnabled();
  await expect(page.getByLabel("Send message")).toBeDisabled();
}

async function send(page, text) {
  const editor = page.getByRole("textbox", { name: "Message" });
  await editor.fill(text);
  await page.getByLabel("Send message").click();
}

/**
 * Waits for the turn that sending `text` started to finish. "Idle" alone can still be the
 * previous turn's status, so a finished reply (it carries its working time) must follow the
 * sent message as the newest Chat row.
 */
async function waitForReply(page, text) {
  await expect.poll(() => page.locator(".message-list-virtual-row").evaluateAll((rows, sent) => {
    const index = (row) => Number(row.dataset.index);
    const message = rows.find((row) => row.querySelector(".chat-user")?.textContent === sent);
    const newest = rows.reduce((last, row) => (!last || index(row) > index(last) ? row : last), undefined);
    return Boolean(message && newest && index(newest) > index(message) && newest.querySelector(".chat-action-time"));
  }, text)).toBe(true);
  await expect(page.getByLabel("Task status: Idle")).toHaveCount(1);
}

async function selectRenderedText(locator) {
  return locator.evaluate((element) => {
    const text = element.firstChild;
    if (!text?.textContent) throw new Error("The requested rendered text is missing.");
    const range = document.createRange();
    range.setStart(text, 0);
    range.setEnd(text, text.textContent.length);
    const selection = document.getSelection();
    selection?.removeAllRanges();
    selection?.addRange(range);
    document.dispatchEvent(new Event("selectionchange"));
    const endRange = range.cloneRange();
    endRange.collapse(false);
    const rect = endRange.getBoundingClientRect();
    return { left: rect.left, top: rect.top };
  });
}

function composerText(element) {
  // ComposerEditor adds one terminal <br> solely to keep a final empty line
  // visible and placeable. It is not part of the logical draft text.
  return element.innerText.endsWith("\n") ? element.innerText.slice(0, -1) : element.innerText;
}

async function startComposerConnectionTrace(page) {
  await page.evaluate(() => {
    const expected = ["ready", "reconnecting", "ready"];
    const transitions = [];
    const sample = () => {
      const status = document.querySelector(".composer-footer-status");
      const value = status?.textContent?.includes("Reconnecting") ? "reconnecting" : "ready";
      if (transitions.at(-1) !== value) transitions.push(value);
      const completed = expected.every((item, index) => transitions[index] === item);
      if (completed) {
        observer.disconnect();
        window.__openaideComposerConnectionTrace.completed = true;
      }
    };
    const observer = new MutationObserver(sample);
    window.__openaideComposerConnectionTrace = { completed: false, transitions };
    sample();
    if (!window.__openaideComposerConnectionTrace.completed) {
      observer.observe(document.body, {
        attributes: true,
        childList: true,
        subtree: true,
      });
    }
  });
}

async function waitForComposerConnectionRecovery(page) {
  await page.waitForFunction(() => window.__openaideComposerConnectionTrace?.completed === true);
  return page.evaluate(() => window.__openaideComposerConnectionTrace?.transitions ?? []);
}

async function reportClientLivenessExpiredOnNextHeartbeat(page) {
  const probePattern = "**/__openaide-app-server/probe";
  let pendingError;
  let expiredSessionId;
  let injectionEnabled = false;
  let injectedSequence;
  let resolveHeartbeat;
  let resolveInjected;
  const observed = [];
  const heartbeat = new Promise((resolve) => { resolveHeartbeat = resolve; });
  const injected = new Promise((resolve) => { resolveInjected = resolve; });
  const injectExpiry = async (route) => {
    const request = route.request();
    if (request.method() === "POST") {
      const body = request.postDataJSON();
      observed.push(`POST:${body?.transport ?? "unknown"}:${body?.message?.method ?? "no-method"}`);
      if (expiredSessionId && body?.sessionId !== expiredSessionId && body?.message?.method === "client/initialize") {
        // The replacement initialize proves the client consumed the expiry;
        // fulfilling a receive alone does not prove its body survived a wake.
        resolveInjected();
      }
      if (
        !expiredSessionId
        && body?.transport === "send"
        && body.message?.method === "client/heartbeat"
      ) {
        // Reproduce the App Server's real liveness-expiry response at the web proxy boundary.
        expiredSessionId = body.sessionId;
        pendingError = {
          jsonrpc: "2.0",
          id: body.message.id,
          error: {
            error: {
              code: "notInitialized",
              message: "client/initialize must succeed before product requests",
            },
          },
        };
        await route.fulfill({ status: 204, body: "" });
        resolveHeartbeat();
        return;
      }
      if (body?.sessionId === expiredSessionId && body?.transport !== "close") {
        // The synthetic response did not reach the real server, so quarantine this obsolete session.
        await route.fulfill({ status: 204, body: "" });
        return;
      }
    }
    if (request.method() === "GET"
      && request.headers()["x-openaide-session-id"] === expiredSessionId
      && injectionEnabled
      && pendingError) {
      observed.push("GET:inject");
      const after = Number(request.headers()["x-openaide-after"] ?? "0");
      injectedSequence ??= after + 1;
      // Match reliable HTTP replay: an aborted response does not acknowledge
      // the frame. Keep its sequence stable until the old session is replaced.
      await route.fulfill({
        status: 200,
        contentType: "application/json",
        body: JSON.stringify({ frames: after < injectedSequence ? [{ sequence: injectedSequence, message: pendingError }] : [] }),
      });
      return;
    }
    if (
      request.method() === "GET"
      && request.headers()["x-openaide-session-id"] === expiredSessionId
    ) {
      await route.fulfill({ status: 204, body: "" });
      return;
    }
    await route.continue();
  };
  const removeFault = async () => {
    if (page.isClosed()) return;
    try {
      await page.unroute(probePattern, injectExpiry);
    } catch (error) {
      if (!page.isClosed()) throw error;
    }
  };
  const waitForBoundary = async (boundary, describeFailure) => {
    let timeout;
    try {
      await Promise.race([
        boundary,
        new Promise((_, reject) => {
          timeout = setTimeout(() => reject(new Error(describeFailure())), 30_000);
        }),
      ]);
    } finally {
      clearTimeout(timeout);
    }
  };
  await page.route(probePattern, injectExpiry);
  try {
    await waitForBoundary(heartbeat, () => "Heartbeat was not observed");
    await page.evaluate(() => window.dispatchEvent(new Event("online")));
    injectionEnabled = true;
    await waitForBoundary(injected, () => `Heartbeat expiry was not consumed: ${observed.slice(-20).join(", ")}`);
    return removeFault;
  } catch (error) {
    await removeFault();
    throw error;
  }
}

/** How App Server answered each subscription to the Task, oldest first. */
async function taskSubscriptionResolutions(taskId) {
  return (await harness.appServerLog())
    .filter((line) => line.event === "task_subscription_resolved" && line.fields.task_id === taskId)
    .map((line) => ({ outcome: line.fields.outcome, fullReason: line.fields.full_reason ?? null }));
}

test("restores a private draft without starting a session and opens stored Chat on two clients", async ({ page, browser }) => {
  const preparations = async () => (await harness.appServerLog())
    .filter((entry) => entry.event === "native_session_prepare_started").length;
  await page.goto(`${harness.baseUrl}/new-task`);
  const options = page.getByRole("button", { name: "Options", exact: true });
  await expect(options).toBeVisible();
  const editor = page.getByRole("textbox", { name: "Message" });
  await editor.fill("private unsent message");
  await expect(page.getByRole("button", { name: /^(Balanced|Verbose)$/ })).toBeVisible();
  const before = await preparations();
  await page.reload();
  await expect(editor).toHaveText("private unsent message");
  await expect(options).toBeVisible();
  expect(await preparations()).toBe(before);
  await send(page, "stored chat for two clients");
  await waitForReply(page, "stored chat for two clients");
  const after = await preparations();
  const other = await browser.newPage({ viewport: { width: 390, height: 844 } });
  try {
    await other.goto(page.url());
    await expect(other.locator("p.chat-user")).toHaveText(["stored chat for two clients"]);
    await page.reload();
    await expect(page.locator("p.chat-user")).toHaveText(["stored chat for two clients"]);
    expect(await preparations()).toBe(after);
  } finally {
    await other.close();
  }
});
