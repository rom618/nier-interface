import { describe, expect, it } from "vitest";
import { CLEARED_MAX, createDrafts, recallList, returnedDraft } from "./drafts";

function memory() {
  const data: Record<string, string> = {};
  return { getItem: (k: string) => data[k] ?? null, setItem: (k: string, v: string) => void (data[k] = v) };
}

describe("drafts", () => {
  it("keeps one draft per conversation", () => {
    const d = createDrafts(null);
    d.set(1, "first");
    d.set(2, "second");
    expect(d.get(1)).toBe("first");
    expect(d.get(2)).toBe("second");
    expect(d.get(3)).toBe("");
    expect(d.get(null)).toBe("");
  });
  it("an emptied draft is forgotten", () => {
    const d = createDrafts(null);
    d.set(1, "x");
    d.set(1, "");
    expect(d.get(1)).toBe("");
  });
  it("survives a reload through storage, newlines included", () => {
    const s = memory();
    createDrafts(s).set(4, "a\nb");
    expect(createDrafts(s).get(4)).toBe("a\nb");
  });
  it("a broken storage value or a throwing storage does not break it", () => {
    const bad = { getItem: () => "{nope", setItem: () => { throw new Error("full"); } };
    const d = createDrafts(bad);
    d.set(1, "kept in memory");
    expect(d.get(1)).toBe("kept in memory");
  });
});

describe("draft recovery", () => {
  it("keeps cleared drafts per conversation, newest last, without repeats", () => {
    const d = createDrafts(null);
    d.pushCleared(1, "a");
    d.pushCleared(1, "b");
    d.pushCleared(1, "a");
    d.pushCleared(2, "other");
    expect(d.cleared(1)).toEqual(["b", "a"]);
    expect(d.cleared(2)).toEqual(["other"]);
  });
  it("the cleared ring holds the last 20 and ignores blanks", () => {
    const d = createDrafts(null);
    for (let i = 0; i < 25; i++) d.pushCleared(1, `t${i}`);
    d.pushCleared(1, "   ");
    expect(d.cleared(1)).toHaveLength(CLEARED_MAX);
    expect(d.cleared(1)[CLEARED_MAX - 1]).toBe("t24");
    expect(d.cleared(1)[0]).toBe("t5");
  });
  it("the recall list ends with the cleared drafts so Up reaches them first", () => {
    expect(recallList(["old", "sent"], ["lost"])).toEqual(["old", "sent", "lost"]);
    expect(recallList(["old", "sent"], ["sent"])).toEqual(["old", "sent"]);
  });
  it("a stashed text waits until it is taken, once", () => {
    const d = createDrafts(null);
    d.stash(1, "later");
    expect(d.stashed(1)).toBe("later");
    expect(d.stashed(2)).toBe("");
    expect(d.takeStash(1)).toBe("later");
    expect(d.takeStash(1)).toBe("");
  });
  it("cleared drafts and the stash survive a reload", () => {
    const s = memory();
    const a = createDrafts(s);
    a.pushCleared(3, "kept");
    a.stash(3, "aside");
    const b = createDrafts(s);
    expect(b.cleared(3)).toEqual(["kept"]);
    expect(b.stashed(3)).toBe("aside");
  });
  it("a returned text goes first and an existing draft is kept after it", () => {
    expect(returnedDraft("", "back")).toBe("back");
    expect(returnedDraft("  \n", "back")).toBe("back");
    expect(returnedDraft("mine", "back")).toBe("back\n\nmine");
  });
});
