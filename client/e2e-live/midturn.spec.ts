import { archive, arrivalIdxs, expect, newTopic, openByName, shot, startBusy, test, textOf, transcriptLines, turnEndIdxs, waitUntil } from "./live";

const word = (p: string) => `${p}${Date.now() % 1000000}`;

test("UC-queue-10: a message typed during a long Bash reaches Claude Code at once, which moves the command to the background and answers before the command ends", async ({ page }) => {
  test.skip(!!process.env.NIER_HOLD_ENGINES, "the hold is on for this run");
  const { topicId, name } = await newTopic("midturn");
  try {
    await openByName(page, name);
    await startBusy(page);
    const slowAt = (ls: any[]) => ls.findIndex((l) => l.type === "user" && textOf(l).includes("time.sleep"));
    await waitUntil(() => transcriptLines(topicId).some((l) => l.type === "assistant" && JSON.stringify(l.message?.content ?? "").includes("time.sleep")), 60000, "the slow command started");
    const sent = Date.now();
    const w = word("MIDTURN");
    const box = page.locator("#msgbox");
    await box.click();
    await box.fill(`Reply with exactly the word ${w} and nothing else.`);
    await box.press("Enter");
    await expect(page.locator("[data-held]")).toHaveCount(0);
    await waitUntil(() => transcriptLines(topicId).some((l) => l.type === "queue-operation" && l.operation === "enqueue" && String(l.content ?? "").includes(w)), 10000, "the message handed to Claude Code");
    const moved = (ls: any[]) => ls.some((l) => l.type === "user" && /Command was (manually backgrounded by user|moved to the background)/.test(JSON.stringify(l.message?.content ?? "")));
    await waitUntil(() => moved(transcriptLines(topicId)), 30000, "the command moved to the background");
    await waitUntil(() => arrivalIdxs(transcriptLines(topicId), w).length > 0, 20000, "the message reached the agent");
    await expect(page.locator(".msg.agent").filter({ hasText: w }).first()).toBeVisible({ timeout: 60000 });
    expect(Date.now() - sent).toBeLessThan(40000);
    const all = transcriptLines(topicId);
    expect(arrivalIdxs(all, w)).toHaveLength(1);
    expect(turnEndIdxs(all).filter((i) => i > slowAt(all) && i < arrivalIdxs(all, w)[0])).toHaveLength(0);
    await expect(page.locator(".msg.user .bubble", { hasText: w })).toHaveCount(1);
    await shot(page, "UC-queue-10");
  } finally {
    await archive(topicId);
  }
});
