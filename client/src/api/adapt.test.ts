import { describe, expect, it } from "vitest";
import { adaptEvent, adaptTopic, resultSummary, toolArg } from "./adapt";

const raw = (kind: string, body: unknown) => ({ id: 1, thread_id: 2, seq: 3, ts: 4, kind, role: "assistant", body });

describe("wire adapters", () => {
  it("maps tool calls to a readable argument", () => {
    expect(toolArg("Bash", { command: "ls -la" })).toBe("ls -la");
    expect(toolArg("Read", { file_path: "src/a.rs" })).toBe("src/a.rs");
    expect(toolArg("Grep", { pattern: "spawn" })).toBe("spawn");
    expect(toolArg("Custom", {})).toBe("");
    expect(toolArg("run_command", { CommandLine: "echo hi", Description: "Run echo command" })).toBe("echo hi");
    expect(toolArg("write_file", { Content: "hi\n", Path: "/t/hello.txt", Overwrite: true })).toBe("/t/hello.txt");
    expect(toolArg("view_file", { AbsolutePath: "/t/a.md" })).toBe("/t/a.md");
    expect(toolArg("other", { a: "x", b: "y" })).toBe("x y");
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
  it("reads a ! message as a shell command and keeps its output with the folder it ran in", () => {
    expect(adaptEvent(raw("user_text", { text: "!git status", delivery: "delivered" }))).toMatchObject({ kind: "user_text", body: { text: "git status", shell: true } });
    expect(adaptEvent(raw("user_text", { text: "why!" }))).toMatchObject({ body: { text: "why!", shell: false } });
    expect(adaptEvent({ ...raw("user_text", { text: "hi" }), from_app: { kind: "app" } })).toMatchObject({ from_app: { kind: "app" } });
    expect(adaptEvent(raw("user_text", { text: "hi" }))).not.toHaveProperty("from_app");
    expect(adaptEvent(raw("shell_output", { stdout: "", stderr: "fatal\n", cwd: "/t/75" }))).toMatchObject({ kind: "shell_output", body: { stdout: "", stderr: "fatal\n", cwd: "/t/75" } });
    expect(adaptEvent(raw("shell_output", { stdout: "a", stderr: "", cwd: null }))).toMatchObject({ body: { cwd: null } });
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
      scratch: "/s",
      home: "/h",
      perm_mode: "plan",
      created: 0,
      updated: 0,
      last_line: "hi",
      threads: [{ id: 5, topic_id: 1, title: "t", state: "paused", depth: 0, created: 0, engine: "pi" }],
    });
    expect(t.perm_mode).toBe("plan");
    expect(t.default_engine).toBe("claude-code");
    expect(t.threads[0]).toMatchObject({ base: "paused", state: "paused", last_line: "hi", parent_thread_id: null, engine: "pi" });
  });
  it("copies the topic default engine", () => {
    const t = adaptTopic({ id: 1, name: "n", kind: "area", state: "active", folder: "/f", scratch: "/s", home: "/h", perm_mode: "plan", created: 0, updated: 0, default_engine: "agy", threads: [] });
    expect(t.default_engine).toBe("agy");
  });
  it("orders a topic's threads by last activity, a thread without messages by its creation", () => {
    const t = adaptTopic({
      id: 1, name: "n", kind: "area", state: "active", folder: "/f", scratch: "/s", home: "/h", perm_mode: "plan", created: 0, updated: 0, last_line: "",
      threads: [
        { id: 1, topic_id: 1, title: "old", state: "active", depth: 0, created: 0, last_activity: 100, engine: "claude-code" },
        { id: 2, topic_id: 1, title: "recent", state: "active", depth: 0, created: 0, last_activity: 300, archived: true, engine: "claude-code" },
        { id: 3, topic_id: 1, title: "new", state: "active", depth: 0, created: 200, last_activity: null, engine: "claude-code" },
      ],
    });
    expect(t.threads.map((x) => [x.title, x.archived])).toEqual([["recent", true], ["new", false], ["old", false]]);
  });
  it("adapts notices and results events", () => {
    expect(adaptEvent(raw("notice", { text: "Interrupted" }))).toMatchObject({ kind: "system", body: { text: "Interrupted" } });
    const from = new Date(2026, 11, 11, 14, 24).getTime();
    const to = new Date(2026, 11, 11, 14, 37).getTime();
    expect(adaptEvent(raw("notice", { text: "Disk was full from 2026-12-11 13:24 to 2026-12-11 13:37 UTC: x", disk_full: { from, to } }))).toMatchObject({
      body: { text: "Disk was full from 14:24 to 14:37: what the agent did meanwhile was not saved here; ask it to sum up." },
    });
    expect(adaptEvent(raw("results", { text: "x", items: [{ id: 3, line: "a: yes" }] }))).toMatchObject({
      kind: "results",
      body: { items: [{ id: 3, line: "a: yes" }] },
    });
    expect(adaptEvent(raw("results", { text: "x", items: [{ id: 4, line: "b: failed", script_failed: true, sudo: true }] }))).toMatchObject({
      body: { items: [{ id: 4, line: "b: failed", script_failed: true, sudo: true }] },
    });
  });
});
