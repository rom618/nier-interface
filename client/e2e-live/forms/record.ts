import { execFileSync } from "node:child_process";
import { mkdirSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { api, archive, newTopic, testDir, waitTranscript } from "../live";
import { KINDS, type FormKind } from "./kinds";
import { scrub, type FormFixture, type Json } from "./shape";

const HERE = dirname(fileURLToPath(import.meta.url));
export const FIXTURES = resolve(HERE, "../../../crates/nier/tests/fixtures/forms");
const HEALTH = "http://127.0.0.1:7349/api/health";

export const claudeVersion = (): string => execFileSync("claude", ["--version"], { encoding: "utf8" }).trim();

async function healthy(): Promise<boolean> {
  try {
    return (await fetch(HEALTH, { signal: AbortSignal.timeout(2000) })).ok;
  } catch {
    return false;
  }
}

async function ensureInstance() {
  if (process.env.NIER_PERMISSION_JUDGE && process.env.NIER_PERMISSION_JUDGE !== "nier") throw new Error("recording needs the judge nier: unset NIER_PERMISSION_JUDGE");
  const root = resolve(HERE, "../../..");
  if (await healthy()) {
    const head = execFileSync("git", ["-C", root, "rev-parse", "--short=12", "HEAD"], { encoding: "utf8" }).trim();
    const running = ((await (await fetch(HEALTH)).json()) as { build?: string }).build;
    if (running === head) return;
    console.log(`test instance runs build ${running}, not ${head}: restarting it`);
    execFileSync(join(root, "deploy/test-instance.sh"), ["stop"], { cwd: root, stdio: "inherit" });
  }
  execFileSync(join(root, "deploy/test-instance.sh"), ["start"], { cwd: root, stdio: "inherit" });
  for (let i = 0; i < 40; i++) {
    if (await healthy()) return;
    await new Promise((r) => setTimeout(r, 500));
  }
  throw new Error("the test instance did not answer");
}

const tmuxNier = (args: string[]): string => execFileSync("tmux", ["-L", "nier", ...args], { env: { ...process.env, TMUX_TMPDIR: join(testDir(), "tmux") }, encoding: "utf8" });

function newestSession(): string {
  const rows = tmuxNier(["list-sessions", "-F", "#{session_created} #{session_name}"]).split("\n").filter(Boolean).map((l) => ({ at: Number(l.split(" ")[0]), name: l.split(" ").slice(1).join(" ") })).filter((r) => /^nier-\d+$/.test(r.name));
  return rows.sort((a, b) => b.at - a.at)[0].name;
}

function approveProjectMcp(stop: { done: boolean }) {
  const tick = () => {
    if (stop.done) return;
    try {
      for (const s of tmuxNier(["list-sessions", "-F", "#S"]).split("\n").filter(Boolean)) {
        if (tmuxNier(["capture-pane", "-p", "-t", s]).includes("New MCP server found")) tmuxNier(["send-keys", "-t", s, "Up", "Up", "Enter"]);
      }
    } catch {
    }
    setTimeout(tick, 1000);
  };
  tick();
}

const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));

async function openPending(threadId: number, kind: FormKind, answeredOther: Set<number>): Promise<any> {
  const until = Date.now() + 240000;
  while (Date.now() < until) {
    const list: any[] = (await api("GET", "/api/pending")).json ?? [];
    for (const p of list.filter((x) => x.thread_id === threadId)) {
      if (kind.waitsFor(p.payload, p.kind)) return p;
      if (answeredOther.has(p.id)) continue;
      answeredOther.add(p.id);
      const items: any[] = (await api("GET", "/api/items?blocking=true")).json ?? [];
      const item = items.find((i) => i.thread_id === threadId && i.state === "open" && i.kind === p.kind);
      if (item) await api("POST", `/api/items/${item.id}/answer`, { choice: "allow" });
    }
    await sleep(700);
  }
  throw new Error(`${kind.name}: no matching form within 180 s`);
}

async function recordKind(kind: FormKind, version: string): Promise<FormFixture> {
  const mcpStop = { done: false };
  const { topicId, threadId } = await newTopic(`forms-${kind.name}`);
  try {
    const folder = join(testDir(), "topics", String(topicId));
    kind.setup?.(folder);
    const m = await api("POST", `/api/threads/${threadId}/mode`, { mode: kind.mode });
    if (m.status !== 200) throw new Error(`mode ${kind.mode}: ${m.status} ${JSON.stringify(m.json)}`);
    if (kind.approvesProjectMcp) approveProjectMcp(mcpStop);
    const sent = await api("POST", `/api/threads/${threadId}/messages`, { text: kind.prompt });
    if (sent.status !== 200) throw new Error(`send: ${sent.status} ${JSON.stringify(sent.json)}`);
    const pending = await openPending(threadId, kind, new Set());
    const items: any[] = (await api("GET", `/api/items?topic=${topicId}&blocking=true`)).json ?? [];
    const item = items.find((i) => i.state === "open" && i.kind === pending.kind);
    if (!item) throw new Error(`${kind.name}: no open item for pending ${pending.id}`);
    const answer = kind.answer(pending.payload);
    const done = await api("POST", `/api/items/${item.id}/answer`, answer);
    if (done.status !== 200) throw new Error(`${kind.name}: answer ${done.status} ${JSON.stringify(done.json)}`);
    let native: string | null = null;
    if (kind.nativeConfirm) {
      const until = Date.now() + 30000;
      const session = newestSession();
      while (Date.now() < until && !native) {
        const pane = tmuxNier(["capture-pane", "-p", "-t", session]);
        if (pane.includes(kind.nativeConfirm.expect)) native = pane.split("\n").map((l) => l.trimEnd()).join("\n").trim();
        else await sleep(1000);
      }
      if (native) tmuxNier(["send-keys", "-t", session, ...kind.nativeConfirm.keys]);
    }
    let evidence: string | null = null;
    await waitTranscript(topicId, (lines) => (evidence = kind.accepted(lines, folder)) !== null, 120000);
    const rules = {
      replacements: [
        [folder, "/work/topic"],
        [testDir(), "/work/test"],
        [homedir(), "/home/user"],
      ] as [string, string][],
      keys: { prompt_id: "PROMPT", session_id: "SESSION", transcript_path: "/work/test/transcript.jsonl", tool_use_id: "TOOL_USE" },
    };
    const itemKept = {
      kind: item.kind,
      text: item.text,
      short: item.short,
      blocking: item.blocking,
      allow_other: item.allow_other,
      choices: item.choices,
      cmd: item.cmd,
      questions: item.questions,
      tool: item.tool,
    };
    return {
      name: kind.name,
      claude_version: version,
      hook_payload: scrub(pending.payload as Json, rules),
      item: scrub(itemKept as Json, rules),
      answer: answer as Json,
      decision: scrub(kind.decision(pending.payload), rules),
      accepted: { evidence: scrub(evidence as unknown as Json, rules), ...(kind.nativeConfirm ? { native_dialog_after_allow: native === null ? null : scrub(native, rules), native_keys: kind.nativeConfirm.keys } : {}) },
    };
  } finally {
    mcpStop.done = true;
    await archive(topicId);
  }
}

export async function recordAll(only: string[] | null, outDir: string): Promise<FormFixture[]> {
  await ensureInstance();
  const version = claudeVersion();
  mkdirSync(outDir, { recursive: true });
  const out: FormFixture[] = [];
  for (const kind of KINDS.filter((k) => !only || only.includes(k.name))) {
    process.stdout.write(`recording ${kind.name} ... `);
    const f = await recordKind(kind, version);
    writeFileSync(join(outDir, `${f.name}.json`), JSON.stringify(f, null, 2) + "\n");
    process.stdout.write("ok\n");
    out.push(f);
  }
  return out;
}

if (process.argv[1] && fileURLToPath(import.meta.url) === resolve(process.argv[1])) {
  const arg = (flag: string) => process.argv.find((a) => a.startsWith(`--${flag}=`))?.slice(flag.length + 3);
  const only = arg("only")?.split(",") ?? null;
  recordAll(only, arg("out") ?? FIXTURES).catch((e) => {
    console.error(e);
    process.exit(1);
  });
}
