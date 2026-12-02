import { describe, expect, it } from "vitest";
import { takeBackTarget, withHeld, withoutHeld } from "./queue";

const a = { id: 1, text: "first", created: 1 };
const b = { id: 2, text: "second", created: 2 };

describe("queue", () => {
  it("takeBackTarget picks the last held message only in an empty box at caret 0", () => {
    expect(takeBackTarget([a, b], "", 0)).toEqual(b);
    expect(takeBackTarget([a, b], "x", 0)).toBeNull();
    expect(takeBackTarget([a, b], "", 1)).toBeNull();
    expect(takeBackTarget([], "", 0)).toBeNull();
  });

  it("withHeld never adds the same id twice and withoutHeld removes one", () => {
    expect(withHeld([a], a)).toEqual([a]);
    expect(withHeld([a], b)).toEqual([a, b]);
    expect(withoutHeld([a, b], 1)).toEqual([b]);
  });
});
