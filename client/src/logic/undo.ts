export interface UndoStack {
  past: string[];
  future: string[];
  last: number;
}

const LIMIT = 100;
const GROUP_MS = 1000;

export function newStack(): UndoStack {
  return { past: [], future: [], last: 0 };
}

export function record(s: UndoStack, before: string, after: string, now: number, typed: boolean): void {
  if (before === after) return;
  const small = typed && Math.abs(after.length - before.length) <= 1;
  if (!small || now - s.last > GROUP_MS || !s.past.length) {
    if (s.past[s.past.length - 1] !== before) s.past.push(before);
    if (s.past.length > LIMIT) s.past.shift();
  }
  s.last = small ? now : 0;
  s.future = [];
}

export function undo(s: UndoStack, current: string): string | null {
  while (s.past.length) {
    const v = s.past.pop()!;
    if (v === current) continue;
    s.future.push(current);
    s.last = 0;
    return v;
  }
  return null;
}

export function redo(s: UndoStack, current: string): string | null {
  const v = s.future.pop();
  if (v === undefined) return null;
  s.past.push(current);
  s.last = 0;
  return v;
}
