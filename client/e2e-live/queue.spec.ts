import { archive, arrivalIdxs, expect, newTopic, openByName, press, shot, startBusy, test, textOf, transcriptLines, turnEndIdxs, waitTranscript, waitUntil } from "./live";

test.skip(!process.env.NIER_HOLD_ENGINES, "the hold is off: run with NIER_HOLD_ENGINES=claude-code and a test instance started with it");

const word = (p: string) => `${p}${Date.now() % 1000000}`;
const ask = (w: string) => `Reply with exactly the word ${w} and nothing else.`;

test("UC-queue-1: a message typed during a turn is shown as held, reaches Claude Code only after the turn end, exactly once, then gets its answer", async ({ page }) => {
  const { topicId, name } = await newTopic("queue1");
  try {
    await openByName(page, name);
    await startBusy(page);
    const w = word("HOLDONE");
    await press(page, ask(w));
    const held = page.locator("[data-held]", { hasText: w });
    await expect(held).toBeVisible({ timeout: 2000 });
    await expect(held).toContainText("queued");
    await shot(page, "UC-queue-1");
    await page.waitForTimeout(8000);
    expect(arrivalIdxs(transcriptLines(topicId), w)).toHaveLength(0);
    await expect(page.locator(".msg.agent").filter({ hasText: w }).first()).toBeVisible({ timeout: 240000 });
    const lines = await waitTranscript(topicId, (ls) => arrivalIdxs(ls, w).length >= 1, 30000);
    await page.waitForTimeout(3000);
    const all = transcriptLines(topicId);
    const at = arrivalIdxs(all, w);
    expect(at).toHaveLength(1);
    const ends = turnEndIdxs(all);
    expect(ends.length).toBeGreaterThan(0);
    expect(ends[0]).toBeLessThan(at[0]);
    expect(lines.length).toBeGreaterThan(0);
    await expect(page.locator("[data-held]")).toHaveCount(0);
    await expect(page.locator(".msg.user .bubble", { hasText: w })).toHaveCount(1);
  } finally {
    await archive(topicId);
  }
});

test("UC-queue-2: Up in the empty box takes the last held message back and it never reaches the transcript", async ({ page }) => {
  const { topicId, name } = await newTopic("queue2");
  try {
    await openByName(page, name);
    await startBusy(page);
    const w = word("TAKEBACK");
    const text = ask(w);
    await press(page, text);
    await expect(page.locator("[data-held]", { hasText: w })).toBeVisible({ timeout: 2000 });
    const box = page.locator("#msgbox");
    await expect(box).toHaveValue("");
    await box.press("ArrowUp");
    await expect(box).toHaveValue(text, { timeout: 2000 });
    await expect(page.locator("[data-held]")).toHaveCount(0);
    await expect(page.locator('[data-act="interrupt"]')).toHaveCount(0, { timeout: 240000 });
    await page.waitForTimeout(6000);
    expect(arrivalIdxs(transcriptLines(topicId), w)).toHaveLength(0);
    await expect(page.locator(".msg.user .bubble", { hasText: w })).toHaveCount(0);
    await expect(page.locator(".msg.agent").filter({ hasText: w })).toHaveCount(0);
    await shot(page, "UC-queue-2");
  } finally {
    await archive(topicId);
  }
});

test("UC-queue-3: Ctrl+Enter sends a held message into the running turn now", async ({ page }) => {
  const { topicId, name } = await newTopic("queue3");
  try {
    await openByName(page, name);
    await startBusy(page);
    const w = word("SENDNOW");
    await press(page, ask(w));
    await expect(page.locator("[data-held]", { hasText: w })).toBeVisible({ timeout: 2000 });
    const box = page.locator("#msgbox");
    await box.click();
    await box.press("Control+Enter");
    await expect(page.locator("[data-held]")).toHaveCount(0, { timeout: 5000 });
    const slowAt = (ls: any[]) => ls.findIndex((l) => l.type === "user" && textOf(l).includes("time.sleep"));
    const enqueued = (ls: any[]) => ls.some((l) => l.type === "queue-operation" && l.operation === "enqueue" && String(l.content ?? "").includes(w));
    await waitUntil(() => enqueued(transcriptLines(topicId)), 20000, "the message handed to Claude Code");
    const mid = transcriptLines(topicId);
    expect(turnEndIdxs(mid).filter((i) => i > slowAt(mid))).toHaveLength(0);
    await expect(page.locator('[data-act="interrupt"]')).toBeVisible();
    await expect(page.locator(".msg.agent").filter({ hasText: w }).first()).toBeVisible({ timeout: 240000 });
    await page.waitForTimeout(3000);
    const end = transcriptLines(topicId);
    const at = arrivalIdxs(end, w);
    expect(at).toHaveLength(1);
    const after = turnEndIdxs(end).filter((i) => i > slowAt(end));
    expect(after.length).toBeGreaterThan(0);
    expect(at[0]).toBeLessThan(after[0]);
    await shot(page, "UC-queue-3");
  } finally {
    await archive(topicId);
  }
});

test("UC-queue-9: two held messages keep their order and each arrives exactly once", async ({ page }) => {
  const { topicId, name } = await newTopic("queue9");
  try {
    await openByName(page, name);
    await startBusy(page);
    const a = word("FIRSTHELD");
    const b = word("SECONDHELD");
    await press(page, `Note the word ${a}. Reply with just: ok`);
    await press(page, `Note the word ${b}. Reply with just: ok`);
    const held = page.locator("[data-held]");
    await expect(held).toHaveCount(2, { timeout: 3000 });
    await expect(held.nth(0)).toContainText(a);
    await expect(held.nth(1)).toContainText(b);
    await shot(page, "UC-queue-9");
    await waitTranscript(topicId, (ls) => arrivalIdxs(ls, a).length >= 1 && arrivalIdxs(ls, b).length >= 1, 240000);
    await expect(page.locator('[data-act="interrupt"]')).toHaveCount(0, { timeout: 240000 });
    await page.waitForTimeout(3000);
    const lines = transcriptLines(topicId);
    const ia = arrivalIdxs(lines, a);
    const ib = arrivalIdxs(lines, b);
    expect(new Set(ia).size).toBe(1);
    expect(new Set(ib).size).toBe(1);
    const flat = (i: number) => JSON.stringify(lines[i]);
    const joined = ia[0] === ib[0];
    if (joined) expect(flat(ia[0]).indexOf(a)).toBeLessThan(flat(ia[0]).indexOf(b));
    else expect(ia[0]).toBeLessThan(ib[0]);
    const bubbles = await page.locator(".msg.user .bubble").allInnerTexts();
    expect(bubbles.findIndex((t) => t.includes(a))).toBeLessThanOrEqual(bubbles.findIndex((t) => t.includes(b)));
  } finally {
    await archive(topicId);
  }
});
