import { archive, expect, newTopic, openByName, say, shot, test } from "./live";

const idle = (page: any) => expect(page.locator('[data-act="interrupt"]')).toHaveCount(0, { timeout: 120000 });

test('UC-rewind-1: after rewinding to before "remember B" the worker answers A when asked what it was told to remember last', async ({ page }) => {
  const { topicId, name } = await newTopic("rw");
  try {
    await openByName(page, name);
    await say(page, "remember A. Reply with just: ok");
    await expect(page.locator(".msg.agent").first()).toBeVisible({ timeout: 120000 });
    await idle(page);
    await say(page, "remember B. Reply with just: ok");
    await expect(page.locator(".msg.agent")).toHaveCount(2, { timeout: 120000 });
    await idle(page);

    await page.locator("#msgbox").click();
    await expect(page.locator("#msgbox")).toHaveValue("");
    await page.keyboard.press("Escape");
    await page.keyboard.press("Escape");
    await expect(page.locator("#rw")).toBeVisible({ timeout: 5000 });
    await page.locator("#rwres .hsr", { hasText: "remember B" }).click();
    const rwc = page.locator("#rwc");
    await expect(rwc).toBeVisible({ timeout: 10000 });
    await expect(rwc).toContainText("2 later messages");
    await shot(page, "UC-rewind-1-dry");
    await rwc.getByRole("button", { name: "Restore" }).click();

    await expect(page.locator("#rw")).toHaveCount(0, { timeout: 15000 });
    await expect(page.locator("#msgbox")).toHaveValue(/remember B/, { timeout: 10000 });
    await expect(page.locator(".msg", { hasText: "remember B" })).toHaveCount(0);
    await expect(page.locator(".msg", { hasText: "remember A" }).first()).toBeVisible();
    await shot(page, "UC-rewind-1-restored");

    await page.locator("#msgbox").fill("");
    await say(page, "what did I ask you to remember last? answer with one letter");
    const reply = page.locator(".msg.agent").last();
    await expect(reply).toContainText(/\bA\b/, { timeout: 150000 });
    await idle(page);
    const text = await page.locator(".msg.agent").last().innerText();
    expect(text).toMatch(/\bA\b/);
    expect(text).not.toMatch(/\bB\b/);
    await shot(page, "UC-rewind-1");
  } finally {
    await archive(topicId);
  }
});
