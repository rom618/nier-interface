import { describe, expect, it } from "vitest";
import { emptySlots, ensureSlot, moveToFree, normalize, overflowCount, pin, place, reopenIndex, swap, unpin } from "./slots";

describe("reopen a closed slot", () => {
  it("goes back to its old slot when free", () => {
    expect(reopenIndex(emptySlots(), 7, 4)).toBe(4);
  });
  it("takes the first free slot when the old one is taken", () => {
    const s = emptySlots();
    s[4] = 9;
    expect(reopenIndex(s, 7, 4)).toBe(0);
  });
  it("keeps the slot the topic already has", () => {
    const s = emptySlots();
    s[2] = 7;
    expect(reopenIndex(s, 7, 4)).toBe(2);
  });
  it("returns -1 when all slots are full", () => {
    const s = emptySlots().map((_, i) => i + 100);
    expect(reopenIndex(s, 7, 4)).toBe(-1);
  });
});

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

describe("place", () => {
  const base = [1, 2, 3, ...Array(17).fill(null)];
  it("moves a slotted topic into an empty slot and frees its old one", () => {
    const s = place(base, 2, 12);
    expect(s[12]).toBe(2);
    expect(s[1]).toBeNull();
  });
  it("swaps with the topic that sits in the target slot", () => {
    const s = place(base, 1, 2);
    expect([s[0], s[2]]).toEqual([3, 1]);
  });
  it("puts an unslotted topic into the target and drops the displaced one", () => {
    const s = place(base, 9, 0);
    expect(s[0]).toBe(9);
    expect(s).not.toContain(1);
  });
  it("leaves the slots alone when the topic already sits there or the index is out of range", () => {
    expect(place(base, 1, 0)).toBe(base);
    expect(place(base, 1, 25)).toBe(base);
  });
});
