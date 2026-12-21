import { test as base, expect, type Page } from "@playwright/test";
import { execFileSync } from "node:child_process";
import { mkdirSync, readdirSync, readFileSync } from "node:fs";
import { homedir } from "node:os";
import { join } from "node:path";
import { pathToFileURL } from "node:url";

export { expect };

const BASE = `http://127.0.0.1:${process.env.NIER_TEST_PORT ?? "7349"}`;

export const testDir = () => process.env.NIER_TEST_DIR ?? join(homedir(), ".cache/nier-test");

export const token = () => readFileSync(join(testDir(), "state/test-token"), "utf8").trim();

export const test = base.extend<{ authed: void }>({
  authed: [
    async ({ page }, use) => {
      await page.route("**/api/**", (r) => r.continue({ headers: { ...r.request().headers(), "x-nier-client": token() } }));
      await use();
    },
    { auto: true },
  ],
});

export async function api(method: string, path: string, body?: unknown): Promise<{ status: number; json: any }> {
  const res = await fetch(`${BASE}${path}`, {
    method,
    headers: { "x-nier-client": token(), ...(body === undefined ? {} : { "content-type": "application/json" }) },
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  const text = await res.text();
  let json: any = null;
  try {
    json = text ? JSON.parse(text) : null;
  } catch {
    json = text;
  }
  return { status: res.status, json };
}

export async function newTopic(prefix: string): Promise<{ topicId: number; threadId: number; name: string }> {
  const name = `${prefix}-${Date.now()}`;
  const r = await api("POST", "/api/topics", { name, kind: "task" });
  if (r.status !== 200 && r.status !== 201) throw new Error(`create topic failed: ${r.status} ${JSON.stringify(r.json)}`);
  return { topicId: r.json.id, threadId: r.json.threads[0].id, name };
}

export const archive = (topicId: number) => api("POST", `/api/topics/${topicId}/archive`);

export const projectDirName = (path: string) => path.replace(/[^A-Za-z0-9-]/g, "-");

export const transcriptDir = (topicId: number) => join(homedir(), ".claude/projects", projectDirName(join(testDir(), "topics", String(topicId))));

export function transcriptLines(topicId: number): any[] {
  const dir = transcriptDir(topicId);
  let files: string[];
  try {
    files = readdirSync(dir).filter((f) => f.endsWith(".jsonl")).sort();
  } catch {
    return [];
  }
  const out: any[] = [];
  for (const f of files) {
    for (const line of readFileSync(join(dir, f), "utf8").split("\n")) {
      if (!line.trim()) continue;
      try {
        out.push(JSON.parse(line));
      } catch {
        continue;
      }
    }
  }
  return out;
}

export async function waitTranscript(topicId: number, pred: (lines: any[]) => boolean, timeoutMs: number): Promise<any[]> {
  const until = Date.now() + timeoutMs;
  let lines: any[] = [];
  while (Date.now() < until) {
    lines = transcriptLines(topicId);
    if (pred(lines)) return lines;
    await new Promise((r) => setTimeout(r, 500));
  }
  throw new Error(`transcript of topic ${topicId} never matched within ${timeoutMs} ms (${lines.length} lines)`);
}

const tmuxEnv = () => ({ ...process.env, TMUX_TMPDIR: join(testDir(), "tmux") });

const tmux = (args: string[]): string => execFileSync("tmux", ["-L", "nier", ...args], { env: tmuxEnv(), encoding: "utf8" });

export const tmuxCapture = (name: string): string => tmux(["capture-pane", "-p", "-t", name]);

export function workerName(_threadId?: number): string {
  const out = tmux(["list-sessions", "-F", "#{session_created} #{session_name}"]);
  const rows = out
    .split("\n")
    .map((l) => ({ at: Number(l.split(" ")[0]), name: l.split(" ").slice(1).join(" ") }))
    .filter((r) => /^nier-\d+$/.test(r.name))
    .sort((a, b) => b.at - a.at);
  if (!rows.length) throw new Error("no nier tmux session on the test instance");
  return rows[0].name;
}

export async function shot(page: Page, uc: string): Promise<string> {
  const dir = join(testDir(), "shots");
  mkdirSync(dir, { recursive: true });
  const path = join(dir, `${uc}.png`);
  await page.screenshot({ path });
  return path;
}

export async function openByName(page: Page, name: string) {
  await page.goto("/");
  await expect(page.locator("#swBtn")).toBeAttached({ timeout: 15000 });
  await expect(page.locator("#crumb")).toBeVisible({ timeout: 15000 });
  await expect(async () => {
    if (!(await page.locator("#swq").isVisible())) await page.locator("#swBtn").dispatchEvent("click");
    await expect(page.locator("#swq")).toBeVisible({ timeout: 2000 });
  }).toPass({ timeout: 20000 });
  await page.locator("#swq").fill(name);
  await page.locator("#swq").press("Enter");
  await expect(page.locator("#crumb .area").first()).toHaveText(name, { timeout: 15000 });
}

export async function say(page: Page, text: string) {
  const box = page.locator("#msgbox");
  await box.click();
  await box.fill(text);
  await box.press("Enter");
}

export function textOf(l: any): string {
  const c = l?.message?.content;
  if (typeof c === "string") return c;
  if (Array.isArray(c)) return c.map((x: any) => (x?.type === "text" ? x.text : "")).join("");
  return "";
}

/** What reached the agent as typed input, in order: plain user messages and messages queued while it worked. */
export function humanMessages(lines: any[]): string[] {
  return lines.flatMap((l) => {
    if (l.type === "user" && !l.isMeta && textOf(l)) return [textOf(l)];
    const a = l.type === "attachment" ? l.attachment : null;
    if (a?.type === "queued_command" && (a.origin?.kind ?? "human") === "human") return [typeof a.prompt === "string" ? a.prompt : textOf({ message: { content: a.prompt } })];
    return [];
  });
}

/** The person's words the company permission judge reads in a message (garde-fou's `parole()`), null when it does not count it as theirs. */
export async function judgeParole(text: string): Promise<string | null> {
  const path = process.env.NIER_JUDGE_PAROLES;
  if (!path) throw new Error("set NIER_JUDGE_PAROLES to the judge's paroles.mjs (garde-fou: hooks/paroles.mjs of its brique)");
  const { parole } = await import(pathToFileURL(path).href);
  return parole(text);
}

export function arrivalIdxs(lines: any[], word: string): number[] {
  const out: number[] = [];
  lines.forEach((l, i) => {
    if (l.type === "user" && !l.isMeta && textOf(l).includes(word)) out.push(i);
    else if (l.type === "attachment" && l.attachment?.type === "queued_command" && JSON.stringify(l.attachment.prompt ?? "").includes(word)) out.push(i);
  });
  return out;
}

export const turnEndIdxs = (lines: any[]): number[] => lines.flatMap((l, i) => (l.type === "system" && l.subtype === "turn_duration" ? [i] : []));

export function paneInfo(name: string): { pid: string; cmd: string } {
  const out = tmux(["list-panes", "-t", name, "-F", "#{pane_pid}\t#{pane_start_command}"]);
  const [pid, ...rest] = out.trim().split("\t");
  return { pid, cmd: rest.join("\t") };
}

export async function waitUntil(fn: () => boolean | Promise<boolean>, timeoutMs: number, what: string): Promise<void> {
  const until = Date.now() + timeoutMs;
  while (Date.now() < until) {
    if (await fn()) return;
    await new Promise((r) => setTimeout(r, 500));
  }
  throw new Error(`timed out waiting for ${what}`);
}

export async function press(page: Page, text: string) {
  const box = page.locator("#msgbox");
  await box.click();
  await box.fill(text);
  await box.press("Enter");
}

export const SLOW = "Use the Bash tool to run exactly this command: python3 -c \"import time; time.sleep(45)\" . Then reply with just: first-done";

export async function startBusy(page: Page) {
  await press(page, SLOW);
  await expect(page.locator('[data-act="interrupt"]')).toBeVisible({ timeout: 120000 });
}
