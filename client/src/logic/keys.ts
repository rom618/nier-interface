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
  | { type: "tasks" }
  | { type: "background" }
  | { type: "triage" }
  | { type: "help" }
  | { type: "agents" }
  | { type: "killLine" };

export interface EscContext {
  menuOpen: boolean;
  modalOpen: boolean;
  agentView: boolean;
  promptShown: boolean;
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
  if (c.promptShown) return "denyPrompt";
  if (c.working) return "interrupt";
  if (c.shell && c.boxEmpty) return "exitShell";
  if (c.doubleEsc) return c.boxEmpty ? "rewind" : "clearDraft";
  return "blur";
}

export function slotIndexFromCode(code: string | undefined, shift: boolean): number | null {
  const m = /^Digit(\d)$/.exec(code ?? "");
  if (!m) return null;
  const d = Number(m[1]);
  return (d === 0 ? 10 : d) - 1 + (shift ? 10 : 0);
}

export function globalKeyAction(e: KeyLike, ctx: KeyContext): GlobalAction | null {
  if ((e.ctrlKey || e.metaKey) && !e.altKey) {
    const at = slotIndexFromCode(e.code, !!e.shiftKey);
    if (at !== null) return ctx.modalOpen || !ctx.chatView ? null : { type: "placeSlot", index: at };
    const k = e.key.toLowerCase();
    if (k === "k") return ctx.inComposer ? { type: "killLine" } : { type: "switcher" };
    if (k === "o") return { type: "detail" };
    if (k === "f") return { type: "history" };
    if (k === "t") return { type: "tasks" };
    if (k === "b") return { type: "background" };
    return null;
  }
  if (e.altKey) {
    if (ctx.triage) return null;
    const at = slotIndexFromCode(e.code, !!e.shiftKey);
    return at === null ? null : { type: "slot", index: at };
  }
  if (ctx.modalOpen || ctx.typing) return null;
  const idx = slotIndexFromCode(e.code, !!e.shiftKey);
  if (idx !== null) return { type: "slot", index: idx };
  if (e.key === "t") return { type: "triage" };
  if (e.key === "g") return { type: "switcher" };
  if (e.key === "?") return { type: "help" };
  if (e.key === "ArrowLeft") return { type: "agents" };
  return null;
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
