import { readdirSync, readFileSync, statSync } from "node:fs";
import { join, relative } from "node:path";
import { describe, expect, it } from "vitest";

const SRC = __dirname;
const MAX_FILE = 600;
const MAX_FN = 80;
const MAX_COMPONENT = 250;
const ENGINE_HOMES = ["logic/engines.ts", "logic/pool.ts"];

function walk(dir: string): string[] {
  const out: string[] = [];
  for (const name of readdirSync(dir).sort()) {
    const p = join(dir, name);
    if (statSync(p).isDirectory()) out.push(...walk(p));
    else if (/\.tsx?$/.test(name) && !/\.test\.tsx?$/.test(name) && !name.endsWith(".gen.ts")) out.push(p);
  }
  return out;
}

const files = walk(SRC).map((p) => ({ rel: relative(SRC, p), text: readFileSync(p, "utf8") }));

function lineCount(text: string): number {
  const n = text.split("\n").length;
  return text.endsWith("\n") ? n - 1 : n;
}

function blank(text: string): string {
  let out = "";
  let i = 0;
  const n = text.length;
  while (i < n) {
    const c = text[i];
    const d = text[i + 1];
    if (c === "/" && d === "/") {
      while (i < n && text[i] !== "\n") i++;
    } else if (c === "/" && d === "*") {
      i += 2;
      while (i < n && !(text[i] === "*" && text[i + 1] === "/")) {
        if (text[i] === "\n") out += "\n";
        i++;
      }
      i += 2;
    } else if (c === "`") {
      i++;
      while (i < n && text[i] !== "`") {
        if (text[i] === "\\") i++;
        if (text[i] === "\n") out += "\n";
        i++;
      }
      i++;
    } else if (c === '"' || c === "'") {
      i++;
      while (i < n && text[i] !== c && text[i] !== "\n") {
        if (text[i] === "\\") i++;
        i++;
      }
      if (text[i] === c) i++;
    } else {
      out += c;
      i++;
    }
  }
  return out;
}

interface Fn {
  name: string;
  lines: number;
}

function matchClose(s: string, from: number, open: string, close: string): number {
  let depth = 0;
  for (let i = from; i < s.length; i++) {
    if (s[i] === open) depth++;
    else if (s[i] === close) {
      depth--;
      if (depth === 0) return i;
    }
  }
  return -1;
}

function functions(text: string): Fn[] {
  const s = blank(text);
  const re = /(?:^|\n)[ \t]*(?:export\s+)?(?:default\s+)?(?:(?:async\s+)?function\s*\*?\s+([A-Za-z0-9_$]+)\s*(?:<[^>(]*>)?\s*\(|const\s+([A-Za-z0-9_$]+)\s*(?::[^=\n]+)?=\s*(?:async\s+)?(?:<[^>(]*>\s*)?\()/g;
  const out: Fn[] = [];
  let m: RegExpExecArray | null;
  while ((m = re.exec(s))) {
    const name = m[1] ?? m[2];
    const parenAt = m.index + m[0].length - 1;
    const closeParen = matchClose(s, parenAt, "(", ")");
    if (closeParen < 0) continue;
    let j = closeParen + 1;
    let braceAt = -1;
    if (m[1]) {
      while (j < s.length && s[j] !== "{" && s[j] !== ";") j++;
      if (s[j] === "{") braceAt = j;
    } else {
      const arrow = s.indexOf("=>", j);
      if (arrow < 0) continue;
      const between = s.slice(j, arrow);
      if (between.includes(";") || between.includes("\n\n")) continue;
      let k = arrow + 2;
      while (k < s.length && /\s/.test(s[k])) k++;
      if (s[k] === "{") braceAt = k;
    }
    if (braceAt < 0) continue;
    const end = matchClose(s, braceAt, "{", "}");
    if (end < 0) continue;
    const start = s.slice(0, m.index + (s[m.index] === "\n" ? 1 : 0)).split("\n").length;
    const stop = s.slice(0, end).split("\n").length;
    out.push({ name, lines: stop - start + 1 });
  }
  return out;
}

type Table = Record<string, number>;

const BIG_FILES: Table = {
  "api/types.ts": 927,
  "components/Composer.tsx": 620,
  "store/slices/nav.ts": 1032,
};
const BIG_FUNCTIONS: Table = {
  "App.tsx:App": 106,
  "components/Composer.tsx:onKeyDown": 166,
  "keyboard.ts:onKeyDown": 136,
  "logic/events.ts:groupEvents": 105,
  "store/slices/send.ts:runSlash": 81,
};
const BIG_COMPONENTS: Table = {
  "components/ChatHead.tsx:ChatHead": 254,
  "components/Composer.tsx:Composer": 525,
  "components/Switcher.tsx:Switcher": 252,
};
const ENGINE_LITERALS: Table = {
  "api/adapt.ts": 1,
  "components/Composer.tsx": 1,
  "components/Switcher.tsx": 1,
};
const API_CLIENT_IN_COMPONENTS: Table = {
  "components/AgentColumn.tsx": 1,
  "components/ClosedList.tsx": 1,
  "components/Composer.tsx": 1,
  "components/FilesPanel.tsx": 1,
  "components/History.tsx": 1,
  "components/Images.tsx": 1,
  "components/LaposteCards.tsx": 1,
  "components/PermPanel.tsx": 1,
  "components/Settings.tsx": 1,
  "components/Sort.tsx": 1,
  "components/Switcher.tsx": 1,
  "components/Undo.tsx": 1,
};

function measure() {
  const bigFiles: Table = {};
  const bigFns: Table = {};
  const bigComps: Table = {};
  const engines: Table = {};
  const apiClient: Table = {};
  const engineRe = /["'`](claude-code|pi|codex|agy)["'`]/g;
  for (const f of files) {
    const n = lineCount(f.text);
    if (n > MAX_FILE) bigFiles[f.rel] = n;
    for (const fn of functions(f.text)) {
      const isComp = f.rel.startsWith("components/") && f.rel.endsWith(".tsx") && /^[A-Z]/.test(fn.name);
      if (isComp) {
        if (fn.lines > MAX_COMPONENT) bigComps[`${f.rel}:${fn.name}`] = fn.lines;
      } else if (fn.lines > MAX_FN) bigFns[`${f.rel}:${fn.name}`] = fn.lines;
    }
    if (!ENGINE_HOMES.includes(f.rel)) {
      const count = (f.text.match(engineRe) ?? []).length;
      if (count > 0) engines[f.rel] = count;
    }
    if (f.rel.startsWith("components/")) {
      const c = (f.text.match(/from\s+["'](?:\.\.\/)+api\/client["']|from\s+["']@\/api\/client["']/g) ?? []).length;
      if (c > 0) apiClient[f.rel] = c;
    }
  }
  return { bigFiles, bigFns, bigComps, engines, apiClient };
}

function ratchet(label: string, actual: Table, allowed: Table) {
  const problems: string[] = [];
  for (const [k, v] of Object.entries(actual)) {
    if (!(k in allowed)) problems.push(`${label}: new offender ${k} = ${v}`);
    else if (v > allowed[k]) problems.push(`${label}: ${k} grew ${allowed[k]} -> ${v}`);
    else if (v < allowed[k]) problems.push(`${label}: ${k} is now ${v}, lower the entry from ${allowed[k]}`);
  }
  for (const k of Object.keys(allowed)) {
    if (!(k in actual)) problems.push(`${label}: ${k} no longer offends, remove its entry`);
  }
  expect(problems).toEqual([]);
}

function dump(name: string, t: Table): string {
  const rows = Object.keys(t)
    .sort()
    .map((k) => `  ${JSON.stringify(k)}: ${t[k]},`);
  return `const ${name}: Table = {\n${rows.join("\n")}\n};`;
}

describe("architecture ratchets", () => {
  const m = measure();
  if (process.env.ARCH_PRINT) {
    console.log(
      [
        dump("BIG_FILES", m.bigFiles),
        dump("BIG_FUNCTIONS", m.bigFns),
        dump("BIG_COMPONENTS", m.bigComps),
        dump("ENGINE_LITERALS", m.engines),
        dump("API_CLIENT_IN_COMPONENTS", m.apiClient),
      ].join("\n\n"),
    );
  }

  it("files over 600 lines", () => ratchet("file", m.bigFiles, BIG_FILES));
  it("functions over 80 lines", () => ratchet("function", m.bigFns, BIG_FUNCTIONS));
  it("components over 250 lines", () => ratchet("component", m.bigComps, BIG_COMPONENTS));
  it("engine name literals outside logic/engines.ts and logic/pool.ts", () =>
    ratchet("engine literal", m.engines, ENGINE_LITERALS));
  it("no api/client import in components", () =>
    ratchet("api/client import", m.apiClient, API_CLIENT_IN_COMPONENTS));
});
