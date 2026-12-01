import { describe, expect, it } from "vitest";
import { createDrafts } from "./drafts";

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
