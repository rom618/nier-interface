import { api, archive, expect, newTopic, openByName, press, shot, test, waitUntil } from "./live";

async function topicNamed(name: string): Promise<any | undefined> {
  const r = await api("GET", "/api/topics");
  return (r.json as any[]).find((t) => t.name === name);
}

async function proposalOf(topicId: number): Promise<any> {
  let found: any;
  await waitUntil(async () => {
    const r = await api("GET", "/api/items");
    found = (r.json as any[]).find((i) => i.kind === "proposal" && i.topic_id === topicId && !i.closed);
    return !!found;
  }, 150000, "the worker's proposal card");
  return found;
}

async function accept(page: any, id: number) {
  await page.locator("#laterChip").click();
  const row = page.locator(`#laterList .ri[data-id="${id}"]`);
  await expect(row).toBeVisible();
  await row.locator(".rr").click();
  await expect(row.locator(`[data-preview="${id}"]`)).toContainText("Accept will:");
  await row.locator('[data-act="pick"]', { hasText: "Accept" }).click();
}

test("UC-split-1: the worker proposes a split, one click on the card creates both topics and opens the first", async ({ page }) => {
  const { topicId, name } = await newTopic("split");
  const stamp = Date.now() % 1000000;
  const a = `split-a-${stamp}`;
  const b = `split-b-${stamp}`;
  try {
    await openByName(page, name);
    await press(
      page,
      `Use the mcp__nier__signal tool once with verb propose-split, text "Split this into two topics" and data {"parts":[{"name":"${a}","goal":"first half"},{"name":"${b}","goal":"second half"}]}. Do nothing else and reply with just: proposed`,
    );
    const item = await proposalOf(topicId);
    expect(await topicNamed(a)).toBeUndefined();
    expect(await topicNamed(b)).toBeUndefined();
    await shot(page, "UC-split-1-card");
    await accept(page, item.id);
    await expect(page.locator("#toastT")).toContainText(a, { timeout: 15000 });
    await waitUntil(async () => !!(await topicNamed(a)) && !!(await topicNamed(b)), 15000, "both topics");
    await page.locator("#toastGo").click();
    await expect(page.locator("#crumb .area").first()).toHaveText(a, { timeout: 15000 });
    await shot(page, "UC-split-1");
  } finally {
    for (const n of [a, b]) {
      const t = await topicNamed(n);
      if (t) await archive(t.id);
    }
    await archive(topicId);
  }
});

test("UC-thread-1: an accepted thread proposal adds a thread inside the topic, opening it starts its own worker that answers", async ({ page }) => {
  const { topicId, name } = await newTopic("thread");
  const title = `frontend-${Date.now() % 1000000}`;
  try {
    await openByName(page, name);
    await press(
      page,
      `Use the mcp__nier__signal tool once with verb propose-thread, text "Add a thread ${title}" and data {"title":"${title}"}. Do nothing else and reply with just: proposed`,
    );
    const item = await proposalOf(topicId);
    expect((await topicNamed(name)).threads).toHaveLength(1);
    await accept(page, item.id);
    await expect(page.locator("#toastT")).toContainText(title, { timeout: 15000 });
    await expect(async () => expect((await topicNamed(name)).threads).toHaveLength(2)).toPass({ timeout: 15000 });
    await page.locator("#toastGo").click();
    await expect(page.locator("#crumb")).toContainText(title, { timeout: 15000 });
    await expect(page.locator("#crumb .area").first()).toHaveText(name);
    const word = `THREADWORD${Date.now() % 1000000}`;
    await press(page, `Reply with exactly the word ${word} and nothing else.`);
    await expect(page.locator(".msg.agent").filter({ hasText: word }).first()).toBeVisible({ timeout: 150000 });
    const threads = (await topicNamed(name)).threads as any[];
    const own = threads.find((t) => (t.thread ?? t).title === title);
    expect(own).toBeTruthy();
    await shot(page, "UC-thread-1");
  } finally {
    await archive(topicId);
  }
});

test("UC-move-1: a conversation moves to another topic through Move to topic, keeps its history and worker, and Undo brings it back", async ({ page }) => {
  const stamp = Date.now() % 1000000;
  const srcName = `move-src-${stamp}`;
  const created = await api("POST", "/api/topics", { name: srcName, kind: "area" });
  expect(created.status).toBe(200);
  const src = { topicId: created.json.id as number, name: srcName };
  const dst = await newTopic("move-dst");
  try {
    const second = await api("POST", "/api/topics", { name: `second-${stamp}`, kind: "area", parent_topic: src.topicId });
    expect(second.status).toBe(200);
    await openByName(page, src.name);
    const code = `MOVECODE${stamp}`;
    await press(page, `Remember this code word: ${code}. Reply with just: noted`);
    await expect(page.locator(".msg.agent").filter({ hasText: /noted/i }).first()).toBeVisible({ timeout: 150000 });
    await expect(page.locator('[data-act="interrupt"]')).toHaveCount(0, { timeout: 60000 });
    await page.locator("#more").click();
    await page.locator("#moveThread").click();
    await expect(page.locator("#swPick")).toBeVisible();
    await page.locator(`.swopen[data-open="${dst.name}"]`).click();
    await expect(page.locator("#mvc")).toContainText(dst.name);
    await shot(page, "UC-move-1-dryrun");
    await page.locator("#mvApply").click();
    await expect(page.locator("#toastT")).toHaveText(`Moved to ${dst.name}`, { timeout: 20000 });
    await expect(page.locator("#crumb .area").first()).toHaveText(dst.name);
    const after = await api("GET", "/api/topics");
    const count = (id: number) => (after.json as any[]).find((t) => t.id === id).threads.length;
    expect(count(dst.topicId)).toBe(2);
    expect(count(src.topicId)).toBe(1);
    await expect(page.locator(".msg.user .bubble", { hasText: code })).toHaveCount(1);
    await shot(page, "UC-move-1");
    await page.locator("#toastGo").click();
    const row = page.locator(".sortr.applied", { hasText: `to ${dst.name}` });
    await expect(row).toBeVisible({ timeout: 15000 });
    await row.locator('[data-act="undo"]').click();
    await expect(row.locator(".uplan")).toBeVisible({ timeout: 15000 });
    await row.locator('[data-act="undo-confirm"]').click();
    await expect(row).toContainText("undone", { timeout: 15000 });
    const back = await api("GET", "/api/topics");
    const n = (id: number) => (back.json as any[]).find((t) => t.id === id).threads.length;
    expect(n(src.topicId)).toBe(2);
    expect(n(dst.topicId)).toBe(1);
    await openByName(page, src.name);
    await press(page, "What was the code word I gave you? Reply with only the code word.");
    await expect(page.locator(".msg.agent").filter({ hasText: code }).first()).toBeVisible({ timeout: 150000 });
  } finally {
    await archive(src.topicId);
    await archive(dst.topicId);
  }
});

test("UC-move-2: a moved conversation keeps its history and its worker still knows what was said, also after the move is undone", async ({ page }) => {
  const stamp = Date.now() % 1000000;
  const srcName = `move2-src-${stamp}`;
  const created = await api("POST", "/api/topics", { name: srcName, kind: "area" });
  expect(created.status).toBe(200);
  const srcId = created.json.id as number;
  const dst = await newTopic("move2-dst");
  try {
    expect((await api("POST", "/api/topics", { name: `second-${stamp}`, kind: "area", parent_topic: srcId })).status).toBe(200);
    await openByName(page, srcName);
    const code = `MOVETWO${stamp}`;
    await press(page, `Remember this code word: ${code}. Reply with just: noted`);
    await expect(page.locator(".msg.agent").filter({ hasText: /noted/i }).first()).toBeVisible({ timeout: 150000 });
    await expect(page.locator('[data-act="interrupt"]')).toHaveCount(0, { timeout: 60000 });
    await page.locator("#more").click();
    await page.locator("#moveThread").click();
    await page.locator(`.swopen[data-open="${dst.name}"]`).click();
    await page.locator("#mvApply").click();
    await expect(page.locator("#toastT")).toHaveText(`Moved to ${dst.name}`, { timeout: 20000 });
    await press(page, "What was the code word I gave you? Reply with only the code word.");
    await expect(page.locator(".msg.agent").filter({ hasText: code }).nth(0)).toBeVisible({ timeout: 150000 });
    await expect(page.locator('[data-act="interrupt"]')).toHaveCount(0, { timeout: 60000 });
    const applied = (await api("GET", "/api/sort/applied")).json as any[];
    const mine = applied.find((a) => String(a.summary).includes(dst.name) && !a.undone);
    expect(mine).toBeTruthy();
    const undone = await api("POST", `/api/sort/applied/${mine.id}/undo`, { dry_run: false });
    expect(undone.status).toBe(200);
    const topics = (await api("GET", "/api/topics")).json as any[];
    expect(topics.find((t) => t.id === srcId).threads).toHaveLength(2);
    expect(topics.find((t) => t.id === dst.topicId).threads).toHaveLength(1);
    await openByName(page, srcName);
    await expect(page.locator(".msg.user .bubble", { hasText: code }).first()).toBeVisible({ timeout: 15000 });
    await press(page, "Once more: what was the code word? Reply with only the code word.");
    await expect(page.locator(".msg.agent").filter({ hasText: code }).nth(1)).toBeVisible({ timeout: 150000 });
  } finally {
    await archive(srcId);
    await archive(dst.topicId);
  }
});
