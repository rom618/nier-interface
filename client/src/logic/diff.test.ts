import { describe, expect, it } from "vitest";
import { diffOf, lineDiff } from "./diff";

describe("diff", () => {
  it("UC-perm-3: a changed line is one deletion and one addition between unchanged lines", () => {
    expect(lineDiff("a\nb\nc", "a\nB\nc")).toEqual([
      { kind: "same", text: "a" },
      { kind: "del", text: "b" },
      { kind: "add", text: "B" },
      { kind: "same", text: "c" },
    ]);
  });

  it("UC-perm-3: an inserted line is only an addition", () => {
    expect(lineDiff("a\nc", "a\nb\nc").map((l) => l.kind)).toEqual(["same", "add", "same"]);
  });

  it("UC-perm-3: Edit input becomes a diff with its path", () => {
    const d = diffOf({ name: "Edit", input: { file_path: "/x/a.rs", old_string: "let a = 1;", new_string: "let a = 2;" } });
    expect(d?.path).toBe("/x/a.rs");
    expect(d?.lines.map((l) => l.kind)).toEqual(["del", "add"]);
  });

  it("UC-perm-3: Write shows every line as added", () => {
    const d = diffOf({ name: "Write", input: { file_path: "/x/n.txt", content: "one\ntwo\n" } });
    expect(d?.lines).toEqual([
      { kind: "add", text: "one" },
      { kind: "add", text: "two" },
    ]);
  });

  it("UC-perm-3: MultiEdit joins its edits", () => {
    const d = diffOf({ name: "MultiEdit", input: { file_path: "/x/a", edits: [{ old_string: "a", new_string: "b" }, { old_string: "c", new_string: "d" }] } });
    expect(d?.lines.filter((l) => l.kind !== "same")).toHaveLength(4);
  });

  it("a Bash permission has no diff", () => {
    expect(diffOf({ name: "Bash", input: { command: "ls" } })).toBeNull();
  });
});
