import { execFileSync } from "node:child_process";
import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { api, archive, expect, newTopic, openByName, say, shot, test, testDir, waitUntil } from "./live";

const tmuxEnv = () => ({ ...process.env, TMUX_TMPDIR: join(testDir(), "tmux") });

function sessionOfTopic(topicId: number): string {
  const out = execFileSync("tmux", ["-L", "nier", "list-panes", "-a", "-F", "#{session_name}\t#{pane_current_path}"], { env: tmuxEnv(), encoding: "utf8" });
  const hit = out
    .split("\n")
    .map((l) => l.split("\t"))
    .find(([name, path]) => /^nier-\d+$/.test(name) && path?.endsWith(`/${topicId}`));
  if (!hit) throw new Error(`no tmux session in the folder of topic ${topicId}`);
  return hit[0];
}

async function bodyOf(threadId: number, id: number): Promise<any> {
  const r = await api("GET", `/api/threads/${threadId}/events?limit=200`);
  return (r.json as any[]).find((e) => e.id === id)?.body;
}

async function warm(page: any, name: string) {
  await openByName(page, name);
  await say(page, "Reply with just the word: ready");
  await expect(page.locator(".msg.agent").filter({ hasText: "ready" }).first()).toBeVisible({ timeout: 180000 });
}

test("UC-send-13: text typed into the box whose Enter was lost is repaired with one Enter and read", async ({ page }) => {
  const { topicId, threadId, name } = await newTopic("delivery13");
  try {
    await warm(page, name);
    const session = sessionOfTopic(topicId);
    const word = `LOSTENTER${Date.now() % 100000}`;
    const text = `Reply with exactly the word ${word} and nothing else.`;
    const ts = Date.now() - 35000;
    const sql = `INSERT INTO events (thread_id, seq, ts, kind, role, body_json, internal) SELECT ${threadId}, COALESCE(MAX(seq), 0) + 1, ${ts}, 'user_text', 'user', '{"text":"${text}","delivery":"delivered"}', 0 FROM events WHERE thread_id = ${threadId}`;
    execFileSync("tmux", ["-L", "nier", "send-keys", "-t", `=${session}:`, "-l", "--", text], { env: tmuxEnv() });
    execFileSync("sqlite3", [join(testDir(), "data/nier.db"), sql]);
    const events = (await api("GET", `/api/threads/${threadId}/events?limit=200`)).json as any[];
    const id = events.find((e) => e.body?.text === text).id;
    await waitUntil(async () => (await bodyOf(threadId, id))?.read_by === "echo", 100000, "the lost-Enter message read");
    expect((await bodyOf(threadId, id)).repair).toBe("enter");
    await expect(page.locator(".msg.agent").filter({ hasText: word }).first()).toBeVisible({ timeout: 120000 });
    const after = (await api("GET", `/api/threads/${threadId}/events?limit=200`)).json as any[];
    expect(after.filter((e) => e.kind === "user_text" && e.body?.text === text)).toHaveLength(1);
    await shot(page, "UC-send-13");
  } finally {
    await archive(topicId);
  }
});

test("UC-send-11: a skill command is read when Claude Code records its command line", async ({ page }) => {
  const { topicId, threadId, name } = await newTopic("delivery11");
  try {
    const folder = ((await api("GET", "/api/topics")).json as any[]).find((t) => t.id === topicId).folder as string;
    const skill = join(folder, ".claude/skills/ping");
    mkdirSync(skill, { recursive: true });
    writeFileSync(join(skill, "SKILL.md"), "---\nname: ping\ndescription: Answers pong for the delivery test.\n---\nReply with exactly the word pong-ok and nothing else.\n");
    await openByName(page, name);
    await say(page, "/ping hello there");
    await expect(page.locator(".msg.agent").filter({ hasText: "pong-ok" }).first()).toBeVisible({ timeout: 180000 });
    const events = (await api("GET", `/api/threads/${threadId}/events?limit=200`)).json as any[];
    const mine = events.find((e) => e.kind === "user_text" && e.body?.text === "/ping hello there");
    await waitUntil(async () => (await bodyOf(threadId, mine.id))?.read_at !== undefined, 60000, "the skill command read");
    expect((await bodyOf(threadId, mine.id)).delivery).toBe("delivered");
    await expect(page.locator(".msg.user", { hasText: "/ping hello there" }).locator(".tick.answered, .tick.read")).toBeVisible();
    await shot(page, "UC-send-11");
  } finally {
    await archive(topicId);
  }
});
