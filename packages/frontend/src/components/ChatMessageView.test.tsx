import { renderToStaticMarkup } from "react-dom/server";
import { isValidElement, type ReactElement, type ReactNode } from "react";
import { act, create, type ReactTestInstance } from "react-test-renderer";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { ActivityToolDetails, AgentMessagePart, Attachment, ChatMessage, PermissionOption } from "@openaide/app-shell-contracts";

describe("ChatRow", () => {
  beforeEach(() => {
    (globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
    vi.resetModules();
    vi.stubGlobal("window", { acquireVsCodeApi: undefined, addEventListener: vi.fn(), removeEventListener: vi.fn() });
  });

  afterEach(() => {
    vi.useRealTimers();
    vi.unstubAllGlobals();
  });

  it("opens a Markdown screenshot in the shared image preview and closes it", async () => {
    const { ChatRow } = await import("./ChatMessageView");
    let tree!: ReturnType<typeof create>;
    await act(async () => {
      tree = create(<ChatRow
        message={agentMessage("image", "![Gesture navigation](https://images.test/gesture.png)")}
        onPermissionRespond={vi.fn()}
        taskId="task_1"
      />);
    });
    const preview = tree.root.findByProps({ "aria-label": "Open image preview for Gesture navigation" });
    await act(async () => preview.props.onClick({ preventDefault: vi.fn(), stopPropagation: vi.fn() }));
    expect(tree.root.findByProps({ role: "dialog" }).props["aria-label"]).toBe("Gesture navigation preview");
    await act(async () => tree.root.findByProps({ "aria-label": "Close image preview" }).props.onClick());
    expect(tree.root.findAllByProps({ role: "dialog" })).toHaveLength(0);
    await act(async () => tree.unmount());
  });

  it("renders a copy action under user and agent messages", async () => {
    const { ChatRow } = await import("./ChatMessageView");
    const userHtml = renderToStaticMarkup(
      <ChatRow message={userMessage("u1", "copy me")} onPermissionRespond={vi.fn()} taskId="task_1" />,
    );
    const agentHtml = renderToStaticMarkup(
      <ChatRow message={agentMessage("a1", "copy agent")} onPermissionRespond={vi.fn()} taskId="task_1" />,
    );

    expect(userHtml).toContain('class="chat-message-actions end"');
    expect(userHtml).toContain('aria-label="Copy message"');
    expect(agentHtml).toContain('class="chat-agent-block"');
    expect(agentHtml).toContain('class="chat-message-actions start"');
    expect(agentHtml).toContain('aria-label="Copy message"');
  });

  it("marks User and Agent text bodies as Quote selection sources", async () => {
    const { ChatRow } = await import("./ChatMessageView");
    const userHtml = renderToStaticMarkup(
      <ChatRow message={userMessage("u1", "Quote this user text")} onPermissionRespond={vi.fn()} taskId="task_1" />,
    );
    const agentHtml = renderToStaticMarkup(
      <ChatRow message={agentMessage("a1", "Quote this Agent text")} onPermissionRespond={vi.fn()} taskId="task_1" />,
    );
    const thoughtHtml = renderToStaticMarkup(
      <ChatRow message={thoughtMessage("t1", "Do not quote thought text")} onPermissionRespond={vi.fn()} taskId="task_1" />,
    );

    expect(userHtml).toContain('data-quote-source="user"');
    expect(agentHtml).toContain('data-quote-source="agent"');
    expect(thoughtHtml).not.toContain("data-quote-source");
  });

  it("keeps command and file quick-info metadata in a sent user message", async () => {
    const { ChatRow } = await import("./ChatMessageView");
    const html = renderToStaticMarkup(
      <ChatRow
        commandCatalog={{
          agent_id: "codex",
          commands: [{ name: "$review", description: "Review the current changes." }],
          status: "ready",
        }}
        message={userMessage("u1", "/$review this @src/App.tsx")}
        onPermissionRespond={vi.fn()}
        taskId="task_1"
      />,
    );

    expect(html).toContain('data-reference-description="Review the current changes."');
    expect(html).toContain('data-reference-label="/$review"');
    expect(html).toContain('data-reference-description="TypeScript React · src"');
    expect(html).toContain('data-reference-label="App.tsx"');
    expect(html).not.toContain('title="/$review');
  });

  it("shows a caret only when live Frontend presentation requests it", async () => {
    const { ChatRow } = await import("./ChatMessageView");
    const streamingHtml = renderToStaticMarkup(
      <ChatRow
        message={agentMessage("a1", "The complete received chunk is visible now.")}
        onPermissionRespond={vi.fn()}
        showStreamingCaret
        taskId="task_1"
      />,
    );
    const completedHtml = renderToStaticMarkup(
      <ChatRow
        message={agentMessage("a1", "The complete received chunk is visible now.")}
        onPermissionRespond={vi.fn()}
        taskId="task_1"
      />,
    );

    expect(streamingHtml).toContain("The complete received chunk is visible now.");
    expect(streamingHtml).toContain('class="chat-streaming-caret"');
    expect(streamingHtml).toContain('aria-busy="true"');
    expect(completedHtml).not.toContain("chat-streaming-caret");
    expect(completedHtml).not.toContain('aria-busy="true"');
  });

  it("renders appended live Agent text on the update that receives it", async () => {
    const { ChatRow } = await import("./ChatMessageView");
    const props = { onPermissionRespond: vi.fn(), taskId: "task_1" };
    let tree: ReturnType<typeof create>;
    act(() => {
      tree = create(<ChatRow {...props} message={agentMessage("a1", "Agent")} showStreamingCaret />);
    });
    act(() => {
      tree!.update(
        <ChatRow
          {...props}
          message={agentMessage("a1", "Agent text arrives as one larger network chunk.")}
          showStreamingCaret
        />,
      );
    });

    const rendered = JSON.stringify(tree!.toJSON());
    expect(rendered).toContain("Agent text arrives as one larger network chunk.");
    expect(rendered).toContain("Copy message");
    expect(rendered).toContain("chat-streaming-caret");
  });

  it("renders thought messages as their own collapsed row", async () => {
    const { ChatRow } = await import("./ChatMessageView");
    const html = renderToStaticMarkup(
      <ChatRow message={thoughtMessage("t1", "Check current files first.")} onPermissionRespond={vi.fn()} taskId="task_1" />,
    );

    expect(html).toContain("chat-thought-block");
    expect(html).toContain("<span>Thinking</span>");
    expect(html).toContain("Check current files first.");
    // It opens like the Thought rows of a step list: a button over a body that slides open, not a <details>.
    expect(html).not.toContain("<details");
    expect(html).toContain('aria-expanded="false"');
    expect(html).toContain('class="activity-disclosure-body "');
  });

  it("enables Mermaid presentation only for ordinary Agent messages", async () => {
    const { ChatRow } = await import("./ChatMessageView");
    const source = "```mermaid\nflowchart LR\n  A --> B\n```";
    const agentHtml = renderToStaticMarkup(
      <ChatRow message={agentMessage("a1", source)} onPermissionRespond={vi.fn()} taskId="task_1" />,
    );
    const thoughtHtml = renderToStaticMarkup(
      <ChatRow message={thoughtMessage("t1", source)} onPermissionRespond={vi.fn()} taskId="task_1" />,
    );

    expect(agentHtml).toContain('class="agent-mermaid"');
    expect(thoughtHtml).not.toContain('class="agent-mermaid"');
    expect(thoughtHtml).toContain('class="language-mermaid"');
  });

  it("keeps every Mermaid part as source until the whole Agent message completes", async () => {
    const { ChatRow } = await import("./ChatMessageView");
    const source = "```mermaid\nflowchart LR\n  A --> B\n```";
    const message = agentMessage("a1", source);
    if (message.message.kind !== "agent_message") throw new Error("Agent fixture is invalid.");
    message.message.parts.push({ kind: "text", text: "Still streaming." });

    const streamingHtml = renderToStaticMarkup(
      <ChatRow message={message} onPermissionRespond={vi.fn()} showStreamingCaret taskId="task_1" />,
    );
    const activeTurnHtml = renderToStaticMarkup(
      <ChatRow message={message} onPermissionRespond={vi.fn()} presentLiveText taskId="task_1" />,
    );
    const completedHtml = renderToStaticMarkup(
      <ChatRow message={message} onPermissionRespond={vi.fn()} taskId="task_1" />,
    );

    expect(streamingHtml).not.toContain('class="agent-mermaid"');
    expect(streamingHtml).toContain('class="language-mermaid"');
    expect(activeTurnHtml).not.toContain('class="agent-mermaid"');
    expect(activeTurnHtml).toContain('class="language-mermaid"');
    expect(completedHtml).toContain('class="agent-mermaid"');
  });

  it("offers the Mermaid preview when the last text update also closes the turn", async () => {
    const { ChatRow } = await import("./ChatMessageView");
    const message = agentMessage("final", "```mermaid\nflowchart LR\n  A --> B\n```");
    if (message.message.kind !== "agent_message") throw new Error("Agent fixture is invalid.");
    message.message.closed_turn = { started_at: "2026-01-01T00:00:00Z", ended_at: "2026-01-01T00:00:01Z" };
    const render = (streaming: boolean) => renderToStaticMarkup(
      <ChatRow message={message} onPermissionRespond={vi.fn()} presentLiveText showStreamingCaret={streaming} taskId="task_1" />,
    );

    expect(render(true)).toContain("Copy code");
    expect(render(false)).toContain("Copy source");
  });

  it("keeps a running activity group collapsed even when its source requests expansion", async () => {
    const { ChatRow } = await import("./ChatMessageView");
    const html = renderToStaticMarkup(
      <ChatRow
        message={{
          cursor: "cursor_activity",
          identity: "activity_running",
          message_type: "activity",
          message_id: "activity_running",
          message: {
            kind: "activity",
            id: "activity_running",
            title: "Commands",
            status: "running",
            created_at: "2026-05-23T00:00:00Z",
            collapsed: false,
            steps: [{ kind: "tool", name: "execute", status: "running", input_summary: "npm test" }],
          },
        }}
        onPermissionRespond={vi.fn()}
        taskId="task_1"
      />,
    );

    expect(html).toContain('class="activity-group running"');
    expect(html).toContain('class="activity-group running"><button aria-expanded="false"');
  });

  it("renders recoverable interruptions as compact recovery status rows", async () => {
    const { ChatRow } = await import("./ChatMessageView");
    const html = renderToStaticMarkup(
      <ChatRow
        message={interruptionMessage("i1", "Task was stopped because OpenAIDE restarted.", true)}
        onPermissionRespond={vi.fn()}
        taskId="task_1"
      />,
    );

    expect(html).toContain('class="recovery-banner"');
    expect(html).toContain('role="status"');
    expect(html).toContain("Task was stopped because OpenAIDE restarted.");
    expect(html).not.toContain('class="chat-system"');
  });

  it("keeps non-recoverable interruptions as plain system text", async () => {
    const { ChatRow } = await import("./ChatMessageView");
    const html = renderToStaticMarkup(
      <ChatRow message={interruptionMessage("i1", "Task failed.", false)} onPermissionRespond={vi.fn()} taskId="task_1" />,
    );

    expect(html).toContain('class="chat-system"');
    expect(html).not.toContain('class="recovery-banner"');
  });

  it("shows a short Thought run inline without a reasoning control", async () => {
    const { ChatRow } = await import("./ChatMessageView");
    const html = renderToStaticMarkup(
      <ChatRow
        message={{
          ...toolActivity("read", "Read notes.md", emptyToolDetails()),
          message: {
            kind: "activity",
            id: "activity_mixed",
            title: "Tool activity",
            status: "completed",
            created_at: "2026-05-23T00:00:00Z",
            collapsed: false,
            steps: [
              { kind: "thought", text: "Check current files first." },
              { kind: "tool", name: "read", status: "completed", input_summary: "notes.md" },
            ],
          },
        }}
        onPermissionRespond={vi.fn()}
        taskId="task_1"
      />,
    );

    expect(html).toContain("Read files once, thought");
    expect(html).not.toContain('class="activity-reasoning-toggle"');
    expect(html).toContain("activity-thought-block");
    expect(html).toContain("Check current files first.");
  });

  it("does not invent details for summary-only tool rows", async () => {
    const { ChatRow } = await import("./ChatMessageView");
    const html = renderToStaticMarkup(
      <ChatRow
        message={{
          cursor: "cursor_activity",
          identity: "activity_summary_only",
          message_type: "activity",
          message_id: "activity_summary_only",
          message: {
            kind: "activity",
            id: "activity_summary_only",
            title: "Tool activity",
            status: "completed",
            created_at: "2026-05-23T00:00:00Z",
            collapsed: false,
            steps: [{ kind: "tool", name: "other", status: "completed", input_summary: "Read file '/workspace/a.ts'" }],
          },
        }}
        onPermissionRespond={vi.fn()}
        taskId="task_1"
      />,
    );

    expect(html).toContain("Read files once");
    expect(html).not.toContain("activity-tool-details");
  });

  it("does not invent details for legacy tool-like text rows", async () => {
    const { ChatRow } = await import("./ChatMessageView");
    const html = renderToStaticMarkup(
      <ChatRow
        message={{
          cursor: "cursor_activity",
          identity: "activity_text_tools",
          message_type: "activity",
          message_id: "activity_text_tools",
          message: {
            kind: "activity",
            id: "activity_text_tools",
            title: "Tool activity",
            status: "completed",
            created_at: "2026-05-23T00:00:00Z",
            collapsed: false,
            steps: [{ kind: "text", text: "Read file '/workspace/a.ts'" }],
          },
        }}
        onPermissionRespond={vi.fn()}
        taskId="task_1"
      />,
    );

    expect(html).toContain("Read files once");
    expect(html).not.toContain("activity-tool-details");

    const editHtml = renderToStaticMarkup(
      <ChatRow
        message={{
          cursor: "cursor_activity",
          identity: "activity_text_edit",
          message_type: "activity",
          message_id: "activity_text_edit",
          message: {
            kind: "activity",
            id: "activity_text_edit",
            title: "Editing files",
            status: "completed",
            created_at: "2026-05-23T00:00:00Z",
            collapsed: false,
            steps: [{ kind: "text", text: "Editing files" }],
          },
        }}
        onPermissionRespond={vi.fn()}
        taskId="task_1"
      />,
    );

    expect(editHtml).toContain("Updated files once");
    expect(editHtml).toContain("Editing files");
    expect(editHtml).not.toContain("activity-tool-details");
  });

  it("renders command rows as expandable activity details", async () => {
    const { ChatRow } = await import("./ChatMessageView");
    const html = renderToStaticMarkup(
      <ChatRow
        message={{
          cursor: "cursor_activity",
          identity: "activity_command",
          message_type: "activity",
          message_id: "activity_command",
          message: {
            kind: "activity",
            id: "activity_command",
            title: "Commands",
            status: "completed",
            created_at: "2026-05-23T00:00:00Z",
            collapsed: false,
            steps: [{ kind: "command", command_label: "npm test", status: "completed", exit_code: 0, output_preview: "passed" }],
          },
        }}
        onPermissionRespond={vi.fn()}
        taskId="task_1"
      />,
    );

    expect(html).toContain("Ran command");
    expect(html).toContain('aria-expanded="false"');
    expect(html).toContain("activity-disclosure-body");
    expect(html).toContain('aria-hidden="true"');
    expect(html).toContain('inert=""');
    expect(html).toContain(
      '<span class="activity-step-action">Ran</span><code class="activity-step-command">npm test</code>',
    );
    expect(html).toContain("passed");
  });

  it("renders legacy command-shaped rows as expandable activity details", async () => {
    const { ChatRow } = await import("./ChatMessageView");
    const html = renderToStaticMarkup(
      <ChatRow
        message={{
          cursor: "cursor_activity",
          identity: "activity_legacy_command",
          message_type: "activity",
          message_id: "activity_legacy_command",
          message: {
            kind: "activity",
            id: "activity_legacy_command",
            title: "Commands",
            status: "completed",
            created_at: "2026-05-23T00:00:00Z",
            collapsed: false,
            steps: [{ kind: "text", text: "git status --short openaide-rs/app-server-protocol/src/snapshot/chat.rs" }],
          },
        }}
        onPermissionRespond={vi.fn()}
        taskId="task_1"
      />,
    );

    expect(html).toContain("Ran command");
    expect(html).toContain('aria-expanded="false"');
    expect(html).toContain("activity-disclosure-body");
    expect(html).toContain("activity-tool-details");
    expect(html).toContain("git status --short openaide-rs/app-server-protocol/src/snapshot/chat.rs");

    const toolHtml = renderToStaticMarkup(
      <ChatRow
        message={{
          cursor: "cursor_activity",
          identity: "activity_legacy_command_tool",
          message_type: "activity",
          message_id: "activity_legacy_command_tool",
          message: {
            kind: "activity",
            id: "activity_legacy_command_tool",
            title: "Tool activity",
            status: "completed",
            created_at: "2026-05-23T00:00:00Z",
            collapsed: false,
            steps: [{ kind: "tool", name: "other", status: "completed", input_summary: "git status --short" }],
          },
        }}
        onPermissionRespond={vi.fn()}
        taskId="task_1"
      />,
    );

    expect(toolHtml).toContain("Ran command");
    expect(toolHtml).toContain('aria-expanded="false"');
    expect(toolHtml).toContain("activity-disclosure-body");
    expect(toolHtml).toContain("activity-tool-details");
    expect(toolHtml).toContain("git status --short");
  });

  it("renders mixed user attachments as equal type-aware tiles before user text", async () => {
    const { ChatRow } = await import("./ChatMessageView");
    const html = renderToStaticMarkup(
      <ChatRow
        message={userMessage("u1", "Inspect this", [
          { kind: "file", label: "diagram.png", payload: { data: "aW1hZ2U=", mimeType: "image/png" } },
          { kind: "file", label: "notes.md" },
          { kind: "file", label: "release.zip" },
        ])}
        onPermissionRespond={vi.fn()}
        taskId="task_1"
      />,
    );

    expect(html).toContain('aria-label="Open diagram.png"');
    expect(html).toContain('class="chat-attachment-list" data-layout="many"');
    expect(html).toContain('class="chat-image-preview"');
    expect(html).not.toContain('class="context-token-label">diagram.png</span>');
    expect(html).toContain('src="data:image/png;base64,aW1hZ2U="');
    expect(html).toContain('class="file-kind-icon chat-file-kind-icon" data-file-kind="markdown"');
    expect(html).toContain('class="file-kind-icon chat-file-kind-icon" data-file-kind="archive"');
    expect(html).toContain('class="chat-attachment-label">notes.md</span>');
    expect(html).toContain('class="chat-attachment-chip" title="notes.md"');
    expect(html).toContain("notes.md");
    expect(html.indexOf("chat-attachment-list")).toBeLessThan(html.indexOf("Inspect this"));
  });

  it("renders typed Agent images, resources, and unsupported content explicitly", async () => {
    const { ChatRow } = await import("./ChatMessageView");
    const { ChatImageProvider } = await import("./StoredChatImage");
    const { chatImageCacheKey, createChatImageCache } = await import("../state/chatImageCache");
    const cache = createChatImageCache();
    await cache.load("task_1", chatImageCacheKey("image-1", "preview"), async () => ({ data: "aW1hZ2U=" }));
    const imageHtml = renderToStaticMarkup(
      <ChatImageProvider cache={cache} taskId="task_1">
        <ChatRow
          message={agentContentMessage("image", {
            kind: "image",
            media_type: "image/png",
            image_id: "image-1",
            size_bytes: 5,
            uri: "memory://diagram.png",
          })}
          onPermissionRespond={vi.fn()}
          taskId="task_1"
        />
      </ChatImageProvider>,
    );
    const resourceHtml = renderToStaticMarkup(
      <ChatRow
        message={agentContentMessage("resource", {
          kind: "resource",
          uri: "memory://notes.txt",
          media_type: "text/plain",
          text: "Embedded notes",
        })}
        onPermissionRespond={vi.fn()}
        taskId="task_1"
      />,
    );
    const unsupportedHtml = renderToStaticMarkup(
      <ChatRow
        message={agentContentMessage("audio", {
          kind: "unsupported",
          content_type: "audio",
          media_type: "audio/wav",
        })}
        onPermissionRespond={vi.fn()}
        taskId="task_1"
      />,
    );

    expect(imageHtml).toContain('aria-label="Open diagram.png"');
    expect(imageHtml).toContain('src="data:image/png;base64,aW1hZ2U="');
    expect(resourceHtml).toContain("notes.txt");
    expect(resourceHtml).toContain("Embedded notes");
    expect(unsupportedHtml).toContain("Audio output is not previewable yet.");
    expect(unsupportedHtml).toContain("audio/wav");
  });

  it("renders every mixed Agent message part in its original order", async () => {
    const { ChatRow } = await import("./ChatMessageView");
    const html = renderToStaticMarkup(
      <ChatRow
        message={{
          cursor: "agent-mixed",
          identity: "agent-mixed",
          message_id: "agent-mixed",
          message_type: "agent_message",
          message: {
            kind: "agent_message",
            id: "agent-mixed",
            role: "agent",
            parts: [
              { kind: "text", text: "Before content" },
              { kind: "resource", uri: "memory://result.txt", text: "Resource content" },
              { kind: "text", text: "After content" },
              { kind: "unsupported", content_type: "audio", media_type: "audio/wav" },
            ],
            created_at: "2026-05-23T00:00:00Z",
          },
        }}
        onPermissionRespond={vi.fn()}
        taskId="task_1"
      />,
    );

    const orderedText = ["Before content", "result.txt", "After content", "Audio output"];
    const positions = orderedText.map((text) => html.indexOf(text));
    expect(positions.every((position) => position >= 0)).toBe(true);
    expect(positions).toEqual([...positions].sort((left, right) => left - right));
  });

  it("renders an attachment-only user message without empty text or copy controls", async () => {
    const { ChatRow } = await import("./ChatMessageView");
    const html = renderToStaticMarkup(
      <ChatRow
        message={userMessage("u1", "", [
          { kind: "file", label: "diagram.png", payload: { data: "aW1hZ2U=", mimeType: "image/png" } },
        ])}
        onPermissionRespond={vi.fn()}
        taskId="task_1"
      />,
    );

    expect(html).toContain('aria-label="Open diagram.png"');
    expect(html).not.toContain('class="chat-user"');
    expect(html).not.toContain('aria-label="Copy message"');
  });

  it("does not keep a second legacy Image renderer inside user message text", async () => {
    const { ChatRow } = await import("./ChatMessageView");
    const payload = "aW1hZ2U=".repeat(600);
    const html = renderToStaticMarkup(
      <ChatRow
        message={userMessage("u1", `what did you see here\n\n[@image](data:image/png;base64,${payload})`)}
        onPermissionRespond={vi.fn()}
        taskId="task_1"
      />,
    );

    expect(html).not.toContain('aria-label="Open @image"');
    expect(html).not.toContain('class="chat-user-image-link"');
    expect(html).not.toContain(`<img`);
    expect(html).toContain("@image");
  });

  it("derives chat image preview sources from safe attachment payloads", async () => {
    const { chatImagePreview } = await import("./AttachmentImagePreview");

    expect(chatImagePreview({ kind: "file", label: "diagram.png", payload: { data: "aW1hZ2U=", mimeType: "image/png" } })).toEqual({
      label: "diagram.png",
      url: "data:image/png;base64,aW1hZ2U=",
    });
    expect(chatImagePreview({ kind: "file", label: "diagram.png", payload: { previewUrl: "data:image/png;base64,aW1hZ2U=" } })).toEqual({
      label: "diagram.png",
      url: "data:image/png;base64,aW1hZ2U=",
    });
    expect(chatImagePreview({ kind: "file", label: "notes.md", payload: { data: "bm90ZXM=", mimeType: "text/plain" } })).toBeUndefined();
  });

  it("renders every same-named image attachment in its original order", async () => {
    const { ChatRow } = await import("./ChatMessageView");
    const html = renderToStaticMarkup(
      <ChatRow
        message={userMessage("u1", "Compare these", [
          { kind: "file", label: "image.png", payload: { previewUrl: "data:image/png;base64,Zmlyc3Q=" } },
          { kind: "file", label: "image.png", payload: { previewUrl: "data:image/png;base64,c2Vjb25k" } },
          { kind: "file", label: "image.png", payload: { previewUrl: "data:image/png;base64,dGhpcmQ=" } },
        ])}
        onPermissionRespond={vi.fn()}
        taskId="task_1"
      />,
    );

    expect(html.match(/aria-label="Open image\.png"/g)).toHaveLength(3);
    expect(html).toContain('class="chat-attachment-list" data-layout="many"');
    expect(html.indexOf("Zmlyc3Q=")).toBeLessThan(html.indexOf("c2Vjb25k"));
    expect(html.indexOf("c2Vjb25k")).toBeLessThan(html.indexOf("dGhpcmQ="));
  });

  it("renders typed read, edit, search, and execute tool details", async () => {
    const { ChatRow } = await import("./ChatMessageView");

    const readHtml = renderToStaticMarkup(
      <ChatRow
        message={toolActivity("read", "Read notes.md", {
          locations: [{ path: "/workspace/notes.md" }],
          content: [{ kind: "text", text: "alpha\nbeta" }],
          input: input({ command: ["tail", "-n", "2", "notes.md"] }),
          output: undefined,
        })}
        onPermissionRespond={vi.fn()}
        taskId="task_1"
      />,
    );
    const editHtml = renderToStaticMarkup(
      <ChatRow
        message={toolActivity("edit", "Create notes.md", {
          locations: [],
          content: [{ kind: "diff", path: "/workspace/notes.md", new_text: "# Project Notes\n\n- [x] Define scope" }],
          input: input(),
          output: { success: true, fields: [] },
        })}
        onPermissionRespond={vi.fn()}
        taskId="task_1"
      />,
    );
    const searchHtml = renderToStaticMarkup(
      <ChatRow
        message={toolActivity("search", 'Find "beta"', {
          locations: [],
          content: [],
          input: input({ command: ["rg", "-n", "beta", "."], query: "beta", cwd: "/workspace" }),
          output: { stdout: "notes.md:2:beta: second checkpoint", fields: [] },
        })}
        onPermissionRespond={vi.fn()}
        taskId="task_1"
      />,
    );
    const executeHtml = renderToStaticMarkup(
      <ChatRow
        message={toolActivity("execute", "pwd", {
          locations: [],
          content: [],
          input: input({ command: ["/usr/bin/zsh", "-lc", "pwd"] }),
          output: { stdout: "/workspace", exit_code: 0, success: true, fields: [] },
        })}
        onPermissionRespond={vi.fn()}
        taskId="task_1"
      />,
    );

    expect(readHtml).toContain("activity-tool-read-detail");
    expect(readHtml).toContain("read-tool-line-number");
    expect(readHtml).toContain("read-tool-command");
    expect(editHtml).toContain("activity-tool-edit-detail");
    expect(editHtml).toContain("@@ -0,0 +1,3 @@");
    expect(editHtml).toContain("edit-tool-old-line-number");
    expect(editHtml).toContain("edit-tool-new-line-number");
    expect(editHtml).not.toContain("@@ (new file) @@");
    // A successful edit shows its diff and no closing sentence; the row already says what was edited.
    expect(editHtml).not.toContain("Created workspace/notes.md");
    expect(searchHtml).toContain("activity-tool-search-detail matched");
    expect(searchHtml).toContain("<mark>beta</mark>");
    expect(executeHtml).toContain("activity-tool-execute-detail completed");
    expect(executeHtml).toContain(
      '<span class="activity-step-action">Ran</span><code class="activity-step-command">pwd</code>',
    );
    // A command that went well ends with its output: no "Completed" line and no exit code.
    expect(executeHtml).not.toContain("Completed");
    expect(executeHtml).not.toContain("exit 0");
    expect(executeHtml).not.toContain("/usr/bin/zsh -lc");
  });

  it("renders unloaded execute tool artifacts as command activity", async () => {
    const { ChatRow } = await import("./ChatMessageView");
    const html = renderToStaticMarkup(
      <ChatRow
        message={{
          cursor: "cursor_execute_artifact",
          identity: "activity_execute_artifact",
          message_type: "activity",
          message_id: "activity_execute_artifact",
          message: {
            kind: "activity",
            id: "activity_execute_artifact",
            title: "printf 'openaide-permission-test-allow-once\\n'",
            status: "completed",
            created_at: "2026-05-23T00:00:00Z",
            collapsed: false,
            steps: [
              {
                kind: "tool",
                name: "execute",
                status: "completed",
                input_summary: "zsh -lc \"printf 'openaide-permission-test-allow-once\\\\n'\"",
                output_preview: "Terminal output",
                detail_artifact_id: "artifact_1",
              },
            ],
          },
        }}
        onPermissionRespond={vi.fn()}
        taskId="task_1"
      />,
    );

    expect(html).toContain("Ran command");
    expect(html).not.toContain("Called a tool once");
    expect(html).toContain('class="activity-step tool-execute completed"');
    expect(html).toContain("lucide-terminal activity-kind-icon");
    expect(html).toContain("activity-tool-execute-detail completed");
    expect(html).toContain("execute-command-chip");
    expect(html).toContain("printf &#x27;openaide-permission-test-allow-once");
    expect(html).not.toContain("Terminal output");
  });

  it("changes execute title and icon from presentation while retaining execute details", async () => {
    const { ActivityStepRow } = await import("./ChatActivityView");
    const command = "sed -n '1,260p' /home/user/.agents/skills/tdd/SKILL.md";
    const html = renderToStaticMarkup(
      ActivityStepRow({
        step: {
          kind: "tool",
          name: "execute",
          status: "completed",
          presentation: {
            actions: [{ kind: "skill", subjects: ["tdd"] }],
          },
          input_summary: command,
          details: {
            locations: [],
            content: [],
            input: input({ command: [command] }),
            output: { stdout: "skill instructions", exit_code: 0, success: true, fields: [] },
          },
        },
        taskId: "task_1",
      }),
    );

    expect(html).toContain("lucide-book-open activity-kind-icon");
    expect(html).toContain("tool-execute tool-presentation-skill completed");
    expect(html).toContain("Activated tdd skill");
    expect(html).toContain("activity-tool-execute-detail completed");
    expect(html).toContain("sed -n");
    expect(html).toContain("skill instructions");
    expect(html).not.toContain("activity-tool-skill-detail");
  });

  it("renders execute permission requests with approval controls", async () => {
    const { ChatRow } = await import("./ChatMessageView");
    const html = renderToStaticMarkup(
      <ChatRow
        message={permissionMessage("p1", "mkdir .openaide-acp-tool-fixture/archive", [
          { id: "approved", label: "Yes, proceed", kind: "allow_once" },
          { id: "approved-execpolicy-amendment", label: "Yes, and don't ask again for commands that start with `mkdir`", kind: "allow_always" },
          { id: "abort", label: "No, and tell Codex what to do differently", kind: "reject_once" },
          { id: "always-abort", label: "Always reject", kind: "reject_always" },
        ])}
        onPermissionRespond={vi.fn()}
        taskId="task_1"
      />,
    );

    expect(html).toContain("Approval required");
    expect(html).toContain("Choose how the Agent may continue");
    expect(html).toContain("mkdir .openaide-acp-tool-fixture/archive");
    expect(html).toContain("permission-body");
    expect(html).toContain("lucide-check");
    expect(html).toContain("lucide-check-check");
    expect(html).toContain("lucide-x");
    expect(html).toContain("lucide-shield-x");
    expect(html).toContain("<code>mkdir</code>");
  });

  it("renders resolved denied permissions as answered history blocks even without a selected option", async () => {
    const { ChatRow } = await import("./ChatMessageView");
    const message = permissionMessage("p1", "npm exec --workspace openaide-frontend", [
      { id: "allow_once", label: "Allow Once", kind: "allow_once" },
      { id: "reject_once", label: "Reject", kind: "reject_once" },
    ]);
    message.message = {
      ...message.message,
      state: "resolved",
      decision: "denied",
    } as Extract<ChatMessage["message"], { kind: "permission" }>;

    const html = renderToStaticMarkup(
      <ChatRow
        message={message}
        onPermissionRespond={vi.fn()}
        taskId="task_1"
      />,
    );

    expect(html).toContain("permission-card");
    expect(html).toContain("Denied");
    expect(html).not.toContain("permission-resolution");
    expect(html).not.toContain("Answer:");
    expect(html).not.toContain("Cancelled");
    expect(html).not.toContain("Approval required");
    expect(html).not.toContain("Allow Once");
  });

  it("renders cancelled permissions without calling them denied", async () => {
    const { ChatRow } = await import("./ChatMessageView");
    const message = permissionMessage("p1", "npm exec --workspace openaide-frontend", [
      { id: "allow_once", label: "Allow Once", kind: "allow_once" },
      { id: "reject_once", label: "Reject", kind: "reject_once" },
    ]);
    message.message = {
      ...message.message,
      state: "cancelled",
    } as Extract<ChatMessage["message"], { kind: "permission" }>;

    const html = renderToStaticMarkup(
      <ChatRow
        message={message}
        onPermissionRespond={vi.fn()}
        taskId="task_1"
      />,
    );

    expect(html).toContain("permission-card");
    expect(html).toContain("Permission request cancelled");
    expect(html).not.toContain("Denied");
    expect(html).not.toContain("Approval required");
    expect(html).not.toContain("Allow Once");
  });

  it("uses explicit permission lifecycle labels", async () => {
    const { ChatRow } = await import("./ChatMessageView");
    const base = permissionMessage("p1", "npm run web:target:restart", [
      { id: "allow_once", label: "Allow Once", kind: "allow_once" },
      { id: "allow_session", label: "Allow for Session", kind: "allow_always" },
      { id: "reject_once", label: "Reject", kind: "reject_once" },
    ]);
    const renderPermission = (
      overrides: Partial<Extract<ChatMessage["message"], { kind: "permission" }>>,
      response?: { responding: boolean; error?: string },
    ) =>
      renderToStaticMarkup(
        <ChatRow
          message={{ ...base, message: { ...base.message, ...overrides } as Extract<ChatMessage["message"], { kind: "permission" }> }}
          onPermissionRespond={vi.fn()}
          permissionResponse={response}
          taskId="task_1"
        />,
      );

    expect(renderPermission({})).toContain("Approval required");
    expect(renderPermission({}, { responding: true })).toContain("Sending response");
    expect(renderPermission({ state: "resolved", decision: "approved", selected_option: "allow_session" })).toContain(
      "Approved, Allow for Session",
    );
    expect(renderPermission({ state: "resolved", decision: "denied", selected_option: "reject_once" })).toContain(
      "Denied, Reject",
    );
    expect(renderPermission({ state: "cancelled" })).toContain("Permission request cancelled");
    expect(renderPermission({
      state: "cancelled",
      resolution_message: "Task stopped while approval was pending.",
    })).toContain("Task stopped while approval was pending.");
  });

  it("does not derive Tool context from Agent-provided option labels", async () => {
    const { ChatRow } = await import("./ChatMessageView");
    const html = renderToStaticMarkup(
      <ChatRow
        message={permissionMessage("p1", "Tool call", [
          { id: "allow_once", label: "Allow Once", kind: "allow_once" },
          { id: "allow_always", label: "Allow for Session", kind: "allow_always" },
          {
            id: "accept_execpolicy_amendment",
            label: "Allow Commands Starting With `node /tmp/openaide-pw/verify-tool-activity.mjs`",
            kind: "allow_always",
          },
          { id: "reject_once", label: "Reject", kind: "reject_once" },
        ])}
        onPermissionRespond={vi.fn()}
        taskId="task_1"
      />,
    );

    expect(html).toContain("Tool call");
    expect(html).toContain("<code>node /tmp/openaide-pw/verify-tool-activity.mjs</code>");
  });

  it("explains OpenCode external directory permission requests", async () => {
    const { ChatRow } = await import("./ChatMessageView");
    const html = renderToStaticMarkup(
      <ChatRow
        message={permissionMessage("p1", "external_directory", [
          { id: "allow_once", label: "Allow once", kind: "allow_once" },
          { id: "reject", label: "Reject", kind: "reject_once" },
        ], "other")}
        onPermissionRespond={vi.fn()}
        taskId="task_1"
      />,
    );

    expect(html).toContain("external_directory");
    expect(html).not.toContain("outside the current workspace");
  });

  it("subscribes to tool details only while the rendered disclosure is open", async () => {
    vi.useFakeTimers();
    const { ActivityStepRow } = await import("./ChatActivityView");

    const cleanup = vi.fn();
    const onSubscribeToolDetail = vi.fn(() => cleanup);
    const step = {
      kind: "tool" as const,
      name: "read",
      status: "running" as const,
      input_summary: "Read notes.md",
      detail_artifact_id: "artifact_1",
    };
    let tree!: ReturnType<typeof create>;
    act(() => {
      tree = create(<ActivityStepRow onSubscribeToolDetail={onSubscribeToolDetail} step={step} taskId="task_1" toolDetails={{}} />);
    });
    act(() => tree.root.findByProps({ className: "activity-disclosure-trigger" }).props.onClick());
    expect(onSubscribeToolDetail).toHaveBeenCalledOnce();
    expect(onSubscribeToolDetail).toHaveBeenCalledWith("artifact_1");
    act(() => {
      vi.advanceTimersByTime(250);
    });
    expect(onSubscribeToolDetail).toHaveBeenCalledOnce();

    act(() => tree.root.findByProps({ className: "activity-disclosure-trigger" }).props.onClick());
    expect(cleanup).toHaveBeenCalledOnce();
    act(() => tree.unmount());

    const loadedHtml = renderToStaticMarkup(
      ActivityStepRow({
        onSubscribeToolDetail,
        step: { ...step, name: "edit", input_summary: undefined },
        taskId: "task_1",
        toolDetails: {
          ["task_1\u0000artifact_1"]: {
            loading: false,
            details: {
              locations: [],
              content: [{ kind: "diff", path: "/workspace/src/notes.md", new_text: "updated" }],
              input: input(),
              output: { success: true, fields: [] },
            },
          },
        },
      }),
    );
    expect(loadedHtml).toContain("Edit notes.md");
  });

  it("renders the ACP subagent title and exact identity details", async () => {
    const { ActivityStepRow } = await import("./ChatActivityView");
    let tree!: ReturnType<typeof create>;
    act(() => {
      tree = create(
        <ActivityStepRow
          step={{
            kind: "subagent",
            name: "check_in",
            path: ["check_in"],
            status: "completed",
            events: [],
            tool_call_id: "call_start",
            title: "Start subagent check_in",
            thread_id: "019fa82f-1c51-7f93-9843-96b59a5ed9a8",
            raw_path: "/root/check_in",
            activity: "started",
          }}
          taskId="task_1"
        />,
      );
    });

    const trigger = tree.root.findByProps({ className: "activity-disclosure-trigger" });
    expect(trigger.props["aria-expanded"]).toBe(false);
    act(() => trigger.props.onClick());
    expect(tree.root.findByProps({ className: "subagent-tool-details" })).toBeDefined();
    const html = JSON.stringify(tree.toJSON());
    expect(html).toContain("Start subagent check_in");
    expect(html).toContain("/root/check_in");
    expect(html).toContain("019fa82f-1c51-7f93-9843-96b59a5ed9a8");
    expect(html).toContain("started");
  });

  it("uses the ACP view action with a normalized image filename", async () => {
    const { ActivityStepRow } = await import("./ChatActivityView");
    const html = renderToStaticMarkup(
      <ActivityStepRow
        step={{
          kind: "tool",
          name: "read",
          status: "completed",
          presentation: {
            actions: [{ kind: "view", subjects: ["context-usage-live-animation.png"] }],
          },
          input_summary: "context-usage-live-animation.png",
          details: {
            locations: [],
            content: [],
            input: input({ path: "/tmp/context-usage-live-animation.png" }),
          },
        }}
        taskId="task_1"
      />,
    );

    expect(html).toContain('activity-step-semantic-action">View</span>');
    expect(html).toContain('activity-step-semantic-subject">context-usage-live-animation.png</span>');
    expect(html).not.toContain('activity-step-semantic-action">Read</span>');
    expect(html).not.toContain("name view_image");
  });

  it("loads an optional file image preview without replacing the Tool details loading state", async () => {
    const { ActivityStepRow } = await import("./ChatActivityView");
    let resolvePreview!: (preview: { label: string; mediaType: string; dataUrl: string }) => void;
    const previewResult = new Promise<{ label: string; mediaType: string; dataUrl: string }>((resolve) => {
      resolvePreview = resolve;
    });
    const onLoadToolImagePreview = vi.fn(() => previewResult);
    const step = {
      kind: "tool" as const,
      name: "read",
      status: "completed" as const,
      input_summary: "Read diagram.png",
      detail_artifact_id: "artifact_1",
    };
    let tree!: ReturnType<typeof create>;
    await act(async () => {
      tree = create(
        <ActivityStepRow
          onLoadToolImagePreview={onLoadToolImagePreview}
          step={step}
          taskId="task_1"
          toolDetails={{
            ["task_1\u0000artifact_1"]: {
              loading: false,
              details: {
                locations: [{ path: "/workspace/diagram.png" }],
                content: [],
              },
            },
          }}
        />,
      );
    });

    expect(onLoadToolImagePreview).not.toHaveBeenCalled();
    await act(async () => {
      tree.root.findByProps({ className: "activity-disclosure-trigger" }).props.onClick();
    });

    expect(onLoadToolImagePreview).toHaveBeenCalledOnce();
    expect(onLoadToolImagePreview).toHaveBeenCalledWith("artifact_1");
    expect(tree.root.findAllByProps({ role: "status" })).toHaveLength(0);
    expect(JSON.stringify(tree.toJSON())).not.toContain("Loading image preview");
    expect(JSON.stringify(tree.toJSON())).toContain("No output returned.");
    expect(JSON.stringify(tree.toJSON())).not.toContain("Open image preview");
    await act(async () => {
      resolvePreview({
        label: "diagram.png",
        mediaType: "image/png",
        dataUrl: "data:image/png;base64,aW1hZ2U=",
      });
    });
    expect(tree.root.findAllByProps({ role: "status" })).toHaveLength(0);
    expect(JSON.stringify(tree.toJSON())).not.toContain("No output returned.");
    const previewButton = tree.root.findByProps({ "aria-label": "Open image preview for diagram.png" });
    await act(async () => previewButton.props.onClick());
    expect(tree.root.findByProps({ "aria-label": "Close image preview" })).toBeDefined();
  });

  it("keeps search scope in the title beside a failed status", async () => {
    const { ActivityStepRow } = await import("./ChatActivityView");
    const html = renderToStaticMarkup(
      ActivityStepRow({
        step: {
          kind: "tool",
          name: "search",
          status: "error",
          input_summary: "Search for 'activity' in frontend",
        },
        taskId: "task_1",
      }),
    );

    expect(html).toContain('class="activity-step-semantic-action">Search</span>');
    expect(html).toContain('class="activity-step-semantic-subject">“activity”</span>');
    expect(html).toContain('class="activity-step-semantic-connector">in</span>');
    expect(html).toContain('class="activity-step-semantic-scope">frontend</span>');
    expect(html).not.toContain("activity-step-context");
    expect(html).toContain('class="activity-step-state">Failed</small>');
  });

  it("uses the same neutral subject treatment for multi-file reads", async () => {
    const { ActivityStepRow } = await import("./ChatActivityView");
    const html = renderToStaticMarkup(
      ActivityStepRow({
        step: {
          kind: "tool",
          name: "execute",
          status: "completed",
          presentation: {
            actions: [{
              kind: "read",
              subjects: ["acp_session_worker.rs", "prompt_start.rs"],
            }],
          },
          input_summary: "sed -n ...",
        },
        taskId: "task_1",
      }),
    );

    expect(html).toContain('class="activity-step-semantic-action">Read</span>');
    expect(html).toContain('class="activity-step-semantic-subject-list resource">');
    expect(html).toContain('class="activity-step-semantic-subject">acp_session_worker.rs</span>');
    expect(html).toContain('class="activity-step-semantic-connector"> and </span>');
    expect(html).toContain('class="activity-step-semantic-subject">prompt_start.rs</span>');
  });

  it("compacts mixed presentation while preserving full paths and subjects in its tooltip", async () => {
    const { ActivityStepRow } = await import("./ChatActivityView");
    const html = renderToStaticMarkup(
      ActivityStepRow({
        step: {
          kind: "tool",
          name: "execute",
          status: "completed",
          presentation: {
            actions: [
              {
                kind: "read",
                subjects: [
                  "agent-settings-catalog.css",
                  "mcp-settings.css",
                  "part-09.css",
                  "part-10.css",
                ],
              },
              {
                kind: "search",
                query: "semantic-title|activity-step-title|subjects",
                scopes: [
                  "packages/frontend/src/components",
                  "packages/frontend/src/styles/components",
                  ".",
                ],
                target: "contents",
              },
            ],
          },
          input_summary: "zsh -lc ...",
        },
        taskId: "task_1",
      }),
    );

    expect(html).toContain("lucide-file-search");
    expect(html).toContain(
      'class="activity-step-semantic-action-separator" aria-label="then">→</span>',
    );
    expect(html).toContain('class="activity-step-semantic-action">Search</span>');
    expect(html).toContain('class="activity-step-semantic-subject-list technical bounded">');
    expect(html).toContain('class="activity-step-semantic-subject">2 more</span>');
    expect(html).toContain('class="activity-step-semantic-scope">src/components');
    expect(html).toContain("styles/components");
    expect(html).toContain("workspace");
    expect(html).toContain(
      'title="Read agent-settings-catalog.css, mcp-settings.css, part-09.css, and part-10.css; '
      + 'Search “semantic-title|activity-step-title|subjects” in '
      + 'packages/frontend/src/components, packages/frontend/src/styles/components, and workspace"',
    );
  });

  it("preserves skill identity in a mixed skill read and search presentation", async () => {
    const { ActivityStepRow } = await import("./ChatActivityView");
    const html = renderToStaticMarkup(
      ActivityStepRow({
        step: {
          kind: "tool",
          name: "execute",
          status: "completed",
          presentation: {
            actions: [
              { kind: "skill", subjects: ["diagnosing-bugs"] },
              {
                kind: "search",
                query: "parse.*command|command.*parse|shell.*parser|ParsedCommand|parse_command",
                scopes: ["."],
                target: "contents",
              },
            ],
          },
          input_summary: "zsh -lc ...",
        },
        taskId: "task_1",
      }),
    );

    expect(html).toContain("lucide-file-search");
    expect(html).toContain('class="activity-step-semantic-action">Activated</span>');
    expect(html).toContain(
      'class="activity-step-semantic-subject-list identity">'
      + '<span class="activity-step-semantic-subject">diagnosing-bugs skill</span>',
    );
    expect(html).toContain(
      'class="activity-step-semantic-subject-list technical bounded">'
      + '<span class="activity-step-semantic-subject">'
      + '“parse.*command|command.*parse|shell.*parser|ParsedCommand|parse_command”</span>',
    );
    expect(html).toContain(
      'title="Activated diagnosing-bugs skill; '
      + 'Search “parse.*command|command.*parse|shell.*parser|ParsedCommand|parse_command” in workspace"',
    );
  });

  it("compacts repeated reads around a search without losing the ordered tooltip", async () => {
    const { ActivityStepRow } = await import("./ChatActivityView");
    const command = "/usr/bin/zsh -lc \"sed -n '180,230p' crates/core/src/agent/loop_/layer/layer.rs; rg -n \\\"struct AgentDecision|enum AgentDecision|force_continue|add_messages\\\" crates/core/src/agent/loop_ -g '*.rs' | head -100; sed -n '1,130p' crates/core/src/agent/loop_/layer/hooks/mod.rs; sed -n '760,900p' crates/core/src/agent/loop_/layer/layer.rs\"";
    const html = renderToStaticMarkup(
      ActivityStepRow({
        step: {
          kind: "tool",
          name: "execute",
          status: "completed",
          presentation: {
            actions: [
              { kind: "read", subjects: ["layer.rs"] },
              {
                kind: "search",
                query: "struct AgentDecision|enum AgentDecision|force_continue|add_messages",
                scopes: ["crates/core/src/agent/loop_"],
                target: "contents",
              },
              { kind: "read", subjects: ["mod.rs", "layer.rs"] },
            ],
          },
          details: {
            locations: [],
            content: [],
            input: input({ command: [command], cwd: "/workspace/project" }),
          },
          input_summary: command,
        },
        taskId: "task_1",
      }),
    );

    expect(html.match(/class="activity-step-semantic-action">Read<\/span>/g)).toHaveLength(1);
    expect(html).toContain(
      'class="activity-step-semantic-subject-list resource">'
      + '<span class="activity-step-semantic-subject">layer.rs</span>'
      + '<span class="activity-step-semantic-connector"> and </span>'
      + '<span class="activity-step-semantic-subject">mod.rs</span>',
    );
    expect(html).toContain(
      'title="Read layer.rs; '
      + 'Search “struct AgentDecision|enum AgentDecision|force_continue|add_messages” '
      + 'in crates/core/src/agent/loop_; Read mod.rs and layer.rs"',
    );
    expect(html).not.toContain('class="activity-step-context"');
    expect(html).not.toContain("/workspace/project");
  });

  it("renders a proven path pipeline as a file-name search with the Search icon", async () => {
    const { ActivityStepRow } = await import("./ChatActivityView");
    const html = renderToStaticMarkup(
      ActivityStepRow({
        step: {
          kind: "tool",
          name: "execute",
          status: "completed",
          presentation: {
            actions: [{
              kind: "search",
              query: "(test|command)",
              scopes: ["openaide-rs/app-server/src/agent/command_presentation"],
              target: "paths",
            }],
          },
          input_summary: "rg --files ... | rg '(test|command)'",
        },
        taskId: "task_1",
      }),
    );

    expect(html).toContain("lucide-search");
    expect(html).not.toContain("lucide-file-search");
    expect(html).toContain(
      'class="activity-step-semantic-subject-list technical">'
      + '<span class="activity-step-semantic-subject">“(test|command)”</span>',
    );
    expect(html).not.toContain("technical bounded");
    expect(html).toContain(
      'title="Search file names for “(test|command)” in '
      + 'openaide-rs/app-server/src/agent/command_presentation"',
    );
    expect(html).toContain('class="activity-step-semantic-scope">command_presentation</span>');
  });

  it("renders web search as its own compact tool row", async () => {
    const { ActivityStepRow } = await import("./ChatActivityView");
    const row = ActivityStepRow({
      step: {
        kind: "tool",
        name: "web_search",
        status: "completed",
        input_summary: "Saint Petersburg weather tomorrow",
        details: {
          locations: [],
          content: [],
          input: {
            command: [],
            query: "Saint Petersburg weather tomorrow",
            queries: [
              "Saint Petersburg weather tomorrow",
              "Санкт-Петербург погода завтра",
            ],
            fields: [{ name: "type", value: { kind: "string", value: "webSearch" } }],
          },
        },
      },
      taskId: "task_1",
    });

    let tree!: ReturnType<typeof create>;
    await act(async () => { tree = create(row); });
    const disclosure = tree.root.findByType("button");
    expect(renderedText(disclosure)).toBe("Web search: Saint Petersburg weather tomorrow");
    expect(disclosure.props["aria-expanded"]).toBe(false);
    await act(async () => disclosure.props.onClick());
    expect(disclosure.props["aria-expanded"]).toBe(true);
    expect(tree.root.findAllByType("li").map(renderedText)).toEqual([
      "Saint Petersburg weather tomorrow",
      "Санкт-Петербург погода завтра",
    ]);
    expect(renderedText(tree.root)).not.toContain("No matches in .");
    await act(async () => tree.unmount());
  });

  it("reclassifies persisted generic searches when their web-search details load", async () => {
    const { ActivityStepRow } = await import("./ChatActivityView");
    const row = ActivityStepRow({
      step: {
        kind: "tool",
        name: "search",
        status: "completed",
        input_summary: "id exec-internal, type webSearch",
        details: {
          locations: [],
          content: [],
          input: {
            command: [],
            fields: [{ name: "type", value: { kind: "string", value: "webSearch" } }],
          },
        },
      },
      taskId: "task_1",
    });

    let tree!: ReturnType<typeof create>;
    await act(async () => { tree = create(row); });
    expect(renderedText(tree.root.findByType("button"))).toBe("Web search");
    expect(renderedText(tree.root)).not.toContain("exec-internal");
    expect(renderedText(tree.root)).not.toContain("No matches in .");
    await act(async () => tree.unmount());
  });

  it("aligns thinking and summary-only tools with expandable activity rows", async () => {
    const { ActivityStepRow } = await import("./ChatActivityView");
    const thinkingHtml = renderToStaticMarkup(
      ActivityStepRow({
        step: { kind: "thought", text: "Inspect the activity presentation." },
        taskId: "task_1",
      }),
    );
    const skillHtml = renderToStaticMarkup(
      ActivityStepRow({
        step: { kind: "tool", name: "skill", status: "completed", input_summary: "Activated impeccable" },
        taskId: "task_1",
      }),
    );

    expect(thinkingHtml).toContain('class="activity-step activity-thought-block"');
    expect(thinkingHtml).toContain('class="activity-step-main"');
    expect(thinkingHtml).toContain("lucide-brain activity-kind-icon");
    expect(skillHtml).toContain('class="activity-step-disclosure-placeholder"');
    expect(skillHtml).toContain("lucide-book-open activity-kind-icon");
  });

  it("renders think tools as identified thought-like tool disclosures", async () => {
    const { ActivityStepRow } = await import("./ChatActivityView");
    const html = renderToStaticMarkup(
      ActivityStepRow({
        step: {
          kind: "tool",
          tool_call_id: "tool-think-1",
          name: "think",
          status: "completed",
          details: {
            locations: [],
            content: [{ kind: "text", text: "Compare the two architectures." }],
          },
        },
        taskId: "task_1",
      }),
    );

    expect(html).toContain('data-step-id="tool-think-1"');
    expect(html).toContain("lucide-brain-circuit activity-kind-icon");
    expect(html).toContain("Reasoning tool");
    expect(html).toContain("Compare the two architectures.");
    expect(html).not.toContain('class="activity-step activity-thought-block"');
  });

  it("renders typed image, audio, resource, and unsupported tool content", async () => {
    const { ChatToolDetails } = await import("./ChatToolDetailsView");
    const html = renderToStaticMarkup(
      <ChatToolDetails
        details={{
          locations: [],
          content: [
            { kind: "image", media_type: "image/png", data_url: "data:image/png;base64,aW1hZ2U=", uri: "file:///preview.png" },
            { kind: "audio", media_type: "audio/wav", data_url: "data:audio/wav;base64,YXVkaW8=" },
            { kind: "resource", uri: "https://example.test/guide", name: "Guide", description: "Reference guide", media_type: "text/markdown", size_bytes: 42 },
            { kind: "unsupported", content_type: "resource_blob", media_type: "application/octet-stream", uri: "file:///archive.bin" },
          ],
          input: {
            command: [],
            fields: [
              {
                name: "filters",
                value: {
                  kind: "object",
                  fields: [{ name: "languages", value: { kind: "array", items: [
                    { kind: "string", value: "rust" },
                    { kind: "string", value: "typescript" },
                  ] } }],
                },
              },
              { name: "api_token", value: { kind: "redacted" } },
            ],
          },
        }}
        step={{ kind: "tool", name: "fetch", status: "completed" }}
      />,
    );

    expect(html).toContain('<img alt="Tool output"');
    expect(html).toContain("file:///preview.png");
    expect(html).toContain('class="activity-tool-audio" controls=""');
    expect(html).toContain("Guide");
    expect(html).toContain("Reference guide");
    expect(html).toContain("text/markdown · 42 bytes");
    expect(html).toContain("Unsupported resource blob");
    expect(html).toContain("application/octet-stream");
    expect(html).toContain("languages");
    expect(html).toContain("rust, typescript");
    expect(html).toContain("[redacted]");
  });

  it("delays tool-detail loading UI and replaces it with content", async () => {
    vi.useFakeTimers();
    const { ChatToolDetails } = await import("./ChatToolDetailsView");
    const step = {
      kind: "tool" as const,
      name: "read",
      status: "running" as const,
      input_summary: "Read notes.md",
    };
    let tree: ReturnType<typeof create>;
    act(() => {
      tree = create(<ChatToolDetails loading step={step} />);
    });

    expect(JSON.stringify(tree!.toJSON())).not.toContain("Loading details");
    expect(JSON.stringify(tree!.toJSON())).not.toContain("activity-tool-skeleton");

    act(() => {
      vi.advanceTimersByTime(149);
    });
    expect(JSON.stringify(tree!.toJSON())).not.toContain("activity-tool-skeleton");

    act(() => {
      vi.advanceTimersByTime(1);
    });
    expect(JSON.stringify(tree!.toJSON())).toContain("activity-tool-skeleton");

    act(() => {
      tree!.update(
        <ChatToolDetails
          details={{ locations: [], content: [{ kind: "text", text: "loaded details" }] }}
          step={{ ...step, status: "completed" }}
        />,
      );
    });
    const loaded = JSON.stringify(tree!.toJSON());
    expect(loaded).toContain("loaded details");
    expect(loaded).not.toContain("activity-tool-skeleton");
    vi.useRealTimers();
  });

  it("keeps execute details in loading and terminal error states", async () => {
    vi.useFakeTimers();
    const { ChatToolDetails } = await import("./ChatToolDetailsView");
    const step = {
      kind: "tool" as const,
      name: "execute",
      status: "completed" as const,
      input_summary: "cargo test",
    };
    let tree: ReturnType<typeof create>;
    act(() => {
      tree = create(<ChatToolDetails loading step={step} />);
    });
    act(() => {
      vi.advanceTimersByTime(150);
    });
    expect(JSON.stringify(tree!.toJSON())).toContain("activity-tool-skeleton");
    expect(JSON.stringify(tree!.toJSON())).not.toContain("Completed");

    act(() => {
      tree!.update(<ChatToolDetails error="connection closed" step={step} />);
    });
    const failed = JSON.stringify(tree!.toJSON());
    expect(failed).toContain("Tool details unavailable.");
    expect(failed).not.toContain("connection closed");
    expect(failed).not.toContain("activity-tool-skeleton");
    vi.useRealTimers();
  });

  it("labels a successfully loaded empty execute result", async () => {
    const { ChatToolDetails } = await import("./ChatToolDetailsView");
    const html = renderToStaticMarkup(
      <ChatToolDetails
        details={{ locations: [], content: [] }}
        step={{ kind: "tool", name: "execute", status: "completed", input_summary: "true" }}
      />,
    );

    expect(html).toContain("No output returned.");
    expect(html).not.toContain("Completed");
  });

  it("ends a failed command with its exit code and a successful one with its output", async () => {
    const { ChatToolDetails } = await import("./ChatToolDetailsView");
    const step = { kind: "tool" as const, name: "execute", input_summary: "npm test" };
    const failed = renderToStaticMarkup(
      <ChatToolDetails
        details={{ locations: [], content: [], output: { stdout: "1 failing", exit_code: 2, success: false, fields: [] } }}
        step={{ ...step, status: "error" }}
      />,
    );
    const passed = renderToStaticMarkup(
      <ChatToolDetails
        details={{ locations: [], content: [], output: { stdout: "all passing", exit_code: 0, success: true, fields: [] } }}
        step={{ ...step, status: "completed" }}
      />,
    );

    expect(failed).toContain('<p class="execute-result failed"><code>exit 2</code></p>');
    expect(passed).toContain("all passing");
    expect(passed).not.toContain("execute-result");
  });

  it("names each searched file once above its matching lines", async () => {
    const { ChatToolDetails } = await import("./ChatToolDetailsView");
    const html = renderToStaticMarkup(
      <ChatToolDetails
        details={{
          locations: [],
          content: [],
          input: input({ command: ["rg", "-n", "beta", "."], query: "beta", cwd: "/workspace" }),
          output: { stdout: "notes.md:2:beta one\nnotes.md:5:beta two\nplan.md:1:beta three", fields: [] },
        }}
        step={{ kind: "tool", name: "search", status: "completed", input_summary: 'Find "beta"' }}
      />,
    );

    expect(html.match(/class="search-tool-result"/g)).toHaveLength(2);
    expect(html.match(/search-tool-code-line/g)).toHaveLength(3);
  });

  it("opens tool paths through the rendered tool path button", async () => {
    const posted: unknown[] = [];
    vi.stubGlobal("window", { acquireVsCodeApi: () => ({ postMessage: (message: unknown) => posted.push(message) }) });
    const [{ installFrontendShell }, { createVsCodeShell }, { ToolPath, toolOpenPathMessage }] = await Promise.all([
      import("../services/frontendShell"),
      import("../../../../apps/vscode-extension/frontend/vsCodeShell"),
      import("./ChatToolBlocks"),
    ]);
    installFrontendShell(createVsCodeShell());
    expect(toolOpenPathMessage({ path: "/workspace/notes.md" })).toEqual({
      type: "tool.openPath",
      payload: { line: undefined, path: "/workspace/notes.md" },
    });
    expect(toolOpenPathMessage({ line: 12, path: "/workspace/notes.md" })).toEqual({
      type: "tool.openPath",
      payload: { line: 12, path: "/workspace/notes.md" },
    });

    let tree: ReturnType<typeof create>;
    act(() => {
      tree = create(<ToolPath line={12} path="/workspace/notes.md" />);
    });
    act(() => {
      tree!.root.findByType("button").props.onClick({ preventDefault: vi.fn(), stopPropagation: vi.fn() });
    });
    expect(posted).toEqual([{ type: "tool.openPath", payload: { line: 12, path: "/workspace/notes.md" } }]);
  });

  it("routes sent files through the shell while Images retain preview actions", async () => {
    const openSentFile = vi.fn();
    const [{ installFrontendShell }, { ChatRow }] = await Promise.all([
      import("../services/frontendShell"),
      import("./ChatMessageView"),
    ]);
    installFrontendShell({
      bootstrap: () => ({ surface: "invalid" }),
      messages: { post: vi.fn(), subscribe: () => () => undefined },
      navigation: {
        openNewTask: vi.fn(),
        openNativeSession: vi.fn(),
        openSettings: vi.fn(),
        openTask: vi.fn(),
        replaceSettingsTab: vi.fn(),
        subscribe: () => () => undefined,
      },
      recovery: { openExternal: vi.fn() },
      sentFiles: { sentFileAction: "reveal", openSentFile },
    });
    let tree: ReturnType<typeof create>;
    act(() => {
      tree = create(
        <ChatRow
          message={userMessage("u1", "Inspect", [
            { kind: "image", label: "diagram.png", payload: { previewUrl: "data:image/png;base64,AQID" } },
            { kind: "file", label: "notes.md" },
          ])}
          onPermissionRespond={vi.fn()}
          taskId="task_1"
        />,
      );
    });

    expect(tree!.root.findByProps({ "aria-label": "Open diagram.png" })).toBeTruthy();
    expect(tree!.root.findByProps({ "data-attachment-action": "preview" })).toBeTruthy();
    expect(tree!.root.findByProps({ "data-attachment-action": "reveal" })).toBeTruthy();
    act(() => tree!.root.findByProps({ "aria-label": "Reveal notes.md" }).props.onClick());
    expect(openSentFile).toHaveBeenCalledWith({
      taskId: "task_1",
      messageId: "u1",
      attachmentIndex: 1,
      label: "notes.md",
    });
  });

  it("labels web file attachments as downloads while Images remain previews", async () => {
    const { UserMessageAttachments } = await import("./UserMessageAttachments");
    const html = renderToStaticMarkup(
      <UserMessageAttachments
        attachments={[
          { id: "image", image: { label: "diagram.png", url: "data:image/png;base64,AQID" }, label: "diagram.png" },
          { id: "file", label: "release.zip" },
        ]}
        fileAction="download"
        onOpenFile={vi.fn()}
        onOpenImage={vi.fn()}
      />,
    );

    expect(html).toContain('data-attachment-action="preview"');
    expect(html).toContain('data-attachment-action="download"');
    expect(html).toContain('data-attachment-tooltip="diagram.png"');
    expect(html).toContain('data-attachment-tooltip="release.zip"');
    expect(html).not.toContain("chat-attachment-action-cue");
  });

  it("normalizes file-list search paths before rendering openable tool paths", async () => {
    const { SearchToolDetails } = await import("./SearchToolDetails");
    const { ToolPath } = await import("./ChatToolBlocks");
    const element = SearchToolDetails({
      details: {
        locations: [],
        content: [],
        input: input({ command: ["rg", "--files"], cwd: "/workspace" }),
        output: { stdout: "src/a.ts", exit_code: 0, fields: [] },
      },
      step: {
        kind: "tool",
        name: "search",
        status: "completed",
        input_summary: "Find files",
      },
    });

    const path = findElement(element, (candidate) => candidate.type === ToolPath);
    expect(path.props.label).toBe("src/a.ts");
    expect(path.props.path).toBe("/workspace/src/a.ts");
  });

  it("maps rendered permission buttons to allow and deny decisions only", async () => {
    const { ChatPermissionCard, permissionDecisionForOption } = await import("./ChatPermissionCard");
    expect(permissionDecisionForOption({ id: "allow_once", label: "Allow once", kind: "allow_once" })).toBe("approved");
    expect(permissionDecisionForOption({ id: "reject", label: "Reject", kind: "reject_once" })).toBe("denied");
    expect(permissionDecisionForOption({ id: "remember", label: "Remember", kind: "other" })).toBeUndefined();

    const onRespond = vi.fn();
    const permission = permissionMessage("p1", "mkdir archive", [
      { id: "allow_once", label: "Allow once", kind: "allow_once" },
      { id: "remember", label: "Remember", kind: "other" },
      { id: "reject", label: "Reject", kind: "reject_once" },
    ]).message as Extract<ChatMessage["message"], { kind: "permission" }>;
    const element = renderPermissionCard(<ChatPermissionCard permission={permission} onRespond={onRespond} />);
    const buttons = hostElements(element, (candidate) => candidate.type === "button");
    expect(buttons[1].props.disabled).toBe(true);
    act(() => buttons[0].props.onClick(permissionActionEvent()));
    act(() => buttons[2].props.onClick(permissionActionEvent()));
    expect(onRespond).toHaveBeenNthCalledWith(1, "request_p1", "allow_once");
    expect(onRespond).toHaveBeenNthCalledWith(2, "request_p1", "reject");

    const appServerPermission = {
      ...permission,
      app_server_request_id: "server-request-1",
    };
    const appServerButton = hostElements(
      renderPermissionCard(<ChatPermissionCard permission={appServerPermission} onRespond={onRespond} />),
      (candidate) => candidate.type === "button",
    )[0];
    act(() => appServerButton.props.onClick(permissionActionEvent()));
    expect(onRespond).toHaveBeenLastCalledWith("server-request-1", "allow_once");

    const respondingElement = renderPermissionCard(
      <ChatPermissionCard
        permission={permissionMessage("p1", "mkdir archive", [{ id: "allow_once", label: "Allow once", kind: "allow_once" }]).message as Extract<
          ChatMessage["message"],
          { kind: "permission" }
        >}
        response={{ responding: true }}
        onRespond={onRespond}
      />,
    );
    expect(hostElements(respondingElement, (candidate) => candidate.type === "button")[0].props.disabled).toBe(true);

    const failedElement = renderPermissionCard(
      <ChatPermissionCard
        permission={permission}
        response={{ responding: false, error: "Permission response failed" }}
        onRespond={onRespond}
      />,
    );
    const error = hostElements(failedElement, (candidate) => candidate.props.className === "permission-error")[0];
    expect(error.props.role).toBe("alert");
  });

  it("renders the related Tool as permission context when it is available", async () => {
    const { ChatPermissionCard } = await import("./ChatPermissionCard");
    const permission = permissionMessage("p1", "Generic permission", [
      { id: "allow_once", label: "Allow once", kind: "allow_once" },
    ]).message as Extract<ChatMessage["message"], { kind: "permission" }>;
    const html = renderToStaticMarkup(
      <ChatPermissionCard
        onRespond={vi.fn()}
        permission={permission}
        relatedTool={{
          kind: "tool",
          tool_call_id: permission.tool_call.id,
          name: "execute",
          status: "running",
          input_summary: "npm run linked-check",
        }}
        taskId="task_1"
      />,
    );

    expect(html).toContain("npm run linked-check");
    expect(html).toContain("Running");
  });

  it("renders loaded edit Tool details inside its permission request", async () => {
    const { ChatRow } = await import("./ChatMessageView");
    const permission = permissionMessage("p1", "Editing files", [
      { id: "allow_once", label: "Allow once", kind: "allow_once" },
    ]);
    const toolCallId = (permission.message as Extract<ChatMessage["message"], { kind: "permission" }>).tool_call.id;
    const html = renderToStaticMarkup(
      <ChatRow
        message={permission}
        onPermissionRespond={vi.fn()}
        permissionTool={{
          kind: "tool",
          tool_call_id: toolCallId,
          name: "edit",
          status: "running",
          input_summary: "recovery.md",
          output_preview: "Changed file",
          detail_artifact_id: "artifact_edit",
        }}
        taskId="task_1"
        toolDetails={{
          ["task_1\0artifact_edit"]: {
            loading: false,
            details: {
              locations: [],
              content: [{
                kind: "diff",
                path: "/workspace/docs/recovery.md",
                new_text: "Recovered diff content\n",
              }],
            },
          },
        }}
      />,
    );

    expect(html).toContain("activity-tool-edit-detail");
    expect(html).toContain("docs/recovery.md");
    expect(html).toContain("Recovered diff content");
  });

  it("loads permission Tool details when the user opens its disclosure", async () => {
    const { ChatRow } = await import("./ChatMessageView");
    const onSubscribeToolDetail = vi.fn(() => vi.fn());
    const permission = permissionMessage("p1", "Editing files", [
      { id: "allow_once", label: "Allow once", kind: "allow_once" },
    ]);
    const toolCallId = (permission.message as Extract<ChatMessage["message"], { kind: "permission" }>).tool_call.id;
    let tree!: ReturnType<typeof create>;
    act(() => {
      tree = create(
        <ChatRow
          message={permission}
          onPermissionRespond={vi.fn()}
          onSubscribeToolDetail={onSubscribeToolDetail}
          permissionTool={{
            kind: "tool",
            tool_call_id: toolCallId,
            name: "edit",
            status: "running",
            input_summary: "recovery.md",
            output_preview: "Changed file",
            detail_artifact_id: "artifact_edit",
          }}
          taskId="task_1"
          toolDetails={{}}
        />,
      );
    });

    act(() => tree.root.findByProps({ className: "activity-disclosure-trigger" }).props.onClick());
    expect(onSubscribeToolDetail).toHaveBeenCalledWith("artifact_edit");
  });

  it("loads permission Tool image previews through the standard Tool detail path", async () => {
    const { ChatRow } = await import("./ChatMessageView");
    const onLoadToolImagePreview = vi.fn(async () => undefined);
    const permission = permissionMessage("p1", "Reading image", [
      { id: "allow_once", label: "Allow once", kind: "allow_once" },
    ]);
    const toolCallId = (permission.message as Extract<ChatMessage["message"], { kind: "permission" }>).tool_call.id;
    let tree!: ReturnType<typeof create>;
    act(() => {
      tree = create(
        <ChatRow
          message={permission}
          onLoadToolImagePreview={onLoadToolImagePreview}
          onPermissionRespond={vi.fn()}
          permissionTool={{
            kind: "tool",
            tool_call_id: toolCallId,
            name: "read",
            status: "running",
            input_summary: "diagram.png",
            detail_artifact_id: "artifact_image",
          }}
          taskId="task_1"
          toolDetails={{
            ["task_1\0artifact_image"]: {
              loading: false,
              details: { locations: [], content: [] },
            },
          }}
        />,
      );
    });

    await act(async () => {
      tree.root.findByProps({ className: "activity-disclosure-trigger" }).props.onClick();
      await Promise.resolve();
    });
    expect(onLoadToolImagePreview).toHaveBeenCalledWith("artifact_image");
  });

  it("moves focus off the action before resolving a permission", async () => {
    const { ChatPermissionCard } = await import("./ChatPermissionCard");
    const focus = vi.fn();
    const onRespond = vi.fn();
    const permission = permissionMessage("p1", "mkdir archive", [
      { id: "allow_once", label: "Allow once", kind: "allow_once" },
    ]).message as Extract<ChatMessage["message"], { kind: "permission" }>;
    const element = renderPermissionCard(<ChatPermissionCard permission={permission} onRespond={onRespond} />);
    const card = hostElements(element, (candidate) => candidate.type === "section")[0];
    const action = hostElements(element, (candidate) => candidate.props.className === "permission-option permission-option-allow_once")[0];
    const status = hostElements(element, (candidate) => (
      candidate.props.className === "permission-title"
    ))[0];
    act(() => action.props.onClick({
      currentTarget: {
        closest: () => ({ focus }),
      },
    }));

    expect(card.props.tabIndex).toBe(-1);
    expect(status.props).toMatchObject({
      "aria-atomic": "true",
      "aria-live": "polite",
      role: "status",
    });
    expect(focus).toHaveBeenCalledWith({ preventScroll: true });
    expect(onRespond).toHaveBeenCalledWith("request_p1", "allow_once");
  });
});

function renderedText(node: ReactTestInstance): string {
  return node.children.map((child) => typeof child === "string" ? child : renderedText(child)).join("");
}

function findElement(element: ReactNode, predicate: (element: ReactElement<Record<string, any>>) => boolean) {
  const matches = findElements(element, predicate);
  if (!matches[0]) throw new Error("Expected React element was not found.");
  return matches[0];
}

/** The card keeps what was answered in state, so it is rendered rather than called as a function. */
function renderPermissionCard(card: ReactElement) {
  let tree: ReturnType<typeof create> | undefined;
  act(() => {
    tree = create(card);
  });
  return tree!.root;
}

function hostElements(root: ReactTestInstance, predicate: (element: ReactTestInstance) => boolean) {
  return root.findAll((candidate) => typeof candidate.type === "string" && predicate(candidate));
}

function permissionActionEvent() {
  return { currentTarget: { closest: () => null } };
}

function findElements(element: ReactNode, predicate: (element: ReactElement<Record<string, any>>) => boolean) {
  const matches: Array<ReactElement<Record<string, any>>> = [];
  const visit = (node: ReactNode) => {
    if (Array.isArray(node)) {
      node.forEach(visit);
      return;
    }
    if (!isValidElement<Record<string, any>>(node)) return;
    if (predicate(node)) matches.push(node);
    visit(node.props.children);
  };
  visit(element);
  return matches;
}

function userMessage(id: string, text: string, attachments?: Attachment[]): ChatMessage {
  return {
    cursor: `cursor_${id}`,
    identity: id,
    message_type: "user",
    message_id: id,
    message: {
      kind: "user",
      id,
      text,
      created_at: "2026-05-23T00:00:00Z",
      attachments,
    },
  };
}

function agentMessage(id: string, text: string): ChatMessage {
  return {
    cursor: `cursor_${id}`,
    identity: id,
    message_type: "agent_message",
    message_id: id,
    message: {
      kind: "agent_message",
      id,
      role: "agent",
      parts: [{ kind: "text", text }],
      created_at: "2026-05-23T00:00:00Z",
    },
  };
}

function agentContentMessage(id: string, content: Exclude<AgentMessagePart, { kind: "text" }>): ChatMessage {
  return {
    cursor: `cursor_${id}`,
    identity: id,
    message_type: "agent_message",
    message_id: id,
    message: {
      kind: "agent_message",
      id,
      role: "agent",
      parts: [content],
      created_at: "2026-05-23T00:00:00Z",
    },
  };
}

function thoughtMessage(id: string, text: string): ChatMessage {
  return {
    cursor: `cursor_${id}`,
    identity: id,
    message_type: "thought_message",
    message_id: id,
    message: {
      kind: "agent_message",
      id,
      role: "thought",
      parts: [{ kind: "text", text }],
      created_at: "2026-05-23T00:00:00Z",
    },
  };
}

function interruptionMessage(id: string, message: string, recoverable: boolean): ChatMessage {
  return {
    cursor: `cursor_${id}`,
    identity: id,
    message_type: "interruption",
    message_id: id,
    message: {
      kind: "interruption",
      id,
      reason: "backend_unavailable",
      message,
      created_at: "2026-05-23T00:00:00Z",
      recoverable,
    },
  };
}

function toolActivity(name: string, title: string, details: ActivityToolDetails): ChatMessage {
  return {
    cursor: `cursor_${name}`,
    identity: `activity_${name}`,
    message_type: "activity",
    message_id: `activity_${name}`,
    message: {
      kind: "activity",
      id: `activity_${name}`,
      title,
      status: details.output?.success === false ? "error" : "completed",
      created_at: "2026-05-23T00:00:00Z",
      collapsed: false,
      steps: [
        {
          kind: "tool",
          name,
          status: details.output?.success === false ? "error" : "completed",
          input_summary: title,
          output_preview: details.output?.stdout,
          details,
        },
      ],
    },
  };
}

function input(overrides: Partial<NonNullable<ActivityToolDetails["input"]>> = {}): NonNullable<ActivityToolDetails["input"]> {
  return {
    command: [],
    fields: [],
    ...overrides,
  };
}

function emptyToolDetails(): ActivityToolDetails {
  return {
    locations: [],
    content: [],
    input: input(),
    output: undefined,
  };
}

function permissionMessage(id: string, command: string, options: PermissionOption[], kind = "execute"): ChatMessage {
  return {
    cursor: `cursor_${id}`,
    identity: id,
    message_type: "permission",
    message_id: id,
    message: {
      kind: "permission",
      id,
      request_id: `request_${id}`,
      title: command,
      tool_call: { id: "call_1", title: command, kind },
      state: "pending",
      created_at: "2026-05-23T00:00:00Z",
      options,
    },
  };
}
