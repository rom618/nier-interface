import { describe, expect, it } from "vitest";
import { changedForms, itemText, keyTableDiff, needsCheck, scrub, shapeDiff, shapeOf, shouldCheck, versionNumber, type FormFixture } from "./shape";

const fixture = (name: string, payload: object): FormFixture => ({ name, claude_version: "2.1.350 (Claude Code)", hook_payload: payload as never, item: { kind: "permission" }, answer: { choice: "allow" }, decision: { allow: true }, accepted: {} });

describe("shapeOf", () => {
  it("keeps keys and types and drops wording", () => {
    expect(shapeOf({ b: "x", a: [1, 2], c: { d: null, e: true } })).toEqual({ a: ["number"], b: "string", c: { d: "null", e: "boolean" } });
  });
  it("treats a list of equal shapes as one", () => {
    expect(shapeOf([{ a: "x" }, { a: "y" }])).toEqual([{ a: "string" }]);
  });
});

describe("shapeDiff", () => {
  it("is empty for the same shape with other words", () => {
    expect(shapeDiff(shapeOf({ a: "x", l: [1] }), shapeOf({ a: "y", l: [2, 3] }))).toEqual([]);
  });
  it("ignores the question texts that key an answers map", () => {
    const a = shapeOf({ answer: { answers: { "Which color do you pick?": "Red" } } });
    const b = shapeOf({ answer: { answers: { "Which color do you prefer?": "Blue", "Which shape?": "Round" } } });
    expect(shapeDiff(a, b)).toEqual([]);
    expect(shapeDiff(a, shapeOf({ answer: { answers: { q: 1 } } }))).not.toEqual([]);
  });

  it("names an added key, a removed key and a changed type by path", () => {
    const diff = shapeDiff(shapeOf({ tool_input: { command: "ls", gone: 1 } }), shapeOf({ tool_input: { command: 3, extra: "x" } }));
    expect(diff).toEqual(['tool_input.command: "string" -> "number"', "tool_input.extra: added", "tool_input.gone: removed"]);
  });
});

describe("changedForms", () => {
  const a = fixture("permission-bash", { tool_name: "Bash", tool_input: { command: "ls" } });
  it("passes when only wording differs", () => {
    expect(changedForms([a], [fixture("permission-bash", { tool_name: "Bash", tool_input: { command: "pwd" } })])).toEqual([]);
  });
  it("names each changed form", () => {
    const b = fixture("question-single", { questions: [] });
    const out = changedForms([a, b], [fixture("permission-bash", { tool_name: "Bash", tool_input: { cmd: "ls" } }), b]);
    expect(out.map((c) => c.name)).toEqual(["permission-bash"]);
    expect(out[0].changes.join(" ")).toContain("tool_input.cmd: added");
  });
  it("reports a form that was not recorded again and a new one", () => {
    const out = changedForms([a], [fixture("plan-approval", {})]);
    expect(out).toEqual([
      { name: "permission-bash", changes: ["not recorded again"] },
      { name: "plan-approval", changes: ["new form, no committed fixture"] },
    ]);
  });
});

describe("keyTableDiff", () => {
  const table = (action: string) => ({ claude_version: "x", contexts: { permission: { Enter: { action } } } });
  it("is empty for the same table", () => {
    expect(keyTableDiff(table("submit"), table("submit"))).toEqual([]);
  });
  it("names the context, the key and both actions", () => {
    expect(keyTableDiff(table("submit"), table("toggle"))).toEqual(['permission "Enter": submit -> toggle']);
  });
  it("sees a key that appeared or vanished", () => {
    const more = { claude_version: "x", contexts: { permission: { Enter: { action: "submit" }, Tab: { action: "amend" } } } };
    expect(keyTableDiff(table("submit"), more)).toEqual(['permission "Tab": (absent) -> amend']);
  });
});

describe("version gate", () => {
  it("reads the number out of claude --version", () => {
    expect(versionNumber("2.1.350 (Claude Code)\n")).toBe("2.1.350");
  });
  it("needs a check only when the version differs from the stamp", () => {
    expect(needsCheck("2.1.349 (Claude Code)", "2.1.350 (Claude Code)")).toBe(true);
    expect(needsCheck("2.1.350 (Claude Code)", "2.1.350 (Claude Code)")).toBe(false);
    expect(needsCheck("2.1.350 (Claude Code)", "")).toBe(false);
  });
  it("does not check a version twice", () => {
    expect(shouldCheck("2.1.349 (Claude Code)", "2.1.350 (Claude Code)", null)).toBe(true);
    expect(shouldCheck("2.1.349 (Claude Code)", "2.1.350 (Claude Code)", "2.1.350")).toBe(false);
    expect(shouldCheck("2.1.349 (Claude Code)", "2.1.351 (Claude Code)", "2.1.350")).toBe(true);
    expect(shouldCheck("2.1.350 (Claude Code)", "2.1.350 (Claude Code)", null)).toBe(false);
  });
});

describe("itemText", () => {
  it("names the version, the forms and the key count", () => {
    const t = itemText("2.1.351 (Claude Code)", ["plan-approval"], ["a", "b"]);
    expect(t).toContain("2.1.351");
    expect(t).toContain("plan-approval");
    expect(t).toContain("2 dialog key(s)");
  });
});

describe("scrub", () => {
  const rules = { replacements: [["/home/someone", "/home/user"]] as [string, string][], keys: { session_id: "SESSION" } };
  it("replaces paths in every string and fixed keys by name", () => {
    expect(scrub({ cwd: "/home/someone/x", session_id: "abc", list: ["/home/someone"], n: 3 }, rules)).toEqual({ cwd: "/home/user/x", session_id: "SESSION", list: ["/home/user"], n: 3 });
  });
});
