import { describe, expect, it } from "vitest";
import {
  ctrlCAction,
  escAction,
  fuzzy,
  globalKeyAction,
  isUltrathink,
  jumpIndex,
  letterKeys,
  nextOccurrence,
  slashToken,
  slotIndexFromCode,
  typesIntoComposer,
} from "./keys";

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
  it("switches slots with Alt only, a plain digit is a character", () => {
    expect(globalKeyAction({ key: "3", code: "Digit3" }, idle)).toBeNull();
    expect(globalKeyAction({ key: "!", code: "Digit1", shiftKey: true }, idle)).toBeNull();
    expect(globalKeyAction({ key: "3", code: "Digit3", altKey: true }, idle)).toEqual({ type: "slot", index: 2 });
    for (const key of ["2", "é", "@", "\u00e9", "Dead", "\u2122"])
      expect(globalKeyAction({ key, code: "Digit2", altKey: true }, idle)).toEqual({ type: "slot", index: 1 });
    for (const key of ["2", "É", "@", "Dead"])
      expect(globalKeyAction({ key, code: "Digit2", altKey: true, shiftKey: true }, idle)).toEqual({ type: "slot", index: 11 });
    expect(globalKeyAction({ key: "5", code: "Numpad5", altKey: true }, idle)).toEqual({ type: "slot", index: 4 });
    expect(globalKeyAction({ key: "2", code: "", altKey: true }, idle)).toEqual({ type: "slot", index: 1 });
    expect(globalKeyAction({ key: "é", code: "KeyE", altKey: true }, idle)).toBeNull();
  });
});

describe("typing anywhere goes to the composer", () => {
  const out = { typing: false, overlay: false, onButton: false, boxEmpty: true };
  it("takes printable characters, digits, dead keys and Ctrl+V typed outside a field", () => {
    for (const key of ["a", "T", "3", "é", "!", "/", "@", "€"]) expect(typesIntoComposer({ key }, out)).toBe(true);
    expect(typesIntoComposer({ key: "Dead" }, out)).toBe(true);
    expect(typesIntoComposer({ key: " " }, out)).toBe(true);
    expect(typesIntoComposer({ key: "v", ctrlKey: true }, out)).toBe(true);
    expect(typesIntoComposer({ key: "V", ctrlKey: true, shiftKey: true }, out)).toBe(true);
  });
  it("leaves another field, a window or menu, and named and modified keys alone", () => {
    expect(typesIntoComposer({ key: "a" }, { ...out, typing: true })).toBe(false);
    expect(typesIntoComposer({ key: "a" }, { ...out, overlay: true })).toBe(false);
    expect(typesIntoComposer({ key: "v", ctrlKey: true }, { ...out, typing: true })).toBe(false);
    for (const key of ["Enter", "Escape", "Tab", "ArrowLeft", "F5", "Backspace", "Shift", "Alt", "AltGraph"]) expect(typesIntoComposer({ key }, out)).toBe(false);
    expect(typesIntoComposer({ key: "3", code: "Digit3", altKey: true }, out)).toBe(false);
    expect(typesIntoComposer({ key: "k", ctrlKey: true }, out)).toBe(false);
    expect(typesIntoComposer({ key: "c", metaKey: true }, out)).toBe(false);
  });
  it("keeps Space for a focused button and ? as help while the box is empty", () => {
    expect(typesIntoComposer({ key: " " }, { ...out, onButton: true })).toBe(false);
    expect(typesIntoComposer({ key: "?" }, out)).toBe(false);
    expect(typesIntoComposer({ key: "?" }, { ...out, boxEmpty: false })).toBe(true);
  });
});

describe("global keys", () => {
  it("Ctrl K opens the switcher, but kills a line in the composer", () => {
    expect(globalKeyAction({ key: "k", ctrlKey: true }, idle)).toEqual({ type: "switcher" });
    expect(globalKeyAction({ key: "k", ctrlKey: true }, { ...idle, inComposer: true, typing: true })).toEqual({
      type: "killLine",
    });
  });
  it("maps Ctrl O, R, F, B and Alt T", () => {
    expect(globalKeyAction({ key: "o", ctrlKey: true }, idle)?.type).toBe("detail");
    expect(globalKeyAction({ key: "r", ctrlKey: true }, idle)?.type).toBe("history");
    expect(globalKeyAction({ key: "f", ctrlKey: true }, idle)?.type).toBe("find");
    expect(globalKeyAction({ key: "t", ctrlKey: true }, idle)).toBeNull();
    expect(globalKeyAction({ key: "t", code: "KeyT", altKey: true }, idle)?.type).toBe("tasks");
    expect(globalKeyAction({ key: "t", code: "KeyT", altKey: true }, { ...idle, typing: true, inComposer: true })?.type).toBe("tasks");
    expect(globalKeyAction({ key: "t", code: "KeyT", altKey: true }, { ...idle, modalOpen: true })).toBeNull();
    expect(globalKeyAction({ key: "b", ctrlKey: true }, idle)?.type).toBe("background");
  });
  it("maps plain letters outside inputs", () => {
    expect(globalKeyAction({ key: "t" }, idle)?.type).toBe("triage");
    expect(globalKeyAction({ key: "g" }, idle)?.type).toBe("switcher");
    expect(globalKeyAction({ key: "?" }, idle)?.type).toBe("help");
    expect(globalKeyAction({ key: "t" }, { ...idle, typing: true })).toBeNull();
  });
  it("UC-chat-3: c opens Chat outside inputs and Alt+C opens it anywhere but over a modal", () => {
    expect(globalKeyAction({ key: "c", code: "KeyC" }, idle)?.type).toBe("chat");
    expect(globalKeyAction({ key: "c", code: "KeyC" }, { ...idle, typing: true })).toBeNull();
    expect(globalKeyAction({ key: "c", code: "KeyC" }, { ...idle, modalOpen: true })).toBeNull();
    expect(globalKeyAction({ key: "c", code: "KeyC", altKey: true }, { ...idle, typing: true, inComposer: true })?.type).toBe("chat");
    expect(globalKeyAction({ key: "c", code: "KeyC", altKey: true }, { ...idle, modalOpen: true })).toBeNull();
    expect(globalKeyAction({ key: "c", code: "KeyC", ctrlKey: true }, idle)).toBeNull();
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
    expect(globalKeyAction({ key: "x", code: "KeyX", altKey: true }, chat)).toBeNull();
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
    expect(fuzzy("rbt", "rabbit")).not.toBeNull();
    expect(fuzzy("zz", "rabbit")).toBeNull();
    expect(fuzzy("rabbit", "rabbit")).not.toBeNull();
    expect(fuzzy("rab", "rabbit")!).toBeLessThan(fuzzy("rbt", "rabbit")!);
  });
});

describe("escAction, first matching rule wins", () => {
  const base = { menuOpen: false, modalOpen: false, agentView: false, promptShown: false, inBox: false, working: false, shell: false, boxEmpty: true, doubleEsc: false };
  it.each([
    ["1 a menu is open: close it", { menuOpen: true, modalOpen: true, working: true }, "closeMenu"],
    ["2 a modal is open: close it", { modalOpen: true, agentView: true, working: true }, "closeModal"],
    ["3 an agent view is open: go back", { agentView: true, promptShown: true, working: true }, "back"],
    ["4 a prompt is shown: deny or clear the selection, even while working", { promptShown: true, working: true }, "denyPrompt"],
    ["4b a prompt is shown and the box has the focus: Esc never refuses it, it only leaves the box", { promptShown: true, inBox: true, working: true, boxEmpty: false }, "blur"],
    ["4c a prompt is shown, shell mode in the box: leave shell", { promptShown: true, inBox: true, shell: true }, "exitShell"],
    ["5 shell mode: leave shell, never interrupt, even with text or while working", { shell: true, working: true, boxEmpty: false, doubleEsc: true }, "exitShell"],
    ["6 working: interrupt, even with text in the box", { working: true, boxEmpty: false }, "interrupt"],
    ["7 Esc Esc idle with text: clear the box", { doubleEsc: true, boxEmpty: false }, "clearDraft"],
    ["8 Esc Esc idle and empty: rewind", { doubleEsc: true }, "rewind"],
    ["9 anything else: blur", {}, "blur"],
    ["9b a single Esc with text idle: blur", { boxEmpty: false }, "blur"],
  ])("%s", (_name, ctx, want) => {
    expect(escAction({ ...base, ...ctx })).toBe(want);
  });
});

describe("composer keys", () => {
  it("Ctrl C with a selection copies, with text clears, empty and working interrupts, empty and idle does nothing", () => {
    expect(ctrlCAction({ hasSelection: true, boxEmpty: false, working: true })).toBe("copy");
    expect(ctrlCAction({ hasSelection: false, boxEmpty: false, working: true })).toBe("clear");
    expect(ctrlCAction({ hasSelection: false, boxEmpty: true, working: true })).toBe("interrupt");
    expect(ctrlCAction({ hasSelection: false, boxEmpty: true, working: false })).toBe("none");
  });
  it("Alt Up and Alt Down jump between your messages only outside the box", () => {
    expect(globalKeyAction({ key: "ArrowUp", altKey: true }, idle)).toEqual({ type: "jump", dir: -1 });
    expect(globalKeyAction({ key: "ArrowDown", altKey: true }, idle)).toEqual({ type: "jump", dir: 1 });
    expect(globalKeyAction({ key: "ArrowUp", altKey: true }, { ...idle, typing: true, inComposer: true })).toBeNull();
  });
  it("a jump goes to the previous or next message by position and stops at the ends", () => {
    const tops = [0, 100, 300];
    expect(jumpIndex(tops, 300, -1)).toBe(1);
    expect(jumpIndex(tops, 150, -1)).toBe(1);
    expect(jumpIndex(tops, 0, -1)).toBe(0);
    expect(jumpIndex(tops, 100, 1)).toBe(2);
    expect(jumpIndex(tops, 300, 1)).toBeNull();
    expect(jumpIndex([], 0, 1)).toBeNull();
  });
  it("Ctrl ] then a character finds the next occurrence after the caret", () => {
    expect(nextOccurrence("hello world", 0, "o")).toBe(4);
    expect(nextOccurrence("hello world", 4, "o")).toBe(7);
    expect(nextOccurrence("hello world", 7, "o")).toBeNull();
  });
  it("a slash after a space starts a command token, a slash inside a word does not", () => {
    expect(slashToken("/mo", 3)).toEqual({ from: 0, query: "mo", atStart: true });
    expect(slashToken("please /co", 10)).toEqual({ from: 7, query: "co", atStart: false });
    expect(slashToken("and/or", 6)).toBeNull();
    expect(slashToken("see src/app", 11)).toBeNull();
  });
  it("ultrathink is recognised as a whole word, in any case", () => {
    expect(isUltrathink("please ULTRATHINK about it")).toBe(true);
    expect(isUltrathink("ultrathinking")).toBe(false);
  });
});

describe("meta key", () => {
  it("UC-model-3: Alt+P opens the model menu from anywhere in the chat view, also while typing", () => {
    expect(globalKeyAction({ key: "p", code: "KeyP", altKey: true }, idle)?.type).toBe("meta");
    expect(globalKeyAction({ key: "p", code: "KeyP", altKey: true }, { ...idle, typing: true, inComposer: true })?.type).toBe("meta");
    expect(globalKeyAction({ key: "p", code: "KeyP", altKey: true }, { ...idle, chatView: false })).toBeNull();
    expect(globalKeyAction({ key: "p", code: "KeyP" }, idle)).toBeNull();
  });
});
