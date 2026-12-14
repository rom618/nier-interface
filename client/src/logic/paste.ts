export type Pastes = Record<string, string>;

const LABEL = /\[Pasted text #(\d+)(?: \+\d+ lines)?\]/g;
const KEEP = 20;

export function collapses(text: string): boolean {
  return lineCount(text) > 3 || text.length > 800;
}

export function lineCount(text: string): number {
  return text.replace(/\n+$/, "").split("\n").length;
}

function numberOf(label: string): number {
  return Number(/#(\d+)/.exec(label)?.[1] ?? 0);
}

export function pasteLabel(text: string, value: string, pastes: Pastes): string {
  let n = 0;
  for (const m of value.matchAll(LABEL)) n = Math.max(n, Number(m[1]));
  for (const k of Object.keys(pastes)) n = Math.max(n, numberOf(k));
  const lines = lineCount(text);
  return lines > 1 ? `[Pasted text #${n + 1} +${lines} lines]` : `[Pasted text #${n + 1}]`;
}

export function addPaste(pastes: Pastes, label: string, text: string): Pastes {
  const next = { ...pastes, [label]: text };
  const keys = Object.keys(next).sort((a, b) => numberOf(a) - numberOf(b));
  for (const k of keys.slice(0, Math.max(0, keys.length - KEEP))) delete next[k];
  return next;
}

export function expandPastes(text: string, pastes: Pastes): string {
  return text.replace(LABEL, (all) => pastes[all] ?? all);
}

export function labelAt(value: string, pos: number, pastes: Pastes): string | null {
  for (const m of value.matchAll(LABEL)) {
    const start = m.index ?? 0;
    if (pos > start && pos < start + m[0].length && pastes[m[0]] !== undefined) return m[0];
  }
  return null;
}

export function showPaste(value: string, label: string, pastes: Pastes): string {
  const text = pastes[label];
  if (text === undefined || !value.includes(label)) return value;
  return value.replace(label, () => text);
}

export function hidePaste(value: string, label: string, pastes: Pastes): string {
  const text = pastes[label];
  if (text === undefined || !text || !value.includes(text)) return value;
  return value.replace(text, () => label);
}

export type PasteState = { label: string; lines: number; shown: boolean };

export function pasteStates(value: string, pastes: Pastes): PasteState[] {
  const out: PasteState[] = [];
  for (const [label, text] of Object.entries(pastes)) {
    if (value.includes(label)) out.push({ label, lines: lineCount(text), shown: false });
    else if (text && value.includes(text)) out.push({ label, lines: lineCount(text), shown: true });
  }
  return out.sort((a, b) => numberOf(a.label) - numberOf(b.label));
}
