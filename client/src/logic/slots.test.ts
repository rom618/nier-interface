import { describe, expect, it } from "vitest";
import { emptySlots, ensureSlot, moveToFree, normalize, overflowCount, pin, swap, unpin } from "./slots";

describe("slot assignment", () => {
  it("starts with 20 empty slots", () => {
    expect(emptySlots()).toHaveLength(20);
    expect(normalize([1, 2])).toHaveLength(20);
  });
  it("puts a new blocked topic into the first free slot", () => {
    const s = ensureSlot([1, null, 3, ...Array(17).fill(null)], 9);
    expect(s[1]).toBe(9);
  });
  it("is sticky: a topic that has a slot keeps it", () => {
    const s = [1, 2, 3, ...Array(17).fill(null)];
    expect(ensureSlot(s, 2)).toBe(s);
  });
  it("leaves slots untouched when none is free", () => {
    const s = Array.from({ length: 20 }, (_, i) => i + 1);
    expect(ensureSlot(s, 99)).toBe(s);
    expect(overflowCount(s, 3)).toBe(3);
    expect(overflowCount(emptySlots(), 3)).toBe(0);
  });
  it("pins, unpins and moves", () => {
    let s = emptySlots();
    s = pin(s, 5);
    expect(s[0]).toBe(5);
    s = pin(s, 6);
    s = unpin(s, 0);
    expect(s[0]).toBeNull();
    s = moveToFree(s, 6);
    expect(s[0]).toBe(6);
    expect(s[1]).toBeNull();
  });
  it("swaps two slots", () => {
    const s = swap([1, 2, ...Array(18).fill(null)], 0, 5);
    expect(s[0]).toBeNull();
    expect(s[5]).toBe(1);
  });
});
