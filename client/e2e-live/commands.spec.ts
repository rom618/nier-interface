import { api, archive, expect, newTopic, openByName, say, shot, test, tmuxCapture, transcriptLines, waitTranscript, workerName } from "./live";

const idle = (page: any) => expect(page.locator('[data-act="interrupt"]')).toHaveCount(0, { timeout: 120000 });

test("UC-commands-1: /compact shows the marker and the worker answers after it", async ({ page }) => {
  const { topicId, name } = await newTopic("cmd1");
  try {
    await openByName(page, name);
    await say(page, "Remember the number 4417. Reply with just: ok");
    await expect(page.locator(".msg.agent").first()).toBeVisible({ timeout: 120000 });
    await idle(page);
    await say(page, "/compact keep the number");
    await expect(page.locator('.marker[data-kind="compact"]')).toContainText("Conversation compacted", { timeout: 180000 });
    await shot(page, "UC-commands-1-marker");
    await idle(page);
    const word = `AFTER${Date.now() % 100000}`;
    const before = await page.locator(".msg.agent").count();
    await say(page, `Reply with exactly the word ${word} and nothing else.`);
    await expect(page.locator(".msg.agent").filter({ hasText: word }).first()).toBeVisible({ timeout: 120000 });
    expect(await page.locator(".msg.agent").count()).toBeGreaterThan(before);
    const markerBox = await page.locator('.marker[data-kind="compact"]').boundingBox();
    const replyBox = await page.locator(".msg.agent").filter({ hasText: word }).first().boundingBox();
    expect(replyBox!.y).toBeGreaterThan(markerBox!.y);
    await shot(page, "UC-commands-1");
  } finally {
    await archive(topicId);
  }
});

test("UC-commands-2: /clear empties the context (the worker no longer knows a code word given before) and keeps the history visible", async ({ page }) => {
  const { topicId, name } = await newTopic("cmd2");
  try {
    await openByName(page, name);
    const code = `ZEBRA${Date.now() % 100000}`;
    await say(page, `The secret code word is ${code}. Remember it. Reply with just: ok`);
    await expect(page.locator(".msg.agent").first()).toBeVisible({ timeout: 120000 });
    await idle(page);
    await say(page, "/clear");
    await expect(page.locator('.marker[data-kind="clear"]')).toContainText("Context cleared", { timeout: 60000 });
    await expect(page.locator(".msg.user", { hasText: code }).first()).toBeVisible();
    await say(page, "Without using any tools, files or searches: what is the secret code word I told you earlier in this conversation? If it is not in your context, answer exactly: UNKNOWN");
    await expect(page.locator(".msg.agent").last()).toBeVisible({ timeout: 150000 });
    await expect(page.locator(".msg.user", { hasText: "Without using any tools" }).first()).toBeVisible();
    await expect(async () => {
      const agents = page.locator(".msg.agent");
      const n = await agents.count();
      expect(n).toBeGreaterThanOrEqual(2);
      expect(await agents.last().innerText()).toMatch(/\S/);
    }).toPass({ timeout: 150000 });
    await idle(page);
    const reply = await page.locator(".msg.agent").last().innerText();
    expect(reply).not.toContain(code);
    await expect(page.locator(".msg.user", { hasText: code }).first()).toBeVisible();
    await shot(page, "UC-commands-2");
  } finally {
    await archive(topicId);
  }
});

test("UC-commands-3: /memory is refused and the worker screen shows no dialog", async ({ page }) => {
  const { topicId, name } = await newTopic("cmd3");
  try {
    await openByName(page, name);
    await say(page, "Reply with just: ok");
    await expect(page.locator(".msg.agent").first()).toBeVisible({ timeout: 120000 });
    await idle(page);
    await say(page, "/memory");
    await expect(page.locator("#toast")).toContainText(/memory/i, { timeout: 10000 });
    await expect(page.locator("#toast")).toContainText(/not available|dialog/i);
    await shot(page, "UC-commands-3");
    await page.waitForTimeout(2000);
    const screen = tmuxCapture(workerName());
    expect(screen).not.toMatch(/memory/i);
    expect(screen).not.toMatch(/Select|auto-memory|CLAUDE\.md/i);
    const lines = transcriptLines(topicId);
    expect(JSON.stringify(lines)).not.toContain("<command-name>/memory");
  } finally {
    await archive(topicId);
  }
});

test("UC-commands-4: two stacked skills pass through", async ({ page }) => {
  const { topicId, threadId, name } = await newTopic("cmd4");
  try {
    await openByName(page, name);
    await say(page, "Reply with just: ok");
    await expect(page.locator(".msg.agent").first()).toBeVisible({ timeout: 120000 });
    await idle(page);
    let skills: string[] = [];
    await expect(async () => {
      const r = await api("GET", `/api/threads/${threadId}/commands`);
      expect(r.status).toBe(200);
      skills = r.json.filter((c: any) => c.kind === "skill").map((c: any) => c.name);
      expect(skills.length).toBeGreaterThanOrEqual(2);
    }).toPass({ timeout: 30000 });
    const pref = ["dataviz", "comprehension", "loop", "init", "simplify"];
    const picked = [...pref.filter((n) => skills.includes(n)), ...skills.filter((n) => !pref.includes(n) && n !== "keybindings-help")].slice(0, 2);
    expect(picked.length).toBe(2);
    const [a, b] = picked;
    await say(page, `/${a} /${b} just say hello, do nothing else`);
    const lines = await waitTranscript(
      topicId,
      (ls) => {
        const s = JSON.stringify(ls);
        return s.includes(`<command-name>/${a}</command-name>`) && s.includes(`<command-name>/${b}</command-name>`);
      },
      120000,
    );
    const s = JSON.stringify(lines);
    expect(s).toContain(`<command-name>/${a}</command-name>`);
    expect(s).toContain(`<command-name>/${b}</command-name>`);
    await expect(page.locator('[data-act="interrupt"]')).toHaveCount(0, { timeout: 120000 });
    await shot(page, "UC-commands-4");
  } finally {
    await archive(topicId);
  }
});
