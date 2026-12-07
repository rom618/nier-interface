import { execFileSync } from "node:child_process";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { api, archive, expect, newTopic, openByName, paneInfo, say, shot, test, testDir, waitTranscript, workerName } from "./live";

const IDLE_SWAP_SECS = "40";
const root = resolve(dirname(fileURLToPath(import.meta.url)), "../..");
const instance = (cmd: string, env: Record<string, string> = {}) => execFileSync(join(root, "deploy/test-instance.sh"), [cmd], { cwd: root, env: { ...process.env, ...env }, stdio: "inherit" });

async function healthy(): Promise<void> {
  const until = Date.now() + 20000;
  while (Date.now() < until) {
    try {
      if ((await fetch("http://127.0.0.1:7349/api/health", { signal: AbortSignal.timeout(2000) })).ok) return;
    } catch {
      await new Promise((r) => setTimeout(r, 500));
    }
  }
  throw new Error("the test instance did not come back");
}

const idle = (page: any) => expect(page.locator('[data-act="interrupt"]')).toHaveCount(0, { timeout: 120000 });

const alive = (name: string): boolean => {
  try {
    execFileSync("tmux", ["-L", "nier", "has-session", "-t", `=${name}`], { env: { ...process.env, TMUX_TMPDIR: join(testDir(), "tmux") } });
    return true;
  } catch {
    return false;
  }
};

test.describe("idle swap", () => {
  test.describe.configure({ mode: "serial" });

  test.beforeAll(async () => {
    instance("stop");
    instance("start", { NIER_IDLE_SWAP_SECS: IDLE_SWAP_SECS });
    await healthy();
  });

  test.afterAll(async () => {
    instance("stop");
    instance("start", { NIER_IDLE_SWAP_SECS: "" });
    await healthy();
  });

  test("UC-live-resume-full: after an idle swap the marker offers the full context and resuming restores it", async ({ page }) => {
    test.setTimeout(600000);
    const { topicId, threadId, name } = await newTopic("swap");
    try {
      await openByName(page, name);
      const word = `OTTER${Date.now() % 100000}`;
      await say(page, `The code word is ${word}. Remember it. Reply with just: ok`);
      await expect(page.locator(".msg.agent").first()).toBeVisible({ timeout: 120000 });
      await idle(page);
      const marker = page.locator('.marker[data-kind="swap"]');
      await expect(marker).toContainText("Restarted from a summary", { timeout: 300000 });
      const resume = marker.locator('[data-act="resume-full"]');
      await expect(resume).toContainText("Resume full context");
      await shot(page, "UC-live-resume-full-marker");
      const events = (await api("GET", `/api/threads/${threadId}/events?limit=200`)).json as any[];
      const swap = events.filter((e) => e.kind === "marker" && e.body?.kind === "swap").pop();
      expect(typeof swap?.body?.session_id).toBe("string");
      await resume.click();
      await expect.poll(() => {
        try {
          return paneInfo(workerName()).cmd;
        } catch {
          return "";
        }
      }, { timeout: 60000 }).toContain(`--resume ${swap.body.session_id}`);
      await say(page, "What is the code word? Reply with the word only.");
      await expect(page.locator(".msg.agent").filter({ hasText: word }).last()).toBeVisible({ timeout: 120000 });
      await shot(page, "UC-live-resume-full");
    } finally {
      await archive(topicId);
    }
  });

  test("UC-live-bg-swap: a background shell keeps the worker from an idle swap", async ({ page }) => {
    test.setTimeout(600000);
    const { topicId, name } = await newTopic("bgswap");
    try {
      await openByName(page, name);
      await say(
        page,
        "Use the Bash tool with run_in_background set to true to run exactly: sleep 170 . Do not wait for it and do not check on it. Then reply with just: started",
      );
      await waitTranscript(topicId, (ls) => ls.some((l) => l.type === "assistant" && JSON.stringify(l.message?.content ?? "").includes('"run_in_background":true')), 120000);
      await expect(page.locator(".msg.agent").filter({ hasText: /started/i }).first()).toBeVisible({ timeout: 120000 });
      await idle(page);
      const worker = workerName();
      await page.waitForTimeout((Number(IDLE_SWAP_SECS) + 70) * 1000);
      await expect(page.locator('.marker[data-kind="swap"]')).toHaveCount(0);
      expect(alive(worker)).toBe(true);
      expect(workerName()).toBe(worker);
      await shot(page, "UC-live-bg-swap");
    } finally {
      await archive(topicId);
    }
  });
});
