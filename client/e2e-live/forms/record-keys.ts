import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { testDir } from "../live";
import { claudeVersion, FIXTURES } from "./record";
import { SCENARIOS } from "./scenarios";
import { Term, parsePane, type Parsed } from "./tui";

export interface KeyAction {
  action: string;
  label?: string;
}

export type KeyTable = { claude_version: string; contexts: Record<string, Record<string, KeyAction>> };

const questionOf = (p: Parsed): string => p.lines.find((l, i) => i > 0 && /\?\s*$/.test(l.trim()) && !/^\s*Ask/.test(l)) ?? p.body.split("\n")[1] ?? "";

export function verify(action: string, before: Parsed, after: Parsed): string | null {
  const [kind, arg] = action.split(":");
  if (kind === "submit" || kind === "cancel") return after.open ? "dialog still open" : null;
  if (!after.open) return kind === "pick" || kind === "allow_always" ? null : "dialog closed";
  if (kind === "none") return after.body === before.body ? null : "the dialog changed";
  if (kind === "move") {
    if (before.cursor === null || after.cursor === null) return after.body !== before.body ? null : "the cursor did not move";
    const expect = arg === "down" ? before.cursor + 1 : before.cursor - 1;
    return after.cursor === expect || (after.cursor !== before.cursor && Math.abs(after.cursor - before.cursor) > 1) ? null : `cursor ${before.cursor} -> ${after.cursor}`;
  }
  if (kind === "toggle") return JSON.stringify(after.checked) !== JSON.stringify(before.checked) ? null : "no option toggled";
  if (kind === "next_tab" || kind === "prev_tab") return questionOf(after) !== questionOf(before) || after.body !== before.body ? null : "the tab did not change";
  if (kind === "type_other") return after.body !== before.body ? null : "nothing typed";
  if (kind === "amend") return after.body !== before.body ? null : "nothing changed";
  if (kind === "allow_always") return null;
  if (kind === "pick") return after.body !== before.body ? null : "nothing picked";
  return `unknown action ${action}`;
}

function scrubPane(pane: string, cwd: string): string {
  const lines = pane.split("\n").map((l) => l.trimEnd().split(cwd).join("/work/topic").split(homedir()).join("/home/user").split(testDir()).join("/work/test"));
  const kept = lines.slice(Math.max(0, lines.length - 24));
  while (kept.length && !kept[kept.length - 1].trim()) kept.pop();
  return kept.join("\n");
}

function readPrevious(outDir: string, version: string): KeyTable {
  try {
    const prev = JSON.parse(readFileSync(join(outDir, "keys.json"), "utf8")) as KeyTable;
    if (prev.claude_version === version) return prev;
  } catch {
    return { claude_version: version, contexts: {} };
  }
  return { claude_version: version, contexts: {} };
}

const labelOf = (p: Parsed, n: number): string | undefined => p.lines.map((l) => l.match(new RegExp(`^\\s*(?:❯\\s+)?${n}\\.\\s+(?:\\[.\\]\\s+)?(.*)$`))?.[1]).find(Boolean)?.trim();

export async function recordKeys(only: string[] | null, outDir: string): Promise<KeyTable> {
  const version = claudeVersion();
  const root = join(testDir(), "forms-rec-tui");
  const cwd = join(testDir(), "forms-rec");
  const table: KeyTable = readPrevious(outDir, version);
  const frames: Record<string, unknown> = {};
  let current: Term | null = null;
  try {
    for (const sc of SCENARIOS.filter((x) => !only || only.includes(x.id))) {
      process.stdout.write(`keys ${sc.id} ... `);
      const t = new Term(join(root, sc.mode), cwd, sc.mode);
      current = t;
      await t.start();
      await t.say(sc.prompt);
      let pane = await t.until((p) => parsePane(p).open, 120000, `${sc.id} dialog`);
      await new Promise((r) => setTimeout(r, 1500));
      pane = t.pane();
      const steps: unknown[] = [];
      let closed = false;
      for (const step of sc.steps) {
        const before = parsePane(pane);
        const beforePane = pane;
        pane = await t.press(step.key);
        const after = parsePane(pane);
        const problem = verify(step.action, before, after);
        if (problem) throw new Error(`${sc.id}: key ${JSON.stringify(step.key)} declared ${step.action}: ${problem}\n--- before\n${beforePane}\n--- after\n${pane}`);
        const contextName = step.context ?? sc.context;
        const ctx = (table.contexts[contextName] ??= {});
        const entry: KeyAction = { action: step.action };
        const [kind, arg] = step.action.split(":");
        if ((kind === "pick" || kind === "allow_always") && before.cursor !== null) entry.label = labelOf(before, Number(/^\d$/.test(step.key) ? step.key : arg))?.split(cwd).join("/work/topic");
        const known = ctx[step.key];
        if (known && known.action !== entry.action) throw new Error(`${contextName} key ${JSON.stringify(step.key)}: ${known.action} and ${entry.action} in one context`);
        ctx[step.key] = entry;
        steps.push({ key: step.key, action: step.action, before: scrubPane(beforePane, cwd), after: scrubPane(pane, cwd) });
        if (!after.open) {
          closed = true;
          break;
        }
      }
      if (!closed) {
        await t.press("Escape");
      }
      await t.idle();
      t.stop();
      frames[sc.id] = { context: sc.context, mode: sc.mode, prompt: sc.prompt, steps };
      process.stdout.write("ok\n");
    }
  } finally {
    current?.stop();
  }
  mkdirSync(join(outDir, "tui"), { recursive: true });
  for (const [id, f] of Object.entries(frames)) writeFileSync(join(outDir, "tui", `${id}.json`), JSON.stringify({ claude_version: version, ...(f as object) }, null, 2) + "\n");
  writeFileSync(join(outDir, "keys.json"), JSON.stringify(table, null, 2) + "\n");
  return table;
}

if (process.argv[1] && fileURLToPath(import.meta.url) === resolve(process.argv[1])) {
  const arg = (flag: string) => process.argv.find((a) => a.startsWith(`--${flag}=`))?.slice(flag.length + 3);
  recordKeys(arg("only")?.split(",") ?? null, arg("out") ?? FIXTURES).catch((e) => {
    console.error(e);
    process.exit(1);
  });
}
