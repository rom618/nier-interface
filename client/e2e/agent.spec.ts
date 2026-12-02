import { expect, test } from "@playwright/test";
import { openTopic, post, sendMessage, start } from "./helpers";

test.describe("background list and side questions", () => {
  test("UC-bg-3: /tasks opens the column and lists the background shell as running", async ({ page }) => {
    await start(page);
    await openTopic(page, "nier");
    await post(page, "/dev/start-turn", {});
    await post(page, "/dev/shell", { command: "sleep 600" });
    await sendMessage(page, "/tasks");
    const row = page.locator("#agcol .agr.shell", { hasText: "sleep 600" });
    await expect(row).toBeVisible();
    await expect(row).toContainText("running");
  });

  test("UC-btw-2: /btw shows the overlay with a spinner, then the answer, and Space closes it", async ({ page }) => {
    await start(page);
    await openTopic(page, "nier");
    await post(page, "/dev/btw", { ms: 800 });
    await sendMessage(page, "/btw what is the cat called");
    await expect(page.locator("#side #btwSpin")).toBeVisible();
    await expect(page.locator("#side #btwAnswer")).toContainText("Miso");
    const before = await page.locator(".msg").count();
    await page.keyboard.press("Space");
    await expect(page.locator("#side")).toHaveCount(0);
    expect(await page.locator(".msg").count()).toBe(before);
  });

  test("UC-btw-2: a failing side question shows the reason, Esc closes", async ({ page }) => {
    await start(page);
    await openTopic(page, "nier");
    await sendMessage(page, "/btw fail");
    await expect(page.locator("#side #btwError")).toContainText("no session yet");
    await page.keyboard.press("Escape");
    await expect(page.locator("#side")).toHaveCount(0);
  });
});
