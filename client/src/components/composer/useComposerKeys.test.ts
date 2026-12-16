import { describe, expect, it } from "vitest";
import { type KeyCtx, type KeyEv, composerKey } from "./useComposerKeys";

const ctx: KeyCtx = {
  jumpArmed: false,
  canJump: true,
  asking: false,
  shell: false,
  hasThread: true,
  heldCount: 0,
  working: false,
  boxEmpty: false,
  boxBlank: false,
  boxLen: 5,
  selStart: 5,
  selEnd: 5,
  escapedNewline: false,
  ac: null,
  hasAgents: false,
  canTakeBack: false,
  historyLen: 0,
  histIdx: -1,
};

const ev = (key: string, mods: Partial<KeyEv> = {}): KeyEv => ({ key, ctrl: false, meta: false, alt: false, shift: false, composing: false, ...mods });

type Row = [string, KeyEv, Partial<KeyCtx>, unknown];

const rows: Row[] = [
  ["Enter submits", ev("Enter"), {}, { t: "submit", prevent: true }],
  ["Enter while composing is left alone", ev("Enter", { composing: true }), {}, null],
  ["Shift+Enter is a plain newline", ev("Enter", { shift: true }), {}, null],
  ["Enter after a backslash makes a newline", ev("Enter"), { escapedNewline: true }, { t: "newline", prevent: true }],
  ["Ctrl+Enter sends now", ev("Enter", { ctrl: true }), {}, { t: "submit-now", prevent: true, stop: true }],
  ["Meta+Enter sends now", ev("Enter", { meta: true }), {}, { t: "submit-now", prevent: true, stop: true }],
  ["Ctrl+Enter on a blank box sends the held message", ev("Enter", { ctrl: true }), { boxBlank: true, heldCount: 2 }, { t: "send-held", prevent: true, stop: true }],
  ["Ctrl+Enter on a blank box with nothing held does nothing", ev("Enter", { ctrl: true }), { boxBlank: true }, { t: "noop", prevent: true, stop: true }],
  ["Ctrl+Enter while a prompt asks falls through to submit", ev("Enter", { ctrl: true }), { asking: true }, { t: "submit", prevent: true }],
  ["Ctrl+C with text clears", ev("c", { ctrl: true }), {}, { t: "clear", prevent: true }],
  ["Ctrl+C on an empty box while working interrupts", ev("c", { ctrl: true }), { boxEmpty: true, working: true }, { t: "interrupt", prevent: true }],
  ["Ctrl+C with a selection is left to the browser", ev("c", { ctrl: true }), { selStart: 0, selEnd: 3 }, { t: "noop" }],
  ["Ctrl+S with text stashes", ev("s", { ctrl: true }), {}, { t: "stash", prevent: true, stop: true }],
  ["Ctrl+S on an empty box restores", ev("s", { ctrl: true }), { boxEmpty: true }, { t: "unstash", prevent: true, stop: true }],
  ["Ctrl+] arms the jump", ev("]", { ctrl: true }), {}, { t: "arm-jump", prevent: true }],
  ["Ctrl+] without the jump capability does nothing", ev("]", { ctrl: true }), { canJump: false }, null],
  ["armed jump takes a character", ev("x"), { jumpArmed: true }, { t: "jump-to", key: "x", prevent: true }],
  ["armed jump swallows Escape", ev("Escape"), { jumpArmed: true }, { t: "noop", prevent: true, stop: true }],
  ["armed jump lets other keys through", ev("Enter"), { jumpArmed: true }, { t: "submit", prevent: true }],
  ["? on an empty box opens help", ev("?"), { boxEmpty: true }, { t: "help", prevent: true }],
  ["? in shell mode types", ev("?"), { boxEmpty: true, shell: true }, null],
  ["? in a non-empty box types", ev("?"), {}, null],
  ["Down in the menu moves", ev("ArrowDown"), { ac: { type: "slash", mid: false, count: 3 } }, { t: "ac-move", dir: 1, prevent: true }],
  ["Up in the menu moves back", ev("ArrowUp"), { ac: { type: "slash", mid: false, count: 3 } }, { t: "ac-move", dir: -1, prevent: true }],
  ["Tab in the menu picks", ev("Tab"), { ac: { type: "file", mid: false, count: 1 } }, { t: "ac-pick", prevent: true }],
  ["Enter on a leading slash entry sends it", ev("Enter"), { ac: { type: "slash", mid: false, count: 1 } }, { t: "ac-submit", prevent: true }],
  ["Enter on a mid-text slash entry picks it", ev("Enter"), { ac: { type: "slash", mid: true, count: 1 } }, { t: "ac-pick", prevent: true }],
  ["Enter on a file entry picks it", ev("Enter"), { ac: { type: "file", mid: false, count: 1 } }, { t: "ac-pick", prevent: true }],
  ["Escape closes the menu", ev("Escape"), { ac: { type: "file", mid: false, count: 1 } }, { t: "ac-close", prevent: true, stop: true }],
  ["Shift+Tab cycles the mode", ev("Tab", { shift: true }), {}, { t: "cycle-mode", prevent: true }],
  ["Backspace on an empty shell box leaves shell", ev("Backspace"), { shell: true, boxEmpty: true }, { t: "exit-shell" }],
  ["Backspace on an empty plain box is left alone", ev("Backspace"), { boxEmpty: true }, null],
  ["Left on an empty box opens the agents", ev("ArrowLeft"), { boxEmpty: true, hasAgents: true }, { t: "open-agents", prevent: true }],
  ["Left without agents moves the caret", ev("ArrowLeft"), { boxEmpty: true }, null],
  ["Up takes back the held message", ev("ArrowUp"), { canTakeBack: true, selStart: 0 }, { t: "take-back", prevent: true }],
  ["Up at the start recalls history", ev("ArrowUp"), { selStart: 0, historyLen: 2 }, { t: "hist-up", prevent: true }],
  ["Up not at the start moves the caret", ev("ArrowUp"), { historyLen: 2 }, null],
  ["Down at the end walks history forward", ev("ArrowDown"), { histIdx: 0 }, { t: "hist-down", prevent: true }],
  ["Down outside history is left alone", ev("ArrowDown"), {}, null],
  ["Ctrl+Z undoes", ev("z", { ctrl: true }), {}, { t: "undo", prevent: true, stop: true }],
  ["Ctrl+Shift+Z redoes", ev("z", { ctrl: true, shift: true }), {}, { t: "redo", prevent: true, stop: true }],
  ["Ctrl+Y redoes", ev("y", { ctrl: true }), {}, { t: "redo", prevent: true, stop: true }],
  ["Ctrl+K kills to the end of the line", ev("k", { ctrl: true }), {}, { t: "kill-line", prevent: true, stop: true }],
  ["a plain letter is left alone", ev("a"), {}, null],
];

describe("composerKey", () => {
  it.each(rows)("%s", (_name, e, over, want) => {
    expect(composerKey(e, { ...ctx, ...over })).toEqual(want);
  });
});
