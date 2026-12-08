import { archive, expect, humanMessages, newTopic, openByName, shot, test, transcriptLines, waitTranscript } from "./live";

function textOf(l: any): string {
  const c = l?.message?.content;
  if (typeof c === "string") return c;
  if (Array.isArray(c)) return c.map((x: any) => (x?.type === "text" ? x.text : "")).join("");
  return "";
}

function arrivals(lines: any[], word: string): number {
  let n = 0;
  for (const l of lines) {
    if (l.type === "user" && !l.isMeta && textOf(l).includes(word)) n++;
    else if (l.type === "attachment" && l.attachment?.type === "queued_command" && JSON.stringify(l.attachment.prompt ?? "").includes(word)) n++;
  }
  return n;
}

async function press(page: any, text: string) {
  const box = page.locator("#msgbox");
  await box.click();
  await box.fill(text);
  await box.press("Enter");
}

test("UC-send-1: the bubble shows and the box clears within 300 ms while the worker is busy, and the message reaches the transcript exactly once", async ({ page }) => {
  const { topicId, name } = await newTopic("send1");
  try {
    await openByName(page, name);
    await press(page, "Use the Bash tool to run: sleep 30. Then reply with just: first-done");
    await expect(page.locator('[data-act="interrupt"]')).toBeVisible({ timeout: 120000 });
    const word = `QUICK${Date.now() % 100000}`;
    const box = page.locator("#msgbox");
    await box.click();
    await box.fill(`Reply with exactly the word ${word} and nothing else.`);
    const t0 = Date.now();
    await box.press("Enter");
    await expect(page.locator(".msg.user .bubble", { hasText: word })).toBeVisible({ timeout: 300 });
    await expect(box).toHaveValue("", { timeout: 300 });
    const took = Date.now() - t0;
    expect(took).toBeLessThan(300);
    await shot(page, "UC-send-1");
    await expect(page.locator(".msg.agent").filter({ hasText: word }).first()).toBeVisible({ timeout: 180000 });
    const lines = await waitTranscript(topicId, (ls) => arrivals(ls, word) >= 1, 60000);
    await page.waitForTimeout(3000);
    expect(arrivals(transcriptLines(topicId), word)).toBe(1);
    expect(lines.length).toBeGreaterThan(0);
    await expect(page.locator(".msg.user .bubble", { hasText: word })).toHaveCount(1);
  } finally {
    await archive(topicId);
  }
});

test("UC-send-2: two quick messages arrive in order, exactly once each", async ({ page }) => {
  const { topicId, name } = await newTopic("send2");
  try {
    await openByName(page, name);
    const a = `ALPHA${Date.now() % 100000}`;
    const b = `BRAVO${Date.now() % 100000}`;
    await press(page, `Note the word ${a}. Reply with just: ok`);
    await press(page, `Note the word ${b}. Reply with just: ok`);
    await waitTranscript(topicId, (ls) => arrivals(ls, a) >= 1 && arrivals(ls, b) >= 1, 180000);
    await expect(page.locator('[data-act="interrupt"]')).toHaveCount(0, { timeout: 180000 });
    await page.waitForTimeout(3000);
    const lines = transcriptLines(topicId);
    expect(arrivals(lines, a)).toBe(1);
    expect(arrivals(lines, b)).toBe(1);
    const idx = (w: string) => lines.findIndex((l) => (l.type === "user" && textOf(l).includes(w)) || (l.type === "attachment" && JSON.stringify(l.attachment?.prompt ?? "").includes(w)));
    expect(idx(a)).toBeLessThan(idx(b));
    const bubbles = await page.locator(".msg.user .bubble").allInnerTexts();
    expect(bubbles.filter((t) => t.includes(a))).toHaveLength(1);
    expect(bubbles.filter((t) => t.includes(b))).toHaveLength(1);
    expect(bubbles.findIndex((t) => t.includes(a))).toBeLessThan(bubbles.findIndex((t) => t.includes(b)));
    await shot(page, "UC-send-2");
  } finally {
    await archive(topicId);
  }
});

test("UC-send-3: the first message to a fresh topic is not lost", async ({ page }) => {
  const { topicId, name } = await newTopic("send3");
  try {
    await openByName(page, name);
    const word = `FRESH${Date.now() % 100000}`;
    await press(page, `Reply with exactly the word ${word} and nothing else.`);
    await expect(page.locator(".msg.agent").filter({ hasText: word }).first()).toBeVisible({ timeout: 150000 });
    await waitTranscript(topicId, (ls) => arrivals(ls, word) >= 1, 30000);
    await page.waitForTimeout(2000);
    expect(arrivals(transcriptLines(topicId), word)).toBe(1);
    await shot(page, "UC-send-3");
  } finally {
    await archive(topicId);
  }
});

test("UC-send-6: my multi-line message reaches the agent as the plain text I typed, not as a pasted block, and shows once", async ({ page }) => {
  const { topicId, name } = await newTopic("send6");
  try {
    await openByName(page, name);
    const word = `LINES${Date.now() % 100000}`;
    const text = `First line ${word}: é漢😀 "quoted" \\ back\n- a bullet\n\n  indented after a blank line\n!not a shell command\n${Array(200).fill("long").join(" ")}\nReply with just: ${word}-done`;
    await press(page, text);
    await expect(page.locator(".msg.agent").filter({ hasText: `${word}-done` }).first()).toBeVisible({ timeout: 150000 });
    const said = humanMessages(transcriptLines(topicId)).filter((t) => t.includes(word));
    expect(said, "byte-equal to what I typed").toEqual([text]);
    expect(said[0]).not.toContain("<pasted_content");
    await page.waitForTimeout(2000);
    const bubbles = await page.locator(".msg.user .bubble").allInnerTexts();
    expect(bubbles.filter((t) => t.includes(word)), "the echo is matched to my message: no second bubble").toHaveLength(1);
    await shot(page, "UC-send-6");
  } finally {
    await archive(topicId);
  }
});
