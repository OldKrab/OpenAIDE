import { readFile } from "node:fs/promises";
import path from "node:path";
import { expect, test } from "@playwright/test";
import { startFullStackHarness } from "./full-stack-harness.mjs";

test.describe.configure({ mode: "serial" });
test.setTimeout(60_000);
test.use({ actionTimeout: 10_000 });
let harness;
test.beforeAll(async ({}, testInfo) => {
  testInfo.setTimeout(180_000);
  harness = await startFullStackHarness();
});
test.afterAll(async () => { await harness?.close(); });
test.afterEach(async ({}, testInfo) => {
  if (testInfo.status !== testInfo.expectedStatus) {
    const diagnostics = await readFile(path.join(harness.stateRoot, "diagnostics/logs/openaide-app-server.jsonl")).catch(() => Buffer.from("Diagnostics unavailable"));
    await testInfo.attach("app-server.jsonl", { body: diagnostics, contentType: "text/plain" });
    await testInfo.attach("full-stack.log", { body: Buffer.from(harness.logs.join("\n")), contentType: "text/plain" });
  }
});

test("Archive acts immediately and Delete removes archived history from both viewing clients", async ({ page, browser }, testInfo) => {
  await page.setViewportSize({ width: 1280, height: 850 });
  await prepare(page);
  await send(page, "smoke:basic");
  await expect(page.getByLabel("Task status: Idle")).toBeVisible();
  const taskUrl = page.url();
  await openMenu(page, "Smoke task");
  await page.getByRole("menuitem", { name: "Archive task", exact: true }).click();
  await expect(page).toHaveURL(/\/new-task/);
  await page.getByRole("button", { name: "Archive", exact: true }).click();
  const row = page.getByRole("listitem").filter({ hasText: "Smoke task" }).first();
  await row.locator(".task-open").click();
  await expect(page).toHaveURL(taskUrl);

  const secondContext = await browser.newContext({ viewport: { width: 1280, height: 850 } });
  const second = await secondContext.newPage();
  await second.goto(taskUrl);
  await expect(second.getByLabel("Task chat")).toBeVisible();
  // Reselecting the same route must not detach its removal handling.
  await second.getByRole("button", { name: "Archive", exact: true }).click();
  await second.getByRole("listitem").filter({ hasText: "Smoke task" }).first().locator(".task-open").click();
  await expect(second).toHaveURL(taskUrl);
  await openMenu(page, "Smoke task");
  await page.getByRole("menuitem", { name: "Delete session…" }).click();
  const dialog = page.getByRole("dialog", { name: "Delete session?" });
  await expect(dialog).toContainText("No queued messages.");
  await expect(dialog).toContainText("This does not promise permanent erasure");
  await page.screenshot({ path: testInfo.outputPath("delete-archived-wide.png") });
  await dialog.getByRole("button", { name: "Delete session", exact: true }).click();
  await expect(page).toHaveURL(/\/new-task/);
  await expect(second).toHaveURL(/\/new-task/);
  // Clients leave as soon as the removal is committed; Delete logs its outcome after local cleanup.
  const isDeleted = (line) => line.event === "native_session_delete_completed" && line.fields.outcome === "deleted";
  await expect.poll(async () => (await harness.appServerLog()).some(isDeleted)).toBe(true);
  const diagnosticLines = await harness.appServerLog();
  const deletion = diagnosticLines.find(isDeleted);
  expect(diagnosticLines.some((line) => line.event === "acp_session_delete_completed"
    && line.fields.operation_id === deletion.fields.operation_id && line.fields.outcome === "success")).toBe(true);
  await expect(page.getByRole("listitem").filter({ hasText: "Smoke task" })).toHaveCount(0);
  await secondContext.close();
});

test("narrow navigation requires the extra active-work confirmation", async ({ page }, testInfo) => {
  await page.setViewportSize({ width: 390, height: 844 });
  await prepare(page);
  await send(page, "smoke:hold");
  await expect(page.getByText("Waiting for steering", { exact: true })).toBeVisible();
  await page.getByRole("button", { name: "Open task navigation", exact: true }).click();
  // A touch on a drawer that is still sliding in catches the drawer instead of pressing the row.
  await page.waitForFunction(() => document.querySelector(".web-workbench-shell .sidebar")?.getAnimations().length === 0);
  await longPressMenu(page, "smoke:hold");
  await page.getByRole("menuitem", { name: "Delete session…" }).click();
  const ordinary = page.getByRole("dialog", { name: "Delete session?" });
  await ordinary.getByRole("button", { name: "Continue", exact: true }).click();
  const active = page.getByRole("dialog", { name: "Delete while work is active?" });
  await expect(active).toContainText("If the Agent refuses, the task stays available");
  const geometry = await active.evaluate((element) => ({ width: element.getBoundingClientRect().width, scrollWidth: element.scrollWidth, clientWidth: element.clientWidth }));
  expect(geometry.width).toBeLessThanOrEqual(390);
  expect(geometry.scrollWidth).toBe(geometry.clientWidth);
  await page.screenshot({ path: testInfo.outputPath("delete-active-narrow.png") });
  await active.getByRole("button", { name: "Delete session", exact: true }).click();
  await expect(page).toHaveURL(/\/new-task/);
});

async function prepare(page) {
  await page.goto(`${harness.baseUrl}/new-task`);
  const context = page.getByLabel("Task start context");
  const agent = context.locator(".new-task-context-anchor-agent > button");
  await expect(agent).toBeVisible();
  if ((await agent.textContent())?.trim() !== "OpenAIDE Test Agent") {
    await agent.click();
    await page.getByRole("menu", { name: "Agent" }).getByRole("menuitemradio", { name: /OpenAIDE Test Agent/ }).click();
  }
}
async function send(page, text) {
  await page.getByRole("textbox", { name: "Message" }).fill(text);
  // A phone keeps every option behind one chip that counts them.
  await expect(page.getByRole("button", { name: /^(Balanced|Options · 1)$/ })).toBeEnabled();
  await page.getByLabel("Send message").click();
  await expect(page).toHaveURL(/\/task\/task_/);
}
// On a phone the row's `…` is hidden; a held touch opens the same actions menu.
async function longPressMenu(page, title) {
  const row = page.getByRole("listitem").filter({ hasText: title }).first();
  const box = await row.boundingBox();
  const touch = { pointerType: "touch", isPrimary: true, pointerId: 1, clientX: box.x + 40, clientY: box.y + box.height / 2 };
  await row.dispatchEvent("pointerdown", touch);
  await expect(row.getByRole("button", { name: `Task actions for ${title}`, exact: true })).toHaveAttribute("aria-expanded", "true");
  await row.dispatchEvent("pointerup", touch);
}
async function openMenu(page, title) {
  const row = page.getByRole("listitem").filter({ hasText: title }).first();
  await row.hover();
  await row.getByRole("button", { name: `Task actions for ${title}`, exact: true }).click();
}
