import { expect, test } from "@playwright/test";
import { mkdir, mkdtemp, readFile, rename, rm, symlink, writeFile } from "node:fs/promises";
import path from "node:path";
import os from "node:os";
import { startFullStackHarness } from "./full-stack-harness.mjs";

test.describe.configure({ mode: "serial" });
test.use({ actionTimeout: 10_000 });
test.setTimeout(120_000);

let harness;
const shots = path.join("test-results", `file-viewer-layout-${process.env.OPENAIDE_SMOKE_FRONTEND ?? "web"}`);

test.beforeAll(async ({}, testInfo) => {
  testInfo.setTimeout(120_000);
  harness = await startFullStackHarness({ frontend: process.env.OPENAIDE_SMOKE_FRONTEND ?? "web" });
  await mkdir(shots, { recursive: true });
});

test.afterAll(async ({}, testInfo) => {
  testInfo.setTimeout(30_000);
  await harness?.close();
});

test("opens a Chat file link beside Chat, keeps Plan on Chat, and returns from Project files on a phone", async ({ page }) => {
  await page.setViewportSize({ width: 1_280, height: 800 });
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
  const editor = page.getByRole("textbox", { name: "Message" });
  await editor.fill("smoke:file-viewer-layout");
  await page.getByLabel("Send message").click();

  const chat = page.getByLabel("Task chat");
  await expect(page).toHaveURL(/\/task\/task_/);
  const readme = chat.getByRole("link", { name: "README.md" });
  await expect(readme).toBeVisible();
  await readme.click();

  const panel = page.getByRole("complementary", { name: "Project files", exact: true });
  const fileViewer = panel.getByRole("group", { name: "File Viewer" });
  await expect(fileViewer).toBeVisible();
  // The file opens beside Chat, not instead of it.
  await expect(page.getByRole("textbox", { name: "Message" })).toBeVisible();
  await expect(panel.getByRole("button", { name: "Files", exact: true })).toHaveAttribute("aria-pressed", "true");
  const downloadEvent = page.waitForEvent("download");
  await fileViewer.getByRole("button", { name: "Download file", exact: true }).click();
  const download = await downloadEvent;
  expect(download.suggestedFilename()).toBe("README.md");
  expect(await readFile(await download.path())).toEqual(await readFile("README.md"));

  await page.screenshot({ path: path.join(shots, "wide-file-open.png") });
  const explorer = panel.locator('.project-files-list[data-view="files"]');
  await expect(explorer.getByText("Loading files…", { exact: true })).toHaveCount(0);
  const scrollBefore = await explorer.evaluate(el => { el.scrollTop = 500; return el.scrollTop; });
  expect(scrollBefore).toBeGreaterThan(100);
  await panel.getByRole("button", { name: "Close Project files", exact: true }).click();
  await expect(page.locator(".task-panel.project-files-panel")).toHaveAttribute("aria-hidden", "true");
  await page.evaluate(() => {
    window.explorerScrollSamples = [];
    let frames = 0;
    const sample = () => {
      const list = document.querySelector('.project-files-list[data-view="files"]');
      if (list?.getClientRects().length) window.explorerScrollSamples.push(list.scrollTop);
      if (++frames < 90) requestAnimationFrame(sample);
      else window.explorerScrollFinished = true;
    };
    requestAnimationFrame(sample);
  });
  // Reopening refreshes the tree; the rows it replaces stay in place meanwhile.
  await page.getByRole("button", { name: /^Project files/ }).click();
  await page.waitForFunction(() => window.explorerScrollFinished);
  const samples = await page.evaluate(() => window.explorerScrollSamples);
  expect(samples.length).toBeGreaterThan(0);
  expect(Math.max(...samples) - Math.min(...samples), "Reopening Files moved the explorer during refresh").toBeLessThanOrEqual(1);
  expect(samples.at(-1)).toBe(scrollBefore);

  await panel.getByRole("button", { name: "Close Project files", exact: true }).click();
  await expect(page.getByRole("textbox", { name: "Message" })).toBeVisible();
  // Native windows enforce 880×600, so the phone flow is not reachable in the Desktop shell.
  if (process.env.OPENAIDE_SMOKE_FRONTEND === "desktop") return;
  await page.setViewportSize({ width: 390, height: 844 });
  const hidePlan = page.getByRole("button", { name: "Hide Plan", exact: true });
  if (await hidePlan.isVisible()) await hidePlan.click();
  await readme.click();
  await expect(fileViewer).toBeVisible();
  // A phone shows one file at a time: a direct link leads back to Chat.
  await expect(fileViewer.getByRole("tab", { name: "README.md" })).toBeHidden();
  await expect(fileViewer.getByRole("button", { name: "Show Markdown preview" })).toBeVisible();
  const overflow = await fileViewer.evaluate((el) => el.scrollWidth - el.clientWidth);
  expect(overflow, "The reader scrolled sideways on a phone").toBeLessThanOrEqual(0);
  // Measure actual wrapped text boxes: preview prose needs visible leading between lines.
  for (const tag of ["p", "li"]) {
    const gaps = await fileViewer.locator(`.file-viewer-markdown ${tag}`).evaluateAll(elements => {
      return elements.filter(element => !element.childElementCount).flatMap(element => {
        const walker = document.createTreeWalker(element, NodeFilter.SHOW_TEXT);
        const lines = new Map();
        while (walker.nextNode()) {
          const node = walker.currentNode;
          for (let offset = 0; offset < node.textContent.length; offset++) {
            if (!node.textContent[offset].trim()) continue;
            const range = document.createRange();
            range.setStart(node, offset);
            range.setEnd(node, offset + 1);
            const rect = range.getBoundingClientRect();
            if (rect.height) lines.set(rect.top, Math.max(lines.get(rect.top) ?? 0, rect.bottom));
          }
        }
        const rows = [...lines].sort((a, b) => a[0] - b[0]);
        return rows.slice(1).map((row, index) => row[0] - rows[index][1]);
      });
    });
    expect(gaps.length, `Expected wrapped ${tag} text`).toBeGreaterThan(0);
    expect(Math.min(...gaps), `Cramped Markdown ${tag} lines`).toBeGreaterThanOrEqual(3);
  }
  await page.screenshot({ path: path.join(shots, "phone-file-open.png") });

  await fileViewer.getByRole("button", { name: "Show raw Markdown" }).click();
  await fileViewer.locator(".file-viewer-line").first().click();
  await fileViewer.getByRole("button", { name: "Quote only", exact: true }).click();
  // The quote stays marked on its line, and the way back says a comment is waiting.
  await expect(fileViewer.getByRole("button", { name: "Quoted lines: add a comment or remove" })).toBeVisible();
  await panel.getByRole("button", { name: "Chat · 1 comment", exact: true }).click();
  const composer = page.getByRole("textbox", { name: "Message" });
  await expect(composer).toBeVisible();
  await expect(composer).toContainText("README.md:1");
  // Project files stays in the phone bar; the less used Task controls wait under More.
  const bar = page.locator(".mobile-workbench-bar");
  await expect(bar.getByRole("button", { name: /^Project files/ })).toBeVisible();
  await bar.getByRole("button", { name: "More Task actions", exact: true }).click();
  await expect(bar.locator("#mobile-task-more")).toBeVisible();
  await page.screenshot({ path: path.join(shots, "phone-task-actions.png") });
  await bar.getByRole("button", { name: "Hide more Task actions", exact: true }).click();
  await page.screenshot({ path: path.join(shots, "phone-back-to-chat.png") });

  const phonePlan = page.locator("aside.task-plan-drawer[data-open='true']");
  if (!await phonePlan.isVisible()) await page.getByRole("button", { name: "Open Plan", exact: true }).click();
  await expect(phonePlan).toBeVisible();
  await page.screenshot({ path: path.join(shots, "phone-plan-open.png") });
  const gap = await page.evaluate(() => {
    const bar = document.querySelector(".mobile-workbench-bar")?.getBoundingClientRect();
    const drawer = document.querySelector("aside.task-plan-drawer[data-open='true']")?.getBoundingClientRect();
    const workbench = document.querySelector(".task-workbench")?.getBoundingClientRect();
    return { bar, drawer, workbench };
  });
  const barBottom = gap.bar.y + gap.bar.height;
  expect(gap.workbench.y - barBottom).toBeLessThan(48);
  expect(gap.workbench.width).toBeGreaterThan(380);
  expect(gap.drawer.y - barBottom, `Plan started ${gap.drawer.y - barBottom}px below the bar`).toBeLessThan(16);
});


test("phone file link returns to the same reading position in one Back", async ({ page }) => {
  test.skip(process.env.OPENAIDE_SMOKE_FRONTEND === "desktop");
  await page.setViewportSize({ width: 390, height: 844 });
  await page.goto(`${harness.baseUrl}/new-task`);
  const editor = page.getByRole("textbox", { name: "Message" });
  await editor.fill("smoke:phone-file-link");
  await page.getByLabel("Send message").click();
  const link = page.getByRole("link", { name: "Read instructions" });
  await expect(link).toBeVisible();
  const list = page.locator(".message-list");
  // Newly mounted rows can change the scroll range after a wheel gesture. Measure the
  // visible link once its position has settled, independent of estimated row heights.
  const position = () => link.evaluate(async el => {
    let top = el.getBoundingClientRect().top;
    for (let stable = 0; stable < 5;) {
      await new Promise(requestAnimationFrame);
      const next = el.getBoundingClientRect().top;
      stable = next === top ? stable + 1 : 0;
      top = next;
    }
    return top;
  });
  const distanceFromEnd = () => list.evaluate(el => el.scrollHeight - el.scrollTop - el.clientHeight);
  await expect.poll(distanceFromEnd).toBeLessThanOrEqual(2);

  // First stay closer to the end than the height of the phone toolbar. Then read farther
  // up, where losing measured heights of offscreen rows would put a different message here.
  for (const amount of [40, 280]) {
    const initial = await distanceFromEnd();
    await list.hover();
    await page.mouse.wheel(0, -amount);
    await expect.poll(distanceFromEnd).toBeGreaterThan(initial + amount / 2);
    await expect(link).toBeInViewport();
    const before = await position();
    await link.click();
    await expect(page.getByRole("group", { name: "File Viewer" })).toBeVisible();
    // Android sends this event for system Back. The toolbar path is covered with a quote above.
    await page.evaluate(() => window.dispatchEvent(new Event("openaide:back", { cancelable: true })));
    await expect(editor).toBeVisible();
    await expect(link).toBeInViewport();
    expect(await position()).toBeCloseTo(before, 0);
  }
  // A subsequent visit from the header should start at the list.
  await page.getByRole("button", { name: /^Project files/ }).click();
  await expect(page.getByRole("complementary", { name: "Files", exact: true })).toBeVisible();
});

test("downloads current binary bytes through a relative symlink link and retries missing files", async ({ page }) => {
  const directory = await mkdtemp(path.join(os.tmpdir(), "openaide-download-test-"));
  const target = path.join(directory, "actual.bin");
  const alias = path.join(directory, "сборка build.vsix");
  try {
    await writeFile(target, Buffer.from([0xff, 0]));
    await symlink(target, alias);
    await page.setViewportSize({ width: 1280, height: 800 });
    await page.goto(`${harness.baseUrl}/new-task`);
    await expect(page.getByLabel("New task")).toBeVisible();
    const currentAgent = page.getByLabel("Task start context").locator(".new-task-context-anchor-agent > button");
    if ((await currentAgent.textContent())?.trim() !== "OpenAIDE Test Agent") {
      await currentAgent.click();
      await page.getByRole("menu", { name: "Agent" }).getByRole("menuitemradio", { name: /OpenAIDE Test Agent/ }).click({ force: true });
    }
    await page.getByRole("textbox", { name: "Message" }).fill(`smoke:file-viewer-layout\ndownload-file:${path.relative(process.cwd(), alias)}`);
    await page.getByLabel("Send message").click();
    await page.getByLabel("Task chat").getByRole("link", { name: "Build", exact: true }).click();
    const viewer = page.getByRole("group", { name: "File Viewer" });
    await expect(viewer.getByText("Unsupported file", { exact: true })).toBeVisible();
    const bytes = Buffer.alloc(2 * 1024 * 1024, 0xfd);
    await writeFile(target, bytes);
    const [download] = await Promise.all([
      page.waitForEvent("download"),
      viewer.getByRole("button", { name: "Download file", exact: true }).click(),
    ]);
    expect(download.suggestedFilename()).toBe("сборка build.vsix");
    expect(await readFile(await download.path())).toEqual(bytes);
    await page.screenshot({ path: path.join(shots, "wide-binary-download.png") });

    const planTrigger = page.locator(".task-plan-drawer-trigger");
    if (await planTrigger.isVisible() && await planTrigger.getAttribute("aria-expanded") === "true") await planTrigger.click();
    await rename(target, path.join(directory, "moved.bin"));
    await page.setViewportSize({ width: 390, height: 844 });
    await viewer.getByRole("button", { name: "Download file", exact: true }).click();
    await expect(viewer.getByRole("alert")).toContainText("File not found");
    await page.screenshot({ path: path.join(shots, "phone-download-error.png") });
    await writeFile(target, Buffer.from([0xfa, 0]));
    const [retried] = await Promise.all([
      page.waitForEvent("download"),
      viewer.getByRole("button", { name: "Retry download" }).click(),
    ]);
    expect(await readFile(await retried.path())).toEqual(Buffer.from([0xfa, 0]));
    await expect(viewer.getByRole("alert")).toHaveCount(0);
    await expect(viewer.getByText("Unsupported file", { exact: true })).toBeVisible();
  } finally {
    await rm(directory, { recursive: true, force: true });
  }
});

test("shows a bounded photo preview with zoom and original download", async ({ page }) => {
  const directory = await mkdtemp(path.join(os.tmpdir(), "openaide-photo-test-"));
  const filename = "large-photo.jpg";
  const imagePath = path.join(directory, filename);
  try {
    // An optional local source verifies a reported photo without checking personal content into the repo.
    const original = process.env.OPENAIDE_SMOKE_IMAGE
      ? await readFile(process.env.OPENAIDE_SMOKE_IMAGE)
      : await photoFixture(page);
    await writeFile(imagePath, original);
    await page.setViewportSize({ width: 1280, height: 800 });
    await page.goto(`${harness.baseUrl}/new-task`);
    await expect(page.getByLabel("New task")).toBeVisible();
    const agent = page.getByLabel("Task start context").locator(".new-task-context-anchor-agent > button");
    if ((await agent.textContent())?.trim() !== "OpenAIDE Test Agent") {
      await agent.click();
      await page.getByRole("menu", { name: "Agent" }).getByRole("menuitemradio", { name: /OpenAIDE Test Agent/ }).click({ force: true });
    }
    await page.getByRole("textbox", { name: "Message" }).fill(`smoke:file-viewer-layout\ndownload-file:${imagePath}`);
    await page.getByLabel("Send message").click();
    await page.getByLabel("Task chat").getByRole("link", { name: "Build", exact: true }).click();
    const viewer = page.getByRole("group", { name: "File Viewer" });
    const image = viewer.getByRole("img", { name: filename, exact: true });
    await expect(image).toBeVisible();
    await expect.poll(() => image.evaluate((img) => img.complete && img.naturalWidth > 0)).toBe(true);
    await expect(viewer.getByText("Reduced image preview", { exact: true })).toBeVisible();
    const dimensions = await image.evaluate((img) => ({ width: img.naturalWidth, height: img.naturalHeight }));
    expect(Math.max(dimensions.width, dimensions.height)).toBeLessThanOrEqual(2048);
    expect(await image.evaluate((img) => atob(img.src.split(",")[1]).length)).toBeLessThanOrEqual(2 * 1024 * 1024);
    await viewer.getByRole("button", { name: "Zoom image in", exact: true }).click();
    await expect(viewer.getByRole("button", { name: "Reset image zoom" })).toHaveText("125%");
    await viewer.getByRole("button", { name: "Reset image zoom" }).click();
    const plan = page.locator(".task-plan-drawer-trigger");
    if (await plan.isVisible() && await plan.getAttribute("aria-expanded") === "true") await plan.click();
    await page.screenshot({ path: path.join(shots, "wide-photo-preview.png"), animations: "disabled" });
    await page.setViewportSize({ width: 390, height: 844 });
    await expect(viewer.getByText("Reduced image preview", { exact: true })).toBeVisible();
    await expect(image).toBeVisible();
    await page.screenshot({ path: path.join(shots, "phone-photo-preview.png"), animations: "disabled" });
    const [download] = await Promise.all([
      page.waitForEvent("download"),
      viewer.getByRole("button", { name: "Download file", exact: true }).click(),
    ]);
    expect(download.suggestedFilename()).toBe(filename);
    expect(await readFile(await download.path())).toEqual(original);
  } finally {
    await rm(directory, { recursive: true, force: true });
  }
});

test("renders PDF content that needs the bundled decoders and CMaps", async ({ page }) => {
  const directory = await mkdtemp(path.join(os.tmpdir(), "openaide-pdf-test-"));
  const pdfPath = path.join(directory, "scan.pdf");
  try {
    await writeFile(pdfPath, BUNDLED_DATA_PDF);
    await page.setViewportSize({ width: 1280, height: 800 });
    await page.goto(`${harness.baseUrl}/new-task`);
    await expect(page.getByLabel("New task")).toBeVisible();
    const agent = page.getByLabel("Task start context").locator(".new-task-context-anchor-agent > button");
    if ((await agent.textContent())?.trim() !== "OpenAIDE Test Agent") {
      await agent.click();
      await page.getByRole("menu", { name: "Agent" }).getByRole("menuitemradio", { name: /OpenAIDE Test Agent/ }).click();
    }
    await page.getByRole("textbox", { name: "Message" }).fill(`smoke:file-viewer-layout\ndownload-file:${pdfPath}`);
    await page.getByLabel("Send message").click();
    await page.getByLabel("Task chat").getByRole("link", { name: "Build", exact: true }).click();
    const viewer = page.getByRole("group", { name: "File Viewer" });
    await expect(viewer.getByText("Page 1 of 1", { exact: true })).toBeVisible({ timeout: 30_000 });
    const pdf = viewer.frameLocator("iframe");
    await expect(pdf.locator(".textLayer").first()).toContainText("中文");
    const paintedImage = () => pdf.locator(".page canvas").first().evaluate((canvas) => {
      const { data } = canvas.getContext("2d").getImageData(0, 0, canvas.width, canvas.height);
      for (let index = 0; index < data.length; index += 4) if (data[index] > 180 && data[index + 1] < 70) return true;
      return false;
    });
    await expect.poll(paintedImage, "The JPEG 2000 image was not decoded").toBe(true);
  } finally {
    await rm(directory, { recursive: true, force: true });
  }
});

test("renders a PDF with selectable text inside the sandboxed viewer", async ({ page }) => {
  const directory = await mkdtemp(path.join(os.tmpdir(), "openaide-pdf-test-"));
  const filename = "report.pdf";
  const pdfPath = path.join(directory, filename);
  try {
    const original = pdfFixture(["OpenAIDE first page", "OpenAIDE second page"]);
    await writeFile(pdfPath, original);
    await page.setViewportSize({ width: 1280, height: 800 });
    await page.goto(`${harness.baseUrl}/new-task`);
    await expect(page.getByLabel("New task")).toBeVisible();
    const agent = page.getByLabel("Task start context").locator(".new-task-context-anchor-agent > button");
    if ((await agent.textContent())?.trim() !== "OpenAIDE Test Agent") {
      await agent.click();
      await page.getByRole("menu", { name: "Agent" }).getByRole("menuitemradio", { name: /OpenAIDE Test Agent/ }).click({ force: true });
    }
    await page.getByRole("textbox", { name: "Message" }).fill(`smoke:file-viewer-layout\ndownload-file:${pdfPath}`);
    await page.getByLabel("Send message").click();
    await page.getByLabel("Task chat").getByRole("link", { name: "Build", exact: true }).click();
    const viewer = page.getByRole("group", { name: "File Viewer" });
    await expect(viewer.getByText("Page 1 of 2", { exact: true })).toBeVisible({ timeout: 30_000 });
    const frame = viewer.locator("iframe");
    await expect(frame).toHaveAttribute("sandbox", "allow-scripts");
    const pdf = viewer.frameLocator("iframe");
    // The text layer is what makes the rendered page selectable and searchable.
    await expect(pdf.locator(".textLayer").first()).toContainText("OpenAIDE first page");
    const inked = () => pdf.locator(".page canvas").first().evaluate((canvas) => {
      const { data } = canvas.getContext("2d").getImageData(0, 0, canvas.width, canvas.height);
      for (let index = 0; index < data.length; index += 4) if (data[index] < 128 && data[index + 3] > 0) return true;
      return false;
    });
    await expect.poll(inked, "The first page painted no glyphs").toBe(true);
    const fittedWidth = (await pdf.locator(".page").first().boundingBox()).width;
    await viewer.getByRole("button", { name: "Zoom PDF in", exact: true }).click();
    await expect(viewer.getByRole("button", { name: "Fit PDF to width" })).toHaveText(/^\d+%$/);
    await expect.poll(async () => (await pdf.locator(".page").first().boundingBox()).width).toBeGreaterThan(fittedWidth);
    await viewer.getByRole("button", { name: "Fit PDF to width" }).click();
    await expect(viewer.getByRole("button", { name: "Fit PDF to width" })).toHaveText("Fit");
    await pdf.locator("#container").evaluate((container) => container.scrollTo(0, container.scrollHeight));
    await expect(viewer.getByText("Page 2 of 2", { exact: true })).toBeVisible();
    const plan = page.locator(".task-plan-drawer-trigger");
    if (await plan.isVisible() && await plan.getAttribute("aria-expanded") === "true") await plan.click();
    await page.screenshot({ path: path.join(shots, "wide-pdf-preview.png"), animations: "disabled" });
    await page.emulateMedia({ colorScheme: "dark" });
    await page.screenshot({ path: path.join(shots, "wide-pdf-preview-dark.png"), animations: "disabled" });
    await page.emulateMedia({ colorScheme: "light" });

    await page.setViewportSize({ width: 390, height: 844 });
    // A fitted document follows the narrower panel instead of overflowing it sideways.
    await expect.poll(async () => (await pdf.locator(".page").first().boundingBox()).width).toBeLessThanOrEqual(390);
    await page.screenshot({ path: path.join(shots, "phone-pdf-preview.png"), animations: "disabled" });
    const [download] = await Promise.all([
      page.waitForEvent("download"),
      viewer.getByRole("button", { name: "Download file", exact: true }).click(),
    ]);
    expect(await readFile(await download.path())).toEqual(original);

    // Refresh rereads the current bytes: a file that stopped being a PDF document fails in place.
    await writeFile(pdfPath, "%PDF-1.4\nnot a document\n");
    await viewer.getByRole("button", { name: "Refresh snapshot", exact: true }).click();
    await expect(viewer.getByRole("alert")).toContainText("Invalid PDF");
    await page.screenshot({ path: path.join(shots, "phone-pdf-invalid.png"), animations: "disabled" });
  } finally {
    await rm(directory, { recursive: true, force: true });
  }
});

test("reviews changes and files beside Chat, comments on lines, and browses a Project without a Task", async ({ page }) => {
  const filename = "000-project-access-smoke.ts";
  await writeFile(filename, "export const first = 1;\nexport const second = 2;\nexport const projectAccessNeedle = 3;\n");
  try {
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto(`${harness.baseUrl}/new-task?desktop-platform=${process.env.OPENAIDE_SMOKE_DESKTOP_PLATFORM ?? "macos"}`);
    await page.getByRole("textbox", { name: "Message" }).fill(`smoke:file-viewer-layout\ndownload-file:${filename}`);
    await page.getByLabel("Send message").click();
    await expect(page.getByLabel("Task chat").getByRole("link", { name: "README.md" })).toBeVisible();
    const composer = page.getByRole("textbox", { name: "Message" });
    await composer.fill("Keep this draft");

    // The header entry says how much changed before the panel is opened.
    const entry = page.getByRole("button", { name: /^Project files, \d+ changed files?/ });
    await expect(entry).toBeVisible();
    await entry.click();
    const panel = page.getByRole("complementary", { name: "Project files", exact: true });
    const changesView = panel.getByRole("button", { name: /^Changes/ });
    const filesView = panel.getByRole("button", { name: "Files", exact: true });
    await expect(changesView).toHaveAttribute("aria-pressed", "true");
    await expect(composer).toBeVisible();

    // Changes: the new file is listed with its counts, and its diff takes a comment on a line.
    const changed = panel.getByRole("complementary", { name: "Changed files" }).locator(".project-files-row").filter({ hasText: filename });
    await expect(changed).toContainText("+3");
    await changed.click();
    const section = panel.getByRole("region", { name: filename, exact: true });
    const diff = section.locator(".file-code-reader");
    await expect(diff).toHaveAttribute("data-diff", "true");
    await diff.locator(".file-viewer-line").nth(1).click();
    await section.getByRole("textbox", { name: "Comment" }).fill("Why two?");
    await page.screenshot({ path: path.join(shots, "project-diff-comment.png") });
    await section.getByRole("button", { name: "Add comment", exact: true }).click();
    await expect(composer).toContainText("Keep this draft");
    await expect(composer).toContainText("working copy lines 2");
    await expect(composer).toContainText("Why two?");
    // A saved comment can be reworded or taken back; the message follows.
    await section.getByRole("button", { name: "Edit comment" }).click();
    await section.getByRole("textbox", { name: "Comment" }).fill("Why not three?");
    await section.getByRole("button", { name: "Save", exact: true }).click();
    await expect(composer).toContainText("Why not three?");
    await expect(composer).not.toContainText("Why two?");
    await section.getByRole("button", { name: "Edit comment" }).click();
    await section.getByRole("button", { name: "Remove", exact: true }).click();
    await expect(composer).not.toContainText("working copy lines 2");
    await expect(composer).toContainText("Keep this draft");

    // One file at a time is a choice that survives a reload.
    await panel.getByRole("button", { name: "One file at a time", exact: true }).click();
    await expect(panel.locator(".project-files-one")).toContainText(filename);
    await expect(panel.getByRole("button", { name: "Next changed file" })).toBeVisible();
    await page.screenshot({ path: path.join(shots, "project-changes-one-file.png") });
    await panel.getByRole("button", { name: "All changes on one page", exact: true }).click();

    // Files is a separate view with File Tabs; a range is two clicks, without a toolbar.
    await section.getByRole("button", { name: "Open in Files", exact: true }).click();
    await expect(filesView).toHaveAttribute("aria-pressed", "true");
    await expect(panel.getByRole("tab", { name: filename })).toBeVisible();
    const reader = panel.getByRole("group", { name: "File Viewer" }).locator(".file-code-reader");
    await expect(reader).not.toHaveAttribute("data-diff", "true");
    await reader.locator(".file-viewer-line").nth(0).click();
    await reader.locator(".file-viewer-line").nth(2).click();
    await expect(reader.locator('[data-selected="true"]')).toHaveCount(3);
    const box = reader.getByRole("form", { name: "Comment on the selected lines" });
    const third = await reader.locator(".file-viewer-line").nth(2).boundingBox();
    expect((await box.boundingBox()).y - (third.y + third.height), "The comment box left its lines").toBeLessThan(24);
    await page.screenshot({ path: path.join(shots, "project-source-selection.png") });
    await box.getByRole("button", { name: "Quote only", exact: true }).click();
    await expect(composer).toContainText(`${filename}:1–3`);
    await expect(reader.getByRole("button", { name: "Quoted lines: add a comment or remove" })).toBeVisible();

    // Dragging over code copies characters; it does not pick lines.
    const code = reader.locator(".file-viewer-code").first();
    const bounds = await code.boundingBox();
    await page.mouse.move(bounds.x + 2, bounds.y + bounds.height / 2);
    await page.mouse.down();
    await page.mouse.move(bounds.x + 83, bounds.y + bounds.height / 2, { steps: 8 });
    await page.mouse.up();
    expect((await page.evaluate(() => window.getSelection().toString())).length).toBeGreaterThan(0);
    await expect(box).toHaveCount(0);
    await page.evaluate(() => window.getSelection().removeAllRanges());

    // Search is a palette over the panel: by name, or by content landing on the line.
    await page.keyboard.press("Control+Shift+F");
    const palette = page.getByRole("dialog", { name: "Search files" });
    await palette.getByRole("textbox", { name: "Search file contents" }).fill("projectAccessNeedle");
    await palette.locator(".project-files-palette-list > button").filter({ hasText: filename }).first().click();
    await expect(palette).toHaveCount(0);
    await expect(reader.locator('[data-focus="true"]')).toContainText("projectAccessNeedle");
    // Each view keeps its own place: the tree is where it was left after a look at the diff.
    const tree = panel.getByRole("tree", { name: "Workspace files" });
    await tree.getByRole("treeitem", { name: "docs", exact: true }).click();
    await expect(tree.getByRole("treeitem", { name: "adr", exact: true })).toBeVisible();
    await panel.getByRole("button", { name: "Show diff", exact: true }).click();
    await expect(changesView).toHaveAttribute("aria-pressed", "true");
    await expect(tree).toBeHidden();
    await filesView.click();
    await expect(tree.getByRole("treeitem", { name: "adr", exact: true })).toBeVisible();
    await expect(panel.getByText("Loading files…", { exact: true })).toHaveCount(0);
    await changesView.click();

    // The panel can take the whole Task Page and give it back.
    await panel.getByRole("button", { name: "Maximize", exact: true }).click();
    await expect(composer).toBeHidden();
    await page.screenshot({ path: path.join(shots, "project-maximized.png") });
    await panel.getByRole("button", { name: "Show Chat", exact: true }).click();
    await expect(composer).toBeVisible();
    await panel.getByRole("button", { name: "Close Project files", exact: true }).click();
    await page.getByLabel("Task chat").getByRole("link", { name: "Build", exact: true }).click();
    await expect(filesView).toHaveAttribute("aria-pressed", "true");
    await expect(reader).toBeVisible();
    await page.emulateMedia({ colorScheme: "dark" });
    await page.screenshot({ path: path.join(shots, "project-dark.png") });
    await page.emulateMedia({ colorScheme: "light" });
    // At the Desktop window minimum with the sidebar open, the column is too narrow to share:
    // the panel covers Chat, and Close is the way back.
    await page.setViewportSize({ width: 880, height: 600 });
    await expect(page.locator(".task-work-stack")).toHaveAttribute("data-file-viewer-maximized", "true");
    await expect(panel.getByRole("button", { name: "Maximize", exact: true })).toHaveCount(0);
    await expect(panel.getByRole("button", { name: "Show Chat", exact: true })).toHaveCount(0);
    await expect(reader).toBeVisible();
    await page.screenshot({ path: path.join(shots, "project-desktop-minimum.png") });
    // Native windows enforce 880×600; verify the supported minimum, not a phone-sized native window.
    if (process.env.OPENAIDE_SMOKE_FRONTEND === "desktop") {
      // Desktop routes the Project page in memory, and its Close returns to the Task it was opened from.
      await page.getByRole("button", { name: "OpenAIDE actions", exact: true }).click();
      await page.getByRole("menuitem", { name: "Browse files", exact: true }).click();
      const projectPage = page.getByRole("region", { name: "Project files", exact: true });
      await expect(projectPage.getByRole("treeitem", { name: filename })).toBeVisible();
      await page.screenshot({ path: path.join(shots, "project-desktop-page.png") });
      await projectPage.getByRole("button", { name: "Close Project files", exact: true }).click();
      await expect(projectPage).toHaveCount(0);
      await expect(composer).toBeVisible();
      return;
    }

    // Phone: the list and the reader are separate screens under Changes and Files.
    await page.setViewportSize({ width: 390, height: 844 });
    await expect(reader).toBeVisible();
    await expect(panel.getByRole("complementary", { name: "Files", exact: true })).toBeHidden();
    await panel.locator(".project-files-back").click();
    await expect(panel.getByRole("complementary", { name: "Files", exact: true })).toBeVisible();
    await page.screenshot({ path: path.join(shots, "phone-file-list.png") });
    await changesView.click();
    await expect(panel.getByRole("complementary", { name: "Changed files" })).toBeVisible();
    await page.screenshot({ path: path.join(shots, "project-phone-list.png") });
    await panel.locator(".project-files-back").click();
    await expect(composer).toBeVisible();

    // From the Project, without a Task: the same viewer as a page, and a comment starts a Task.
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.getByRole("button", { name: "OpenAIDE actions", exact: true }).click();
    await page.getByRole("menuitem", { name: "Browse files", exact: true }).click();
    const viewer = page.getByRole("region", { name: "Project files", exact: true });
    await expect(viewer.getByRole("button", { name: "Files", exact: true })).toHaveAttribute("aria-pressed", "true");
    // The page is a route: reload keeps it, and Back returns to the Task it was opened from.
    // The address also names the computer, so reload stays on it (ADR-0082).
    await expect(page).toHaveURL(/\/new-task\?projectId=[^&]+&view=files&computer=local$/);
    await page.reload();
    await expect(viewer.getByRole("treeitem", { name: filename })).toBeVisible();
    await page.goBack();
    await expect(page).toHaveURL(/\/task\/task_/);
    await expect(viewer).toHaveCount(0);
    await page.goForward();
    await viewer.getByRole("treeitem", { name: filename }).click();
    const projectReader = viewer.getByRole("group", { name: "File Viewer" }).locator(".file-code-reader");
    // Comments collect on the page until they are asked about together in one new Task.
    await projectReader.locator(".file-viewer-line").nth(0).click();
    await viewer.getByRole("button", { name: "Quote only", exact: true }).click();
    await projectReader.locator(".file-viewer-line").nth(2).click();
    await viewer.getByRole("textbox", { name: "Comment" }).fill("Is this exported on purpose?");
    await viewer.getByRole("button", { name: "Add comment", exact: true }).click();
    const ask = viewer.getByRole("button", { name: /^Ask in a new Task/ });
    await expect(ask).toHaveText("Ask in a new Task 2");
    await page.screenshot({ path: path.join(shots, "project-viewer.png") });
    await ask.click();
    await expect(page).toHaveURL(/\/new-task\?projectId=[^&]+&computer=local$/);
    const draft = page.getByRole("textbox", { name: "Message" });
    await expect(draft).toContainText(`${filename}:1`);
    await expect(draft).toContainText(`${filename}:3`);
    await expect(draft).toContainText("Is this exported on purpose?");
    await expect(viewer).toHaveCount(0);

    // A phone reaches the same page from the Project's menu in the navigation drawer.
    await page.setViewportSize({ width: 390, height: 844 });
    await page.getByRole("button", { name: "Open task navigation", exact: true }).click();
    await page.getByRole("button", { name: "OpenAIDE actions", exact: true }).click();
    await page.getByRole("menuitem", { name: "Browse files", exact: true }).click();
    await expect(viewer.getByRole("treeitem", { name: filename })).toBeVisible();
    await expect(page.locator(".mobile-workbench-bar")).toBeHidden();
    await page.screenshot({ path: path.join(shots, "project-phone-page.png") });
    await viewer.locator(".project-files-back").click();
    await expect(viewer).toHaveCount(0);
    await expect(page).not.toHaveURL(/view=files/);
    await expect(page.locator(".mobile-workbench-bar")).toBeVisible();
  } finally { await rm(filename, { force: true }); }
});

async function photoFixture(page) {
  const dataUrl = await page.evaluate(() => {
    const canvas = document.createElement("canvas");
    canvas.width = 3072;
    canvas.height = 4096;
    const context = canvas.getContext("2d");
    const gradient = context.createLinearGradient(0, 0, 3072, 4096);
    gradient.addColorStop(0, "#246a8e");
    gradient.addColorStop(1, "#c5df9c");
    context.fillStyle = gradient;
    context.fillRect(0, 0, 3072, 4096);
    context.fillStyle = "#eed786";
    context.fillRect(768, 1024, 1536, 2048);
    return canvas.toDataURL("image/jpeg", 0.95);
  });
  // Trailing bytes leave a valid JPEG while reproducing the former 5 MiB source rejection.
  return Buffer.concat([Buffer.from(dataUrl.split(",")[1], "base64"), Buffer.alloc(6 * 1024 * 1024)]);
}

/** A minimal text-only PDF, one line per page, with a correct cross-reference table. */
// A page holding a red JPEG 2000 image and text in a predefined CJK CMap, which pdf.js
// decodes only with the decoder and CMap data bundled into the sandbox.
const BUNDLED_DATA_PDF = Buffer.from([
  "JVBERi0xLjUKMSAwIG9iago8PCAvVHlwZSAvQ2F0YWxvZyAvUGFnZXMgMiAwIFIgPj4KZW5kb2JqCjIgMCBvYmoKPDwgL1R5",
  "cGUgL1BhZ2VzIC9LaWRzIFszIDAgUl0gL0NvdW50IDEgPj4KZW5kb2JqCjMgMCBvYmoKPDwgL1R5cGUgL1BhZ2UgL1BhcmVu",
  "dCAyIDAgUiAvTWVkaWFCb3ggWzAgMCA2MTIgNzkyXSAvQ29udGVudHMgNCAwIFIgL1Jlc291cmNlcyA8PCAvWE9iamVjdCA8",
  "PCAvSW0wIDUgMCBSID4+IC9Gb250IDw8IC9GMSA2IDAgUiA+PiA+PiA+PgplbmRvYmoKNCAwIG9iago8PCAvTGVuZ3RoIDc1",
  "ID4+CnN0cmVhbQpxIDIwMCAwIDAgMjAwIDEwMCA1MDAgY20gL0ltMCBEbyBRIEJUIC9GMSAzNiBUZiAxMDAgNDAwIFRkIDw0",
  "RTJENjU4Nz4gVGogRVQKZW5kc3RyZWFtCmVuZG9iago1IDAgb2JqCjw8IC9UeXBlIC9YT2JqZWN0IC9TdWJ0eXBlIC9JbWFn",
  "ZSAvV2lkdGggMzIgL0hlaWdodCAzMiAvRmlsdGVyIC9KUFhEZWNvZGUgL0xlbmd0aCAyNTYgPj4Kc3RyZWFtCgAAAAxqUCAg",
  "DQqHCgAAABRmdHlwanAyIAAAAABqcDIgAAAALWpwMmgAAAAWaWhkcgAAACAAAAAgAAMHBwAAAAAAD2NvbHIBAAAAAAAQAAAA",
  "s2pwMmP/T/9RAC8AAAAAACAAAAAgAAAAAAAAAAAAAAAgAAAAIAAAAAAAAAAAAAMHAQEHAQEHAQH/UgAMAAAAAQAFBAQAAf9c",
  "ABNAQEhIUEhIUEhIUEhIUEhIUP9kACUAAUNyZWF0ZWQgYnkgT3BlbkpQRUcgdmVyc2lvbiAyLjUuM/+QAAoAAAAAACwAAf+T",
  "z7QIAzPPtAgIH8+0CAgfgICAgICAgICAgICAgICA/9kKZW5kc3RyZWFtCmVuZG9iago2IDAgb2JqCjw8IC9UeXBlIC9Gb250",
  "IC9TdWJ0eXBlIC9UeXBlMCAvQmFzZUZvbnQgL1NUU29uZy1MaWdodCAvRW5jb2RpbmcgL1VuaUdCLVVDUzItSCAvRGVzY2Vu",
  "ZGFudEZvbnRzIFs3IDAgUl0gPj4KZW5kb2JqCjcgMCBvYmoKPDwgL1R5cGUgL0ZvbnQgL1N1YnR5cGUgL0NJREZvbnRUeXBl",
  "MCAvQmFzZUZvbnQgL1NUU29uZy1MaWdodCAvQ0lEU3lzdGVtSW5mbyA8PCAvUmVnaXN0cnkgKEFkb2JlKSAvT3JkZXJpbmcg",
  "KEdCMSkgL1N1cHBsZW1lbnQgMiA+PiA+PgplbmRvYmoKeHJlZgowIDgKMDAwMDAwMDAwMCA2NTUzNSBmIAowMDAwMDAwMDA5",
  "IDAwMDAwIG4gCjAwMDAwMDAwNTggMDAwMDAgbiAKMDAwMDAwMDExNSAwMDAwMCBuIAowMDAwMDAwMjY3IDAwMDAwIG4gCjAw",
  "MDAwMDAzOTIgMDAwMDAgbiAKMDAwMDAwMDc3MCAwMDAwMCBuIAowMDAwMDAwODkyIDAwMDAwIG4gCnRyYWlsZXIKPDwgL1Np",
  "emUgOCAvUm9vdCAxIDAgUiA+PgpzdGFydHhyZWYKMTA0MQolJUVPRgo=",
].join(""), "base64");

function pdfFixture(pageTexts) {
  const kids = pageTexts.map((_, index) => `${4 + index * 2} 0 R`).join(" ");
  const objects = [
    "<< /Type /Catalog /Pages 2 0 R >>",
    `<< /Type /Pages /Kids [${kids}] /Count ${pageTexts.length} >>`,
    "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",
  ];
  for (const [index, text] of pageTexts.entries()) {
    const stream = `BT /F1 24 Tf 72 720 Td (${text}) Tj ET`;
    objects.push(
      `<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 3 0 R >> >> /Contents ${5 + index * 2} 0 R >>`,
      `<< /Length ${stream.length} >>\nstream\n${stream}\nendstream`,
    );
  }
  let body = "%PDF-1.4\n";
  const offsets = objects.map((object, index) => {
    const offset = body.length;
    body += `${index + 1} 0 obj\n${object}\nendobj\n`;
    return offset;
  });
  const xref = body.length;
  body += `xref\n0 ${objects.length + 1}\n0000000000 65535 f \n`;
  body += offsets.map((offset) => `${String(offset).padStart(10, "0")} 00000 n \n`).join("");
  body += `trailer\n<< /Size ${objects.length + 1} /Root 1 0 R >>\nstartxref\n${xref}\n%%EOF\n`;
  return Buffer.from(body, "latin1");
}
