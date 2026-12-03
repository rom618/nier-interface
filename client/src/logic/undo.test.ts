import { describe, expect, it } from "vitest";
import { newStack, record, redo, undo } from "./undo";

describe("composer undo", () => {
  it("undoes a paste in one step and redoes it", () => {
    const s = newStack();
    record(s, "", "hello", 0, false);
    record(s, "hello", "hello WRONG PASTE", 5000, true);
    expect(undo(s, "hello WRONG PASTE")).toBe("hello");
    expect(redo(s, "hello")).toBe("hello WRONG PASTE");
    expect(undo(s, "hello WRONG PASTE")).toBe("hello");
    expect(undo(s, "hello")).toBe("");
    expect(undo(s, "")).toBeNull();
  });
  it("groups quick typing into one step and splits after a pause", () => {
    const s = newStack();
    let v = "";
    for (const [i, ch] of [..."abc"].entries()) {
      record(s, v, v + ch, i * 100, true);
      v += ch;
    }
    for (const [i, ch] of [..."def"].entries()) {
      record(s, v, v + ch, 5000 + i * 100, true);
      v += ch;
    }
    expect(undo(s, v)).toBe("abc");
    expect(undo(s, "abc")).toBe("");
  });
  it("brings back text that was sent or cleared, and a new edit drops the redo branch", () => {
    const s = newStack();
    record(s, "sent message", "", 0, false);
    expect(undo(s, "")).toBe("sent message");
    record(s, "sent message", "sent message!", 10, true);
    expect(redo(s, "sent message!")).toBeNull();
  });
});
