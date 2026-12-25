import { type Token, type Tokens, lexer } from "marked";
import { emojiFor } from "./emoji";
import { onWindows, windowsPathPattern, windowsRelative } from "./winpath";

export type { Token, Tokens };

export interface MathSpan {
  tex: string;
  display: boolean;
}

export interface Parsed {
  tokens: Token[];
  math: MathSpan[];
}

const OPEN = String.fromCharCode(0xe000);
const CLOSE = String.fromCharCode(0xe001);
export const MATH_RE = new RegExp(`${OPEN}(\\d+)${CLOSE}`, "g");

const CODE_PART = /(```[\s\S]*?(?:```|$)|~~~[\s\S]*?(?:~~~|$)|`[^`\n]*`)/;

function pullMath(src: string, math: MathSpan[]): string {
  const keep = (tex: string, display: boolean) => {
    math.push({ tex: tex.trim(), display });
    return `${OPEN}${math.length - 1}${CLOSE}`;
  };
  return src
    .split(CODE_PART)
    .map((part, i) =>
      i % 2 === 1
        ? part
        : part
            .replace(/\$\$([\s\S]+?)\$\$/g, (_m, t: string) => keep(t, true))
            .replace(/\\\(([\s\S]+?)\\\)/g, (_m, t: string) => keep(t, false))
            .replace(/\\\[([\s\S]+?)\\\]/g, (_m, t: string) => keep(t, true)),
    )
    .join("");
}

export function parseMarkdown(src: string): Token[] {
  return parseWithMath(src).tokens;
}

export function parseWithMath(src: string): Parsed {
  const math: MathSpan[] = [];
  const clean = pullMath(src.replace(/\r/g, ""), math);
  return { tokens: lexer(clean, { gfm: true, breaks: true }), math };
}

export function safeHref(href: string): string | null {
  const h = href.trim();
  return /^(https?:\/\/|mailto:|#|\/)/i.test(h) ? h : null;
}

export const TOPIC_DIRS = ["in", "out", "work", "pending", "scratch-out", "tmp"];

export interface Areas {
  folder: string;
  scratch?: string;
  home?: string;
}

const under = (p: string, base: string | undefined): string | null => (base && p.startsWith(`${base}/`) ? p.slice(base.length + 1) : null);

export function topicPath(raw: string, areas: Areas | null): string | null {
  if (areas && onWindows(areas.folder)) {
    const rel = windowsRelative(raw, areas);
    return rel === null ? null : topicPath(rel, null);
  }
  let p = raw.trim();
  if (p.startsWith("~/")) {
    if (!areas?.home) return null;
    p = `${areas.home}/${p.slice(2)}`;
  }
  if (p.startsWith("/")) {
    const inFolder = under(p, areas?.folder);
    const inScratch = under(p, areas?.scratch);
    if (inFolder !== null) p = inFolder;
    else if (inScratch !== null) p = inScratch.startsWith("out/") ? `scratch-out/${inScratch.slice(4)}` : inScratch;
    else return null;
  } else if (p.startsWith("./")) return null;
  const parts = p.split("/");
  if (parts.length < 2 || parts.some((x) => x === "" || x === "..")) return null;
  if (!TOPIC_DIRS.includes(parts[0])) return null;
  if (!parts.slice(1).every((x) => /^[\w.@+-]+$/.test(x))) return null;
  return p;
}

export function issueUrl(owner: string, repo: string, n: string): string {
  return `https://github.com/${owner}/${repo}/issues/${n}`;
}

export type Seg =
  | { kind: "text"; text: string }
  | { kind: "file"; text: string; path: string }
  | { kind: "issue"; text: string; href: string }
  | { kind: "item"; text: string; id: number }
  | { kind: "math"; index: number };

const fold = (c: string) => (c === "\u00e9" ? "[\u00e9\u00c9eE]" : c === "-" ? "-?" : `[${c.toLowerCase()}${c.toUpperCase()}]`);
const ITEM_WORDS = ["item", "\u00e9l\u00e9ment", "question", "check", "to-do"].map((w) => `${[...w].map(fold).join("")}[sS]?`).join("|");
const ITEM_SEP = "(?:\\s*,\\s*(?:(?:et|and|ou|or)\\s+)?|\\s+(?:et|and|ou|or|&)\\s+)";
const ITEM_NUM = "#\\d{1,9}(?![\\w#])";
const ITEM_REFS = `(?<![\\w/.:@#~\u00c0-\u024f-])((?:${ITEM_WORDS})[ \u00a0]+)(${ITEM_NUM}(?:${ITEM_SEP}${ITEM_NUM})*)`;

const scanner = (before: string, paths: string) =>
  new RegExp(
    [
      `(${OPEN}\\d+${CLOSE})`,
      ":([a-z0-9_+-]+):",
      "(?<![\\w/.-])([A-Za-z0-9][\\w.-]*)/([A-Za-z0-9][\\w.-]*)#(\\d+)\\b",
      `${before}(${paths})`,
      ITEM_REFS,
    ].join("|"),
    "g",
  );

const SCAN = scanner("(?<![\\w/.~-])", "(?:/[\\w.@+-]+)+|~(?:/[\\w.@+-]+)+|(?:in|out|work|pending|scratch-out|tmp)(?:/[\\w.@+-]+)+");

const scanFor = (areas: Areas | null) => (areas && onWindows(areas.folder) ? scanner("(?<![\\w/\\\\.~-])", windowsPathPattern(areas, TOPIC_DIRS)) : SCAN);

export function splitText(text: string, areas: Areas | null): Seg[] {
  const out: Seg[] = [];
  let last = 0;
  const push = (s: string) => {
    if (!s) return;
    const prev = out[out.length - 1];
    if (prev && prev.kind === "text") prev.text += s;
    else out.push({ kind: "text", text: s });
  };
  for (const m of text.matchAll(scanFor(areas))) {
    const at = m.index ?? 0;
    push(text.slice(last, at));
    last = at + m[0].length;
    if (m[1]) {
      const idx = Number(m[1].slice(1, -1));
      out.push({ kind: "math", index: idx });
    } else if (m[2]) {
      const e = emojiFor(m[2]);
      push(e ?? m[0]);
    } else if (m[3]) {
      out.push({ kind: "issue", text: m[0], href: issueUrl(m[3], m[4], m[5]) });
    } else if (m[6]) {
      let raw = m[6];
      let tail = "";
      const t = /[.,;:]+$/.exec(raw);
      if (t) {
        tail = t[0];
        raw = raw.slice(0, -tail.length);
      }
      const p = topicPath(raw, areas);
      if (p) {
        out.push({ kind: "file", text: raw, path: p });
        push(tail);
      } else push(m[0]);
    } else if (m[7]) {
      push(m[7]);
      for (const r of m[8].matchAll(/#(\d+)|[^#]+/g)) {
        if (r[1]) out.push({ kind: "item", text: r[0], id: Number(r[1]) });
        else push(r[0]);
      }
    }
  }
  push(text.slice(last));
  return out;
}

const FILE_EVENT = "nier-open-file";
let pendingOpen: string | null = null;

export function requestOpenFile(path: string, reveal: () => void): void {
  pendingOpen = path;
  reveal();
  window.dispatchEvent(new CustomEvent(FILE_EVENT, { detail: path }));
}

export function takePendingOpen(): string | null {
  const p = pendingOpen;
  pendingOpen = null;
  return p;
}

export function clearPendingOpen(path: string): void {
  if (pendingOpen === path) pendingOpen = null;
}

export { FILE_EVENT };
