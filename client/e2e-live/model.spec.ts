import { archive, expect, newTopic, openByName, paneInfo, press, shot, test, workerName } from "./live";

test("UC-model-1: effort high on an idle Haiku topic restarts the worker, the chip shows model, effort and context, and it still remembers a word given before", async ({ page }) => {
  const { topicId, name } = await newTopic("model1");
  try {
    await openByName(page, name);
    const code = `CODEWORD${Date.now() % 1000000}`;
    await press(page, `Remember this code word: ${code}. Reply with just: noted`);
    await expect(page.locator(".msg.agent").filter({ hasText: /noted/i }).first()).toBeVisible({ timeout: 150000 });
    await expect(page.locator('[data-act="interrupt"]')).toHaveCount(0, { timeout: 60000 });
    const chip = page.locator("#metaChip");
    await expect(chip).toBeVisible({ timeout: 30000 });
    await expect(chip.locator(".mm")).toHaveText(/haiku/i, { timeout: 30000 });
    await expect(chip.locator(".me")).not.toHaveText("", { timeout: 30000 });
    await expect(chip.locator(".mp")).toHaveText(/^\d+%$/, { timeout: 30000 });
    const before = paneInfo(workerName());
    await shot(page, "UC-model-1-before");
    await chip.click();
    await expect(page.locator("#meta")).toBeVisible();
    await page.locator('#meta [data-effort="high"]').click();
    await expect(page.locator('#meta [data-effort="high"]')).toHaveAttribute("aria-checked", "true", { timeout: 5000 });
    await page.keyboard.press("Escape");
    await expect(chip.locator(".me")).toHaveText("high", { timeout: 30000 });
    await expect(async () => {
      const after = paneInfo(workerName());
      expect(after.pid !== before.pid || after.cmd !== before.cmd).toBe(true);
      expect(after.cmd).toMatch(/effort[ =]high/);
    }).toPass({ timeout: 30000 });
    await shot(page, "UC-model-1-after");
    await press(page, "What was the code word I gave you? Reply with only the code word.");
    await expect(page.locator(".msg.agent").filter({ hasText: code }).first()).toBeVisible({ timeout: 150000 });
    await expect(chip.locator(".me")).toHaveText("high");
    await shot(page, "UC-model-1");
  } finally {
    await archive(topicId);
  }
});
