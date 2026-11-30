import { describe, expect, it } from "vitest";
import { adaptEvent, adaptPending, adaptTopic, resultSummary, toolArg } from "./adapt";

const raw = (kind: string, body: unknown) => ({ id: 1, thread_id: 2, seq: 3, ts: 4, kind, role: "assistant", body });

describe("wire adapters", () => {
  it("maps tool calls to a readable argument", () => {
    expect(toolArg("Bash", { command: "ls -la" })).toBe("ls -la");
    expect(toolArg("Read", { file_path: "src/a.rs" })).toBe("src/a.rs");
    expect(toolArg("Grep", { pattern: "spawn" })).toBe("spawn");
    expect(toolArg("Custom", {})).toBe("");
  });
  it("adapts real event bodies", () => {
    expect(adaptEvent(raw("tool_call", { id: "t1", name: "Bash", input: { command: "ls" } }))).toMatchObject({
      kind: "tool_call",
      body: { call_id: "t1", name: "Bash", arg: "ls" },
    });
    expect(adaptEvent(raw("tool_result", { tool_use_id: "t1", content: "a\nb\nc", is_error: false }))).toMatchObject({
      kind: "tool_result",
      body: { call_id: "t1", res: "3 lines", ok: true },
    });
    expect(adaptEvent(raw("tool_result", { tool_use_id: "t1", content: "boom", is_error: true }))).toMatchObject({ body: { ok: false } });
    expect(adaptEvent(raw("button", { verb: "status", text: "Importing" }))).toMatchObject({ kind: "chip", body: { text: "Importing" } });
  });
  it("hides usage and unknown kinds", () => {
    expect(adaptEvent(raw("usage", { model: "x" }))).toBeNull();
    expect(adaptEvent(raw("whatever", {}))).toBeNull();
  });
  it("summarises results", () => {
    expect(resultSummary("")).toBe("no output");
    expect(resultSummary("ok")).toBe("ok");
    expect(resultSummary("x".repeat(60))).toHaveLength(40);
  });
  it("adapts topics with the topic last line on every thread", () => {
    const t = adaptTopic({
      id: 1,
      name: "n",
      kind: "area",
      state: "active",
      folder: "/f",
      engine: "Claude Code",
      perm_mode: "plan",
      created: 0,
      updated: 0,
      last_line: "hi",
      threads: [{ id: 5, topic_id: 1, title: "t", state: "paused", depth: 0, created: 0 }],
    });
    expect(t.perm_mode).toBe("plan");
    expect(t.threads[0]).toMatchObject({ base: "paused", state: "paused", last_line: "hi", parent_thread_id: null });
  });
  it("adapts a permission pending with the exact command", () => {
    const item = adaptPending(
      { id: 9, thread_id: 5, kind: "permission", payload: { tool_name: "Bash", tool_input: { command: "rm -rf /tmp/x\nls" } }, created: 10, needs_you: false },
      () => 1,
    );
    expect(item).toMatchObject({ kind: "permission", topic_id: 1, cmd: "rm -rf /tmp/x\nls", blocking: true });
  });
  it("adapts a question pending with choices", () => {
    const item = adaptPending({ id: 9, thread_id: 5, kind: "question", payload: { text: "Which db?", choices: ["pg", "sqlite"] }, created: 10, needs_you: true }, () => 1);
    expect(item).toMatchObject({ kind: "question", text: "Which db?", choices: ["pg", "sqlite"] });
  });
  it("drops a pending of an unknown thread", () => {
    expect(adaptPending({ id: 1, thread_id: 99, kind: "question", payload: {}, created: 0, needs_you: false }, () => null)).toBeNull();
  });
});
