// timing-file: mocked — the answer guard reads a stubbed performance.now.
import { act, create, type ReactTestInstance } from "react-test-renderer";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { ElicitationMessage, NormalizedMessage } from "@openaide/app-shell-contracts";
import { ChatPermissionCard } from "./ChatPermissionCard";
import { QuestionCard } from "./QuestionCard";

/** The answer guard's settle time: a tap sooner than this after a card appears is the thumb that was already there. */
const SETTLED_MS = 700;
/** The guard remembers the last answer across cards, so the clock only moves forward through the whole file. */
let clock = 100_000;

beforeEach(() => {
  (globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
  // The phone layout of the web shell: a narrow window and the web shell marked on the body.
  vi.stubGlobal("document", { body: { dataset: { shell: "web" } } });
  vi.stubGlobal("window", {
    matchMedia: () => ({ matches: true, addEventListener: vi.fn(), removeEventListener: vi.fn() }),
  });
  vi.spyOn(performance, "now").mockImplementation(() => clock);
});

afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

describe("phone Question card", () => {
  it("ignores a tap that lands as the card appears and answers one made after it settles", () => {
    const onRespond = vi.fn();
    const root = render(<QuestionCard elicitation={pendingQuestion()} onRespond={onRespond} />);

    act(() => buttonNamed(root, "Cancel").props.onClick());
    expect(onRespond).not.toHaveBeenCalled();

    clock += SETTLED_MS;
    act(() => buttonNamed(root, "Cancel").props.onClick());
    expect(onRespond).toHaveBeenCalledWith("server-question-1", { action: "cancel" });
  });

  it("submits the chosen answers", () => {
    const onRespond = vi.fn();
    const root = render(<QuestionCard elicitation={pendingQuestion()} onRespond={onRespond} />);
    clock += SETTLED_MS;

    act(() => root.findByType("form").props.onSubmit({ preventDefault: vi.fn() }));

    expect(onRespond).toHaveBeenCalledWith("server-question-1", {
      action: "submit",
      content: { scope: "form", enabled: true },
    });
  });

  it("stays as a record of what was asked and answered", () => {
    const root = render(<QuestionCard elicitation={resolvedQuestion(2)} onRespond={vi.fn()} />);

    expect(textOf(root)).toContain("Answered");
    expect(textOf(root)).toContain("Question needs your input to continue.");
    expect(textOf(root)).toContain("Form only");
    expect(root.findAll((node) => node.type === "button")).toHaveLength(0);
  });

  it("shows the first three of many answers and the rest on request", () => {
    const root = render(<QuestionCard elicitation={resolvedQuestion(6)} onRespond={vi.fn()} />);

    expect(root.findAllByType("dd")).toHaveLength(3);
    act(() => buttonNamed(root, "Show all 6").props.onClick());
    expect(root.findAllByType("dd")).toHaveLength(6);
  });

  it("says when it was closed without an answer", () => {
    const root = render(<QuestionCard elicitation={{ ...pendingQuestion(), state: "cancelled" }} onRespond={vi.fn()} />);

    expect(textOf(root)).toContain("Closed without an answer");
  });
});

describe("phone Allow card", () => {
  it("ignores a tap that lands as the card appears and allows once after it settles", () => {
    const onRespond = vi.fn();
    const root = render(<ChatPermissionCard onRespond={onRespond} permission={pendingPermission()} />);
    const allowOnce = () => buttonNamed(root, "Allow once");

    act(() => allowOnce().props.onClick({ currentTarget: { closest: () => null } }));
    expect(onRespond).not.toHaveBeenCalled();

    clock += SETTLED_MS;
    act(() => allowOnce().props.onClick({ currentTarget: { closest: () => null } }));
    expect(onRespond).toHaveBeenCalledWith("request_p1", "allow_once");
  });

  it("does not let one double tap answer two cards in a row", () => {
    const onRespond = vi.fn();
    const first = render(<ChatPermissionCard onRespond={onRespond} permission={pendingPermission("p1")} />);
    clock += SETTLED_MS;
    const second = render(<ChatPermissionCard onRespond={onRespond} permission={pendingPermission("p2")} />);
    clock += SETTLED_MS;

    act(() => buttonNamed(first, "Allow once").props.onClick({ currentTarget: { closest: () => null } }));
    clock += 100;
    act(() => buttonNamed(second, "Allow once").props.onClick({ currentTarget: { closest: () => null } }));

    expect(onRespond).toHaveBeenCalledTimes(1);
    expect(onRespond).toHaveBeenCalledWith("request_p1", "allow_once");
  });
});

function render(element: React.ReactElement) {
  let tree: ReturnType<typeof create> | undefined;
  act(() => {
    tree = create(element);
  });
  return tree!.root;
}

function textOf(node: ReactTestInstance): string {
  return node.children.map((child) => (typeof child === "string" ? child : textOf(child))).join(" ");
}

function buttonNamed(root: ReactTestInstance, name: string) {
  const button = root.findAll((node) => node.type === "button" && textOf(node).trim() === name)[0];
  if (!button) throw new Error(`No button named "${name}".`);
  return button;
}

function pendingQuestion(): ElicitationMessage {
  return {
    kind: "elicitation",
    id: "question-1",
    request_id: "question-1",
    app_server_request_id: "server-question-1",
    prompt: "Question needs your input to continue.",
    state: "pending",
    created_at: "2026-07-10T00:00:00Z",
    fields: [
      { id: "scope", kind: "singleSelect", label: "Implementation scope", required: true, default_value: "form", options: [
        { value: "form", label: "Form only" },
        { value: "both", label: "Form and URL" },
      ] },
      { id: "enabled", kind: "boolean", label: "Enable it", required: true, default_value: true },
    ],
  };
}

function resolvedQuestion(count: number): ElicitationMessage {
  return {
    ...pendingQuestion(),
    state: "resolved",
    answers: Array.from({ length: count }, (_, index) => (
      index === 0
        ? { field_id: "scope", label: "Implementation scope", value: "Form only" }
        : { field_id: `answer_${index}`, label: `Answer ${index}`, value: `Value ${index}` }
    )),
  };
}

function pendingPermission(id = "p1"): Extract<NormalizedMessage, { kind: "permission" }> {
  return {
    kind: "permission",
    id,
    request_id: `request_${id}`,
    title: "mkdir archive",
    tool_call: { id: `call_${id}`, title: "mkdir archive", kind: "execute" },
    state: "pending",
    created_at: "2026-05-23T00:00:00Z",
    options: [
      { id: "allow_once", label: "Allow once", kind: "allow_once" },
      { id: "reject", label: "Reject", kind: "reject_once" },
    ],
  };
}
