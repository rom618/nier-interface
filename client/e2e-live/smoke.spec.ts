import { archive, expect, newTopic, openByName, say, shot, test } from "./live";

test("UC-live-0: a Haiku worker answers and the reply shows in the real UI", async ({ page }) => {
  const { topicId, name } = await newTopic("live0");
  try {
    await openByName(page, name);
    const word = `PONG${Date.now() % 100000}`;
    await say(page, `Reply with exactly the word ${word} and nothing else.`);
    await expect(page.locator(".msg.user .bubble").first()).toContainText(word);
    await expect(page.locator(".msg.agent").filter({ hasText: word }).first()).toBeVisible({ timeout: 120000 });
    await shot(page, "UC-live-0");
  } finally {
    await archive(topicId);
  }
});
