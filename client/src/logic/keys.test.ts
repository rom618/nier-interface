import { describe, expect, it } from "vitest";
import { fuzzy, globalKeyAction, letterKeys, slotIndexFromCode } from "./keys";

const idle = { typing: false, inComposer: false, modalOpen: false, chatView: true };

describe("slot keys", () => {
  it("maps digits 1-9 to slots 1-9 and 0 to slot 10", () => {
    expect(slotIndexFromCode("Digit1", false)).toBe(0);
    expect(slotIndexFromCode("Digit9", false)).toBe(8);
    expect(slotIndexFromCode("Digit0", false)).toBe(9);
  });
  it("shift moves to slots 11-20", () => {
    expect(slotIndexFromCode("Digit1", true)).toBe(10);
    expect(slotIndexFromCode("Digit0", true)).toBe(19);
  });
  it("ignores non-digit codes", () => {
    expect(slotIndexFromCode("KeyA", false)).toBeNull();
  });
  it("switches slots outside the composer only", () => {
    expect(globalKeyAction({ key: "3", code: "Digit3" }, idle)).toEqual({ type: "slot", index: 2 });
    expect(globalKeyAction({ key: "3", code: "Digit3" }, { ...idle, typing: true })).toBeNull();
    expect(globalKeyAction({ key: "3", code: "Digit3" }, { ...idle, modalOpen: true })).toBeNull();
    expect(globalKeyAction({ key: "3", code: "Digit3", altKey: true }, idle)?.type).toBe("placeSlot");
  });
});

describe("global keys", () => {
  it("Ctrl K opens the switcher, but kills a line in the composer", () => {
    expect(globalKeyAction({ key: "k", ctrlKey: true }, idle)).toEqual({ type: "switcher" });
    expect(globalKeyAction({ key: "k", ctrlKey: true }, { ...idle, inComposer: true, typing: true })).toEqual({
      type: "killLine",
    });
  });
  it("maps Ctrl O, F, T, B", () => {
    expect(globalKeyAction({ key: "o", ctrlKey: true }, idle)?.type).toBe("detail");
    expect(globalKeyAction({ key: "f", ctrlKey: true }, idle)?.type).toBe("history");
    expect(globalKeyAction({ key: "t", ctrlKey: true }, idle)?.type).toBe("tasks");
    expect(globalKeyAction({ key: "b", ctrlKey: true }, idle)?.type).toBe("background");
  });
  it("maps plain letters outside inputs", () => {
    expect(globalKeyAction({ key: "t" }, idle)?.type).toBe("triage");
    expect(globalKeyAction({ key: "g" }, idle)?.type).toBe("switcher");
    expect(globalKeyAction({ key: "?" }, idle)?.type).toBe("help");
    expect(globalKeyAction({ key: "t" }, { ...idle, typing: true })).toBeNull();
  });
});

describe("slot placement keys", () => {
  const chat = { typing: false, inComposer: false, modalOpen: false, chatView: true };
  it("Alt digit places the open topic in slots 1-10, Alt Shift digit in 11-20", () => {
    expect(globalKeyAction({ key: "3", code: "Digit3", altKey: true }, chat)).toEqual({ type: "placeSlot", index: 2 });
    expect(globalKeyAction({ key: "0", code: "Digit0", altKey: true }, chat)).toEqual({ type: "placeSlot", index: 9 });
    expect(globalKeyAction({ key: "#", code: "Digit3", altKey: true, shiftKey: true }, chat)).toEqual({ type: "placeSlot", index: 12 });
  });
  it("works in the composer, but not in a modal or outside the chat", () => {
    expect(globalKeyAction({ key: "1", code: "Digit1", altKey: true }, { ...chat, typing: true, inComposer: true })?.type).toBe("placeSlot");
    expect(globalKeyAction({ key: "1", code: "Digit1", altKey: true }, { ...chat, modalOpen: true })).toBeNull();
    expect(globalKeyAction({ key: "1", code: "Digit1", altKey: true }, { ...chat, chatView: false })).toBeNull();
  });
  it("Alt with a non-digit stays free", () => {
    expect(globalKeyAction({ key: "t", code: "KeyT", altKey: true }, chat)).toBeNull();
  });
});

describe("letter keys", () => {
  it("picks the first unused letter and never r", () => {
    expect(letterKeys(["Allow", "Allow always", "Deny"])).toEqual(["a", "l", "d"]);
    expect(letterKeys(["Run"])).toEqual(["u"]);
    expect(letterKeys(["Yes", "No"])).toEqual(["y", "n"]);
  });
});

describe("fuzzy", () => {
  it("matches subsequences and prefers substrings", () => {
    expect(fuzzy("rbt", "roberta")).not.toBeNull();
    expect(fuzzy("zz", "roberta")).toBeNull();
    expect(fuzzy("roberta", "roberta")).not.toBeNull();
    expect(fuzzy("rob", "roberta")!).toBeLessThan(fuzzy("rbt", "roberta")!);
  });
});
