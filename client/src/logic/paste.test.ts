import { describe, expect, it } from "vitest";
import { addPaste, collapses, expandPastes, hidePaste, labelAt, pasteLabel, pasteStates, showPaste } from "./paste";

const LONG = "a\nb\nc\nd\ne";

describe("pasted text", () => {
  it("collapses only long pastes", () => {
    expect(collapses("one line")).toBe(false);
    expect(collapses("a\nb\nc")).toBe(false);
    expect(collapses(LONG)).toBe(true);
    expect(collapses("x".repeat(801))).toBe(true);
  });

  it("numbers labels after the ones in the box and the store, with the line count", () => {
    expect(pasteLabel(LONG, "", {})).toBe("[Pasted text #1 +5 lines]");
    expect(pasteLabel(LONG, "see [Pasted text #2 +9 lines]", {})).toBe("[Pasted text #3 +5 lines]");
    expect(pasteLabel("x".repeat(900), "", { "[Pasted text #4 +2 lines]": "a\nb" })).toBe("[Pasted text #5]");
  });

  it("expands labels on send and leaves unknown ones", () => {
    const p = { "[Pasted text #1 +5 lines]": LONG };
    expect(expandPastes("look [Pasted text #1 +5 lines] and [Pasted text #9]", p)).toBe(`look ${LONG} and [Pasted text #9]`);
  });

  it("shows and hides a paste in place", () => {
    const label = "[Pasted text #1 +5 lines]";
    const p = { [label]: LONG };
    const shown = showPaste(`before ${label} after`, label, p);
    expect(shown).toBe(`before ${LONG} after`);
    expect(pasteStates(shown, p)).toEqual([{ label, lines: 5, shown: true }]);
    expect(hidePaste(shown, label, p)).toBe(`before ${label} after`);
    expect(pasteStates(`x ${label}`, p)).toEqual([{ label, lines: 5, shown: false }]);
    expect(pasteStates("gone", p)).toEqual([]);
  });

  it("finds the label under the caret", () => {
    const label = "[Pasted text #1 +5 lines]";
    const v = `ab ${label} cd`;
    expect(labelAt(v, 5, { [label]: LONG })).toBe(label);
    expect(labelAt(v, 1, { [label]: LONG })).toBeNull();
    expect(labelAt(v, 5, {})).toBeNull();
  });

  it("keeps the 20 newest pastes", () => {
    let p = {};
    for (let i = 1; i <= 22; i++) p = addPaste(p, `[Pasted text #${i}]`, String(i));
    expect(Object.keys(p)).toHaveLength(20);
    expect(p).not.toHaveProperty("[Pasted text #1]");
    expect(p).toHaveProperty("[Pasted text #22]");
  });
});
