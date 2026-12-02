import { describe, expect, it } from "vitest";
import { escAction, fuzzy, globalKeyAction, letterKeys, slotIndexFromCode } from "./keys";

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
    expect(globalKeyAction({ key: "3", code: "Digit3", altKey: true }, idle)?.type).toBe("slot");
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
  const typing = { ...chat, typing: true, inComposer: true };
  it("Alt+3 while typing switches to slot 3", () => {
    expect(globalKeyAction({ key: "3", code: "Digit3", altKey: true }, typing)).toEqual({ type: "slot", index: 2 });
  });
  it("Alt+Shift+3 switches to slot 13", () => {
    expect(globalKeyAction({ key: "#", code: "Digit3", altKey: true, shiftKey: true }, typing)).toEqual({ type: "slot", index: 12 });
  });
  it("Alt+digit switches with a modal open but not during triage", () => {
    expect(globalKeyAction({ key: "1", code: "Digit1", altKey: true }, { ...chat, modalOpen: true })).toEqual({ type: "slot", index: 0 });
    expect(globalKeyAction({ key: "1", code: "Digit1", altKey: true }, { ...chat, modalOpen: true, triage: true })).toBeNull();
  });
  it("Ctrl+3 places the open topic in slot 3", () => {
    expect(globalKeyAction({ key: "3", code: "Digit3", ctrlKey: true }, typing)).toEqual({ type: "placeSlot", index: 2 });
    expect(globalKeyAction({ key: "0", code: "Digit0", ctrlKey: true }, chat)).toEqual({ type: "placeSlot", index: 9 });
  });
  it("Ctrl+Shift+3 places in slot 13", () => {
    expect(globalKeyAction({ key: "#", code: "Digit3", ctrlKey: true, shiftKey: true }, typing)).toEqual({ type: "placeSlot", index: 12 });
  });
  it("Ctrl+digit does nothing in a modal or outside the chat", () => {
    expect(globalKeyAction({ key: "1", code: "Digit1", ctrlKey: true }, { ...chat, modalOpen: true })).toBeNull();
    expect(globalKeyAction({ key: "1", code: "Digit1", ctrlKey: true }, { ...chat, chatView: false })).toBeNull();
  });
  it("plain 3 while typing does nothing", () => {
    expect(globalKeyAction({ key: "3", code: "Digit3" }, typing)).toBeNull();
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

describe("escAction, first matching rule wins", () => {
  const base = { menuOpen: false, modalOpen: false, agentView: false, promptShown: false, working: false, shell: false, boxEmpty: true, doubleEsc: false };
  it.each([
    ["1 a menu is open: close it", { menuOpen: true, modalOpen: true, working: true }, "closeMenu"],
    ["2 a modal is open: close it", { modalOpen: true, agentView: true, working: true }, "closeModal"],
    ["3 an agent view is open: go back", { agentView: true, promptShown: true, working: true }, "back"],
    ["4 a prompt is shown: deny or clear the selection, even while working", { promptShown: true, working: true }, "denyPrompt"],
    ["5 working: interrupt, even with text in the box", { working: true, boxEmpty: false, shell: true }, "interrupt"],
    ["6 shell mode with an empty box: leave shell", { shell: true, doubleEsc: true }, "exitShell"],
    ["7 Esc Esc idle with text: clear the box", { doubleEsc: true, boxEmpty: false }, "clearDraft"],
    ["7b Esc Esc idle with text in shell mode: clear the box", { doubleEsc: true, boxEmpty: false, shell: true }, "clearDraft"],
    ["8 Esc Esc idle and empty: rewind", { doubleEsc: true }, "rewind"],
    ["9 anything else: blur", {}, "blur"],
    ["9b a single Esc with text idle: blur", { boxEmpty: false }, "blur"],
  ])("%s", (_name, ctx, want) => {
    expect(escAction({ ...base, ...ctx })).toBe(want);
  });
});
