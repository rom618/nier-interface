import { archive, arrivalIdxs, expect, newTopic, openByName, say, shot, test, transcriptLines, waitTranscript } from "./live";

const ASK =
  "Use the AskUserQuestion tool to ask me one question (header Color): which color, options Red and Blue. " +
  "Do nothing else until I answer.";

const denied = (lines: any[]) => lines.some((l) => l.type === "user" && JSON.stringify(l.message?.content ?? "").includes("The person wrote a message instead of answering this form"));

async function run(page: any, uc: string) {
  const { topicId, name } = await newTopic("takeover");
  try {
    await openByName(page, name);
    await say(page, ASK);
    await expect(page.locator("#prompt .ptab", { hasText: "Color" })).toBeVisible({ timeout: 120000 });
    const word = `GREEN${Date.now() % 1000000}`;
    const box = page.locator("#msgbox");
    await box.click();
    await box.fill(`stop, use green instead. Reply with one short sentence that contains the word green and the token ${word}.`);
    await shot(page, `${uc}-typed`);
    await box.press("Enter");
    await expect(page.locator("#prompt")).toHaveCount(0, { timeout: 10000 });
    const lines = await waitTranscript(topicId, denied, 60000);
    expect(denied(lines)).toBe(true);
    await expect(page.locator(".msg.agent").filter({ hasText: word }).first()).toBeVisible({ timeout: 120000 });
    const all = transcriptLines(topicId);
    const arrived = arrivalIdxs(all, word);
    expect(arrived.length).toBeGreaterThan(0);
    const reply = all.findIndex((l, i) => i > arrived[0] && l.type === "assistant" && JSON.stringify(l.message?.content ?? "").includes(word));
    expect(reply).toBeGreaterThan(arrived[0]);
    await shot(page, uc);
  } finally {
    await archive(topicId);
  }
}

test("UC-takeover-5: a message sent over an open form closes it as overtaken and the agent's first reply addresses the message", async ({ page }) => {
  await run(page, "UC-takeover-5");
});
