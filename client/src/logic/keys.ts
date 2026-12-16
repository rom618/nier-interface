export interface KeyLike {
  key: string;
  code?: string;
  ctrlKey?: boolean;
  metaKey?: boolean;
  altKey?: boolean;
  shiftKey?: boolean;
}

export interface KeyContext {
  typing: boolean;
  inComposer: boolean;
  modalOpen: boolean;
  chatView: boolean;
  triage?: boolean;
}

export type GlobalAction =
  | { type: "slot"; index: number }
  | { type: "placeSlot"; index: number }
  | { type: "switcher" }
  | { type: "detail" }
  | { type: "history" }
  | { type: "find" }
  | { type: "jump"; dir: -1 | 1 }
  | { type: "tasks" }
  | { type: "meta" }
  | { type: "chat" }
  | { type: "background" }
  | { type: "triage" }
  | { type: "help" }
  | { type: "agents" }
  | { type: "killLine" }
  | { type: "reopenSlot" };

export interface EscContext {
  menuOpen: boolean;
  modalOpen: boolean;
  agentView: boolean;
  promptShown: boolean;
  inBox: boolean;
  working: boolean;
  shell: boolean;
  boxEmpty: boolean;
  doubleEsc: boolean;
}

export type EscAction = "closeMenu" | "closeModal" | "back" | "denyPrompt" | "interrupt" | "exitShell" | "clearDraft" | "rewind" | "blur";

export function escAction(c: EscContext): EscAction {
  if (c.menuOpen) return "closeMenu";
  if (c.modalOpen) return "closeModal";
  if (c.agentView) return "back";
  if (c.promptShown) {
    if (!c.inBox) return "denyPrompt";
    return c.shell ? "exitShell" : "blur";
  }
  if (c.shell) return "exitShell";
  if (c.working) return "interrupt";
  if (c.doubleEsc) return c.boxEmpty ? "rewind" : "clearDraft";
  return "blur";
}

export type CtrlCAction = "copy" | "clear" | "interrupt" | "none";

export function ctrlCAction(c: { hasSelection: boolean; boxEmpty: boolean; working: boolean }): CtrlCAction {
  if (c.hasSelection) return "copy";
  if (!c.boxEmpty) return "clear";
  return c.working ? "interrupt" : "none";
}

export function jumpIndex(tops: number[], from: number, dir: -1 | 1): number | null {
  if (!tops.length) return null;
  if (dir < 0) {
    for (let i = tops.length - 1; i >= 0; i--) if (tops[i] < from - 2) return i;
    return 0;
  }
  for (let i = 0; i < tops.length; i++) if (tops[i] > from + 2) return i;
  return null;
}

export function nextOccurrence(text: string, caret: number, ch: string): number | null {
  const i = text.indexOf(ch, caret + 1);
  return i < 0 ? null : i;
}

export interface SlashToken {
  from: number;
  query: string;
  atStart: boolean;
}

export function slashToken(text: string, caret: number): SlashToken | null {
  const before = text.slice(0, caret);
  const m = /(^|\s)\/(\S*)$/.exec(before);
  if (!m) return null;
  const from = before.length - m[2].length - 1;
  return { from, query: m[2], atStart: from === 0 };
}

export function isUltrathink(text: string): boolean {
  return /\bultrathink\b/i.test(text);
}

export function slotIndexFromCode(code: string | undefined, shift: boolean, key?: string): number | null {
  const m = /^(?:Digit|Numpad)(\d)$/.exec(code ?? "") ?? (code ? null : /^(\d)$/.exec(key ?? ""));
  if (!m) return null;
  const d = Number(m[1]);
  return (d === 0 ? 10 : d) - 1 + (shift ? 10 : 0);
}

export function globalKeyAction(e: KeyLike, ctx: KeyContext): GlobalAction | null {
  if ((e.ctrlKey || e.metaKey) && !e.altKey) {
    const at = slotIndexFromCode(e.code, !!e.shiftKey, e.key);
    if (at !== null) return ctx.modalOpen || !ctx.chatView ? null : { type: "placeSlot", index: at };
    const k = e.key.toLowerCase();
    if (k === "k") return ctx.inComposer ? { type: "killLine" } : { type: "switcher" };
    if (k === "o") return { type: "detail" };
    if (k === "r") return { type: "history" };
    if (k === "f") return { type: "find" };
    if (k === "b") return { type: "background" };
    if (k === "z" && !e.shiftKey && !ctx.typing) return { type: "reopenSlot" };
    return null;
  }
  if (e.altKey) {
    if (ctx.triage) return null;
    if ((e.key === "ArrowUp" || e.key === "ArrowDown") && !ctx.typing && !ctx.modalOpen && ctx.chatView)
      return { type: "jump", dir: e.key === "ArrowUp" ? -1 : 1 };
    if (e.code === "KeyP" && !e.shiftKey && ctx.chatView) return { type: "meta" };
    if (e.code === "KeyC" && !e.shiftKey && !ctx.modalOpen) return { type: "chat" };
    if (e.code === "KeyT" && !e.shiftKey && !ctx.modalOpen) return { type: "tasks" };
    const at = slotIndexFromCode(e.code, !!e.shiftKey, e.key);
    return at === null ? null : { type: "slot", index: at };
  }
  if (ctx.modalOpen || ctx.typing) return null;
  if (e.key === "c") return { type: "chat" };
  if (e.key === "t") return { type: "triage" };
  if (e.key === "g") return { type: "switcher" };
  if (e.key === "?") return { type: "help" };
  if (e.key === "ArrowLeft") return { type: "agents" };
  return null;
}

export function typesIntoComposer(e: KeyLike, c: { typing: boolean; overlay: boolean; onButton: boolean; boxEmpty: boolean }): boolean {
  if (c.typing || c.overlay || e.altKey) return false;
  if (e.ctrlKey || e.metaKey) return e.key.toLowerCase() === "v";
  if (e.key === "Dead") return true;
  if ([...e.key].length !== 1) return false;
  if (e.key === " ") return !c.onButton;
  if (e.key === "?") return !c.boxEmpty;
  return true;
}

export function letterKeys(labels: string[]): string[] {
  const used: Record<string, true> = { r: true };
  return labels.map((label) => {
    const ls = label.toLowerCase().replace(/[^a-z]/g, "");
    for (const ch of ls) {
      if (!used[ch]) {
        used[ch] = true;
        return ch;
      }
    }
    return "";
  });
}

export function isTypingTarget(el: Element | null): boolean {
  if (!el) return false;
  const tag = el.tagName;
  return tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT" || (el as HTMLElement).isContentEditable === true;
}

export function fuzzy(q: string, s: string): number | null {
  s = s.toLowerCase();
  let last = -1;
  let score = 0;
  for (const ch of q) {
    const idx = s.indexOf(ch, last + 1);
    if (idx < 0) return null;
    score += idx === last + 1 ? 0 : idx - last;
    last = idx;
  }
  return score + (s.includes(q) ? -50 : 0);
}
