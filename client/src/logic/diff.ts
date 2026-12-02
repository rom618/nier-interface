import type { ToolInput } from "../api/types";

export interface DiffLine {
  kind: "add" | "del" | "same";
  text: string;
}

export interface FileDiff {
  path: string;
  lines: DiffLine[];
}

const MAX = 600;

function split(s: string): string[] {
  if (s === "") return [];
  const out = s.split("\n");
  if (out[out.length - 1] === "") out.pop();
  return out;
}

export function lineDiff(before: string, after: string): DiffLine[] {
  const a = split(before);
  const b = split(after);
  let head = 0;
  while (head < a.length && head < b.length && a[head] === b[head]) head++;
  let tail = 0;
  while (tail < a.length - head && tail < b.length - head && a[a.length - 1 - tail] === b[b.length - 1 - tail]) tail++;
  const ma = a.slice(head, a.length - tail);
  const mb = b.slice(head, b.length - tail);
  const out: DiffLine[] = a.slice(0, head).map((text) => ({ kind: "same", text }));
  if (ma.length > MAX || mb.length > MAX) {
    out.push(...ma.map((text): DiffLine => ({ kind: "del", text })), ...mb.map((text): DiffLine => ({ kind: "add", text })));
  } else {
    const n = ma.length;
    const m = mb.length;
    const t: number[][] = Array.from({ length: n + 1 }, () => new Array<number>(m + 1).fill(0));
    for (let i = n - 1; i >= 0; i--) for (let j = m - 1; j >= 0; j--) t[i][j] = ma[i] === mb[j] ? t[i + 1][j + 1] + 1 : Math.max(t[i + 1][j], t[i][j + 1]);
    let i = 0;
    let j = 0;
    while (i < n && j < m) {
      if (ma[i] === mb[j]) {
        out.push({ kind: "same", text: ma[i] });
        i++;
        j++;
      } else if (t[i + 1][j] >= t[i][j + 1]) out.push({ kind: "del", text: ma[i++] });
      else out.push({ kind: "add", text: mb[j++] });
    }
    while (i < n) out.push({ kind: "del", text: ma[i++] });
    while (j < m) out.push({ kind: "add", text: mb[j++] });
  }
  out.push(...a.slice(a.length - tail).map((text): DiffLine => ({ kind: "same", text })));
  return out;
}

const str = (v: unknown) => (typeof v === "string" ? v : "");

export function diffOf(tool: ToolInput | null | undefined): FileDiff | null {
  if (!tool) return null;
  const path = str(tool.input.file_path) || str(tool.input.path);
  if (tool.name === "Edit") {
    return { path, lines: lineDiff(str(tool.input.old_string), str(tool.input.new_string)) };
  }
  if (tool.name === "MultiEdit" && Array.isArray(tool.input.edits)) {
    const lines = (tool.input.edits as Record<string, unknown>[]).flatMap((e, i) => [
      ...(i ? [{ kind: "same" as const, text: "..." }] : []),
      ...lineDiff(str(e.old_string), str(e.new_string)),
    ]);
    return { path, lines };
  }
  if (tool.name === "Write") {
    return { path, lines: split(str(tool.input.content)).map((text) => ({ kind: "add" as const, text })) };
  }
  return null;
}
