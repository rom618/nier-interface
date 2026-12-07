import { existsSync, readFileSync } from "node:fs";
import { execFileSync } from "node:child_process";
import { join } from "node:path";
import { archive, expect, newTopic, openByName, paneInfo, say, shot, test, testDir, transcriptDir, workerName } from "./live";

const idle = (page: any) => expect(page.locator('[data-act="interrupt"]')).toHaveCount(0, { timeout: 120000 });

const sessionOf = (name: string): string => {
  const id = /--session-id '?([0-9a-f-]{36})/.exec(paneInfo(name).cmd)?.[1];
  if (!id) throw new Error(`no --session-id in the start command of ${name}: ${paneInfo(name).cmd}`);
  return id;
};

const tmuxEnv = () => ({ ...process.env, TMUX_TMPDIR: join(testDir(), "tmux") });

const btwCommands = (): string[] => {
  let out = "";
  try {
    out = execFileSync("tmux", ["-L", "nier", "list-panes", "-a", "-F", "#{session_name}\t#{pane_start_command}"], { env: tmuxEnv(), encoding: "utf8" });
  } catch {
    return [];
  }
  return out
    .split("\n")
    .filter((l) => l.startsWith("nier-btw-"))
    .map((l) => l.split("\t").slice(1).join("\t"));
};

test("UC-live-session-id: a cold start passes --session-id and the worker writes that session's file", async ({ page }) => {
  const { topicId, name } = await newTopic("sid");
  try {
    await openByName(page, name);
    await say(page, "Reply with just: ok");
    await expect(page.locator(".msg.agent").first()).toBeVisible({ timeout: 120000 });
    const id = sessionOf(workerName());
    expect(existsSync(join(transcriptDir(topicId), `${id}.jsonl`))).toBe(true);
    await shot(page, "UC-live-session-id");
  } finally {
    await archive(topicId);
  }
});

test("UC-live-btw: /btw answers from an interactive fork of the session and leaves the worker's transcript alone", async ({ page }) => {
  const { topicId, name } = await newTopic("btw");
  try {
    await openByName(page, name);
    const secret = String(10000 + (Date.now() % 90000));
    await say(page, `The secret number is ${secret}. Remember it. Reply with just: ok`);
    await expect(page.locator(".msg.agent").first()).toBeVisible({ timeout: 120000 });
    await idle(page);
    const main = join(transcriptDir(topicId), `${sessionOf(workerName())}.jsonl`);
    const turns = () => readFileSync(main, "utf8").split("\n").filter((l) => /"type":"(user|assistant)"/.test(l));
    const before = turns();
    const seen: string[] = [];
    const watch = setInterval(() => seen.push(...btwCommands()), 300);
    try {
      await say(page, "/btw what is the secret number? Answer with the number only.");
      await expect(page.locator("#btwAnswer")).toContainText(secret, { timeout: 150000 });
    } finally {
      clearInterval(watch);
    }
    await shot(page, "UC-live-btw");
    expect(seen.length).toBeGreaterThan(0);
    for (const cmd of seen) {
      expect(cmd).toContain("--fork-session");
      expect(cmd).not.toMatch(/(^|\s)(-p|--print)(\s|$)/);
      expect(cmd).not.toContain("stream-json");
    }
    expect(turns()).toEqual(before);
    expect(readFileSync(main, "utf8")).not.toContain("secret number?");
    await page.keyboard.press("Escape");
    await expect(page.locator(".msg.user", { hasText: "secret number?" })).toHaveCount(0);
  } finally {
    await archive(topicId);
  }
});
