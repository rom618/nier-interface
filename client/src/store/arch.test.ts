import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it } from "vitest";
import { getState, type State } from "./store";

const SLICES = join(__dirname, "slices");

const ORDER = [
  "nav",
  "settings",
  "stats",
  "side",
  "perms",
  "slots",
  "items",
  "roadmap",
  "stream",
  "picks",
  "send",
  "prompt",
  "topics",
  "laposte",
  "walk",
];

const STATE_KEYS = [
  "activity",
  "agPhone",
  "agSel",
  "alt",
  "asOf",
  "assignSlot",
  "bg",
  "boot",
  "buttonNote",
  "closedFocus",
  "commands",
  "current",
  "detail",
  "disk",
  "engines",
  "events",
  "fetched",
  "formHold",
  "find",
  "forms",
  "held",
  "history",
  "hold",
  "hostLabel",
  "itemNote",
  "items",
  "jump",
  "laposte",
  "lastThread",
  "lightbox",
  "live",
  "loaded",
  "loadError",
  "meta",
  "metaApplies",
  "mirror",
  "modal",
  "moreOpen",
  "move",
  "newItemId",
  "noteOpenId",
  "obOpen",
  "openItemId",
  "picks",
  "pickTarget",
  "pinned",
  "prefs",
  "previews",
  "rail",
  "railCur",
  "reader",
  "readOnly",
  "retryName",
  "rewindPick",
  "roadError",
  "roadmap",
  "roadSel",
  "roadTopic",
  "sending",
  "serverApi",
  "shell",
  "side",
  "sideViews",
  "slots",
  "sortTab",
  "split",
  "stats",
  "subagents",
  "switcherNeeds",
  "tasks",
  "theme",
  "threadAccounts",
  "threadRoutes",
  "toast",
  "topics",
  "turn",
  "typedAt",
  "updateBanner",
  "usage",
  "view",
  "viewScriptId",
  "walk",
  "workers",
] as const;

type Same<A, B> = [A] extends [B] ? ([B] extends [A] ? true : false) : false;
type Expect<T extends true> = T;
export type StateKeysUnchanged = Expect<Same<keyof State, (typeof STATE_KEYS)[number]>>;

function slicesOf(): string[] {
  return readdirSync(SLICES)
    .filter((f) => f.endsWith(".ts") && !f.endsWith(".test.ts"))
    .map((f) => f.slice(0, -3))
    .sort();
}

function importsOf(slice: string): string[] {
  const text = readFileSync(join(SLICES, `${slice}.ts`), "utf8");
  const out: string[] = [];
  for (const m of text.matchAll(/from\s+"\.\/([A-Za-z0-9_-]+)"/g)) out.push(m[1]);
  return out;
}

describe("store slices", () => {
  it("every slice file is in the declared order, and every declared slice exists", () => {
    expect(slicesOf()).toEqual([...ORDER].sort());
  });

  it("a slice imports only slices below it in the order", () => {
    const rank = new Map(ORDER.map((n, i) => [n, i]));
    const problems: string[] = [];
    for (const s of slicesOf()) {
      for (const dep of importsOf(s)) {
        if (!rank.has(dep)) problems.push(`${s} imports unknown ${dep}`);
        else if (rank.get(dep)! >= rank.get(s)!) problems.push(`${s} imports ${dep}, which is not below it`);
      }
    }
    expect(problems).toEqual([]);
  });

  it("the slice import graph has no cycle", () => {
    const graph = new Map(slicesOf().map((s) => [s, importsOf(s)]));
    const state = new Map<string, number>();
    const cycles: string[] = [];
    const visit = (n: string, path: string[]) => {
      if (state.get(n) === 2) return;
      if (state.get(n) === 1) {
        cycles.push([...path, n].join(" > "));
        return;
      }
      state.set(n, 1);
      for (const d of graph.get(n) ?? []) visit(d, [...path, n]);
      state.set(n, 2);
    };
    for (const n of graph.keys()) visit(n, []);
    expect(cycles).toEqual([]);
  });

  it("the store keeps the same keys", () => {
    expect(Object.keys(getState()).sort()).toEqual([...STATE_KEYS].sort());
  });
});
