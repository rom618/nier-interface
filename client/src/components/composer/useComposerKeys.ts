import { useEffect, useRef, useState, type KeyboardEvent, type RefObject } from "react";
import type { Held } from "../../api/types";
import { drafts } from "../../logic/drafts";
import { ctrlCAction, nextOccurrence } from "../../logic/keys";
import { takeBackTarget } from "../../logic/queue";
import { cycleMode, interrupt, openAgents, reopenClosedSlot, sendHeldNow, setModal, takeBackHeld } from "../../store/actions";
import { getState, set } from "../../store/store";
import type { Ac } from "./useAutocomplete";
import type { Draft } from "./useDraft";

export interface KeyEv {
  key: string;
  ctrl: boolean;
  meta: boolean;
  alt: boolean;
  shift: boolean;
  composing: boolean;
}

export interface KeyCtx {
  jumpArmed: boolean;
  canJump: boolean;
  asking: boolean;
  shell: boolean;
  hasThread: boolean;
  heldCount: number;
  working: boolean;
  boxEmpty: boolean;
  boxBlank: boolean;
  boxLen: number;
  selStart: number;
  selEnd: number;
  escapedNewline: boolean;
  ac: { type: Ac["type"]; mid: boolean; count: number } | null;
  hasAgents: boolean;
  canTakeBack: boolean;
  historyLen: number;
  histIdx: number;
}

type Flags = { prevent?: boolean; stop?: boolean };
export type Action = Flags &
  (
    | { t: "noop" }
    | { t: "jump-to"; key: string }
    | { t: "arm-jump" }
    | { t: "submit-now" }
    | { t: "send-held" }
    | { t: "clear" }
    | { t: "interrupt" }
    | { t: "stash" }
    | { t: "unstash" }
    | { t: "help" }
    | { t: "ac-move"; dir: 1 | -1 }
    | { t: "ac-pick" }
    | { t: "ac-submit" }
    | { t: "ac-close" }
    | { t: "newline" }
    | { t: "submit" }
    | { t: "cycle-mode" }
    | { t: "exit-shell" }
    | { t: "open-agents" }
    | { t: "take-back" }
    | { t: "hist-up" }
    | { t: "hist-down" }
    | { t: "undo" }
    | { t: "redo" }
    | { t: "kill-line" }
  );

type Rule = (e: KeyEv, c: KeyCtx) => Action | null;

const jumpRule: Rule = (e, c) => {
  if (!c.jumpArmed) return null;
  if (e.key.length === 1 && !e.ctrl && !e.meta && !e.alt) return { t: "jump-to", key: e.key, prevent: true };
  if (e.key === "Escape") return { t: "noop", prevent: true, stop: true };
  return null;
};

const modRule: Rule = (e, c) => {
  if (!(e.ctrl || e.meta) || e.alt) return null;
  const k = e.key.toLowerCase();
  if (e.key === "Enter" && !c.asking) {
    if (!c.boxBlank) return { t: "submit-now", prevent: true, stop: true };
    return { t: c.hasThread && c.heldCount > 0 ? "send-held" : "noop", prevent: true, stop: true };
  }
  if (k === "c") {
    const act = ctrlCAction({ hasSelection: c.selStart !== c.selEnd, boxEmpty: c.boxEmpty, working: c.working });
    if (act === "clear") return { t: "clear", prevent: true };
    if (act === "interrupt") return { t: "interrupt", prevent: true };
    return { t: "noop" };
  }
  if (k === "s") return { t: c.boxEmpty ? "unstash" : "stash", prevent: true, stop: true };
  if (e.key === "]" && c.canJump) return { t: "arm-jump", prevent: true };
  return null;
};

const helpRule: Rule = (e, c) =>
  e.key === "?" && c.boxEmpty && !c.shell && !e.ctrl && !e.meta && !e.alt ? { t: "help", prevent: true } : null;

const acRule: Rule = (e, c) => {
  if (!c.ac) return null;
  if (e.key === "ArrowDown" || e.key === "ArrowUp") return { t: "ac-move", dir: e.key === "ArrowDown" ? 1 : -1, prevent: true };
  if (e.key === "Tab" && !e.shift) return { t: "ac-pick", prevent: true };
  if (e.key === "Enter" && !e.shift) return { t: c.ac.type === "slash" && !c.ac.mid ? "ac-submit" : "ac-pick", prevent: true };
  if (e.key === "Escape") return { t: "ac-close", prevent: true, stop: true };
  return null;
};

const enterRule: Rule = (e, c) => {
  if (e.key === "Enter" && !e.shift && !e.composing) return { t: c.escapedNewline ? "newline" : "submit", prevent: true };
  if (e.key === "Tab" && e.shift) return { t: "cycle-mode", prevent: true };
  if (e.key === "Backspace" && c.shell && c.boxEmpty) return { t: "exit-shell" };
  return null;
};

const navRule: Rule = (e, c) => {
  if (e.key === "ArrowLeft" && c.boxEmpty && c.hasAgents) return { t: "open-agents", prevent: true };
  if (e.key === "ArrowUp" && c.hasThread && c.canTakeBack) return { t: "take-back", prevent: true };
  if (e.key === "ArrowUp" && c.selStart === 0 && c.historyLen > 0) return { t: "hist-up", prevent: true };
  if (e.key === "ArrowDown" && c.histIdx >= 0 && c.selStart === c.boxLen) return { t: "hist-down", prevent: true };
  return null;
};

const editRule: Rule = (e) => {
  if (!(e.ctrl || e.meta)) return null;
  const k = e.key.toLowerCase();
  if (!e.alt && (k === "z" || k === "y")) return { t: k === "y" || e.shift ? "redo" : "undo", prevent: true, stop: true };
  if (k === "k") return { t: "kill-line", prevent: true, stop: true };
  return null;
};

const RULES: Rule[] = [jumpRule, modRule, helpRule, acRule, enterRule, navRule, editRule];

export function composerKey(e: KeyEv, c: KeyCtx): Action | null {
  for (const rule of RULES) {
    const a = rule(e, c);
    if (a) return a;
  }
  return null;
}

interface Deps {
  ta: RefObject<HTMLTextAreaElement | null>;
  threadId: number | null;
  shell: boolean;
  canJump: boolean;
  asking: boolean;
  heldList: Held[];
  hasAgents: boolean;
  history: string[];
  ac: Ac | null;
  setAc: (ac: Ac | null) => void;
  pick: (i: number) => void;
  submit: (text: string, now?: boolean) => void;
  draft: Draft;
}

interface Handlers {
  d: Deps;
  recall: (idx: number) => void;
  threadId: number | null;
  arm: () => void;
}

function runAc(a: Action, h: Handlers, box: HTMLTextAreaElement): boolean {
  const { ac, setAc, pick, submit } = h.d;
  switch (a.t) {
    case "ac-move":
      if (ac) setAc({ ...ac, sel: (ac.sel + (a.dir === 1 ? 1 : ac.items.length - 1)) % ac.items.length });
      return true;
    case "ac-pick":
      if (ac) pick(ac.sel);
      return true;
    case "ac-submit":
      if (ac) {
        const it = ac.items[ac.sel];
        setAc(null);
        submit(it[0]);
      }
      return true;
    case "ac-close":
      setAc(null);
      return true;
    case "submit":
      submit(box.value);
      return true;
    case "submit-now":
      submit(box.value, true);
      return true;
    default:
      return false;
  }
}

function runText(a: Action, h: Handlers, box: HTMLTextAreaElement): boolean {
  const { setAc } = h.d;
  const { setValue, setStashed, caretNext, applyUndo } = h.d.draft;
  switch (a.t) {
    case "clear":
      drafts.pushCleared(h.threadId, box.value);
      setValue("");
      setAc(null);
      return true;
    case "stash":
      drafts.stash(h.threadId, box.value);
      setStashed(true);
      setValue("");
      setAc(null);
      return true;
    case "unstash": {
      const back = drafts.takeStash(h.threadId);
      if (back) {
        setStashed(false);
        setValue(back);
      }
      return true;
    }
    case "newline": {
      const at = box.selectionStart;
      caretNext.current = at;
      setValue(box.value.slice(0, at - 1) + "\n" + box.value.slice(at));
      return true;
    }
    case "undo":
    case "redo": {
      const redoing = a.t === "redo";
      if (applyUndo(redoing)) setAc(null);
      else if (!redoing) reopenClosedSlot();
      return true;
    }
    case "kill-line":
      setValue(box.value.slice(0, box.selectionStart));
      return true;
    default:
      return false;
  }
}

function runNav(a: Action, h: Handlers, box: HTMLTextAreaElement) {
  const { ta, history } = h.d;
  const { setValue, hist } = h.d.draft;
  switch (a.t) {
    case "jump-to": {
      const at = nextOccurrence(box.value, box.selectionStart, a.key);
      if (at !== null) box.setSelectionRange(at, at);
      return;
    }
    case "arm-jump":
      h.arm();
      return;
    case "send-held":
      if (h.threadId !== null) sendHeldNow(h.threadId);
      return;
    case "interrupt":
      interrupt();
      return;
    case "help":
      setModal("help");
      return;
    case "cycle-mode":
      cycleMode();
      return;
    case "exit-shell":
      set({ shell: false });
      return;
    case "open-agents":
      openAgents();
      return;
    case "take-back": {
      const text = h.threadId === null ? null : takeBackHeld(h.threadId);
      if (text !== null) {
        setValue(text);
        setTimeout(() => ta.current?.setSelectionRange(text.length, text.length), 0);
      }
      return;
    }
    case "hist-up": {
      const i = hist.current.idx < 0 ? history.length - 1 : Math.max(0, hist.current.idx - 1);
      hist.current.idx = i;
      h.recall(i);
      return;
    }
    case "hist-down":
      hist.current.idx++;
      if (hist.current.idx >= history.length) {
        hist.current.idx = -1;
        setValue("");
      } else h.recall(hist.current.idx);
      return;
    default:
  }
}

export function useComposerKeys(d: Deps) {
  const { ta, threadId, draft } = d;
  const { setValue, hist } = draft;
  const [jumpArmed, setJumpArmed] = useState(false);
  const jumpRef = useRef(false);

  useEffect(() => {
    jumpRef.current = false;
    setJumpArmed(false);
  }, [threadId]);

  const agentsWorking = () => {
    const s = getState();
    return threadId !== null && (!!s.activity[threadId]?.running || s.workers[threadId] === "working");
  };

  const recall = (idx: number) => {
    const v = d.history[idx] ?? "";
    if (v.startsWith("!")) {
      set({ shell: true });
      setValue(v.slice(1));
    } else setValue(v);
    setTimeout(() => ta.current?.setSelectionRange(0, 0), 0);
  };

  const contextOf = (box: HTMLTextAreaElement, armed: boolean): KeyCtx => {
    const at = box.selectionStart;
    return {
      jumpArmed: armed,
      canJump: d.canJump,
      asking: d.asking,
      shell: d.shell,
      hasThread: threadId !== null,
      heldCount: d.heldList.length,
      working: agentsWorking(),
      boxEmpty: !box.value,
      boxBlank: !box.value.trim(),
      boxLen: box.value.length,
      selStart: at,
      selEnd: box.selectionEnd,
      escapedNewline: at === box.selectionEnd && at > 0 && box.value[at - 1] === "\\",
      ac: d.ac ? { type: d.ac.type, mid: !!d.ac.mid, count: d.ac.items.length } : null,
      hasAgents: d.hasAgents,
      canTakeBack: takeBackTarget(d.heldList, box.value, at) !== null,
      historyLen: d.history.length,
      histIdx: hist.current.idx,
    };
  };

  const run = (a: Action, box: HTMLTextAreaElement) => {
    const arm = () => {
      jumpRef.current = true;
      setJumpArmed(true);
    };
    const h: Handlers = { d, recall, threadId, arm };
    if (runAc(a, h, box) || runText(a, h, box)) return;
    runNav(a, h, box);
  };

  const onKeyDown = (e: KeyboardEvent<HTMLTextAreaElement>) => {
    const box = e.currentTarget;
    const armed = jumpRef.current;
    if (armed) {
      jumpRef.current = false;
      setJumpArmed(false);
    }
    const ev: KeyEv = { key: e.key, ctrl: e.ctrlKey, meta: e.metaKey, alt: e.altKey, shift: e.shiftKey, composing: e.nativeEvent.isComposing };
    const a = composerKey(ev, contextOf(box, armed));
    if (!a) return;
    if (a.prevent) e.preventDefault();
    if (a.stop) e.stopPropagation();
    run(a, box);
  };

  return { onKeyDown, jumpArmed };
}
