import { expect, test } from "@playwright/test";
import { openTopic, post, start } from "./helpers";

const THREAD = 6;

test.describe("catching up after a restart", () => {
  test("the thread shows the share of the transcript read, without Interrupt, and drops the line at the end", async ({ page }) => {
    await start(page);
    await openTopic(page, "nier");
    await post(page, "/dev/catch-up", { thread_id: THREAD, done: 420, total: 1000 });
    const av = page.locator("#act .av");
    await expect(av).toHaveText("Catching up\u2026 42%");
    await expect(av).toHaveAttribute("title", "Nier is reading what the agent did while it restarted");
    await expect(page.locator('#act [data-act="interrupt"]')).toHaveCount(0);
    await expect(page.locator("#act .acur")).toHaveText("");
    await post(page, "/dev/catch-up", { thread_id: THREAD, done: 960, total: 1000 });
    await expect(av).toHaveText("Catching up\u2026 96%");
    await post(page, "/dev/catch-up", { thread_id: THREAD });
    await expect(page.locator("#act")).toHaveCount(0);
  });

  test("a reload while catching up shows the same line from the activity route", async ({ page }) => {
    await start(page);
    await openTopic(page, "nier");
    await post(page, "/dev/catch-up", { thread_id: THREAD, done: 1, total: 4 });
    await expect(page.locator("#act .av")).toHaveText("Catching up\u2026 25%");
    await page.reload();
    await expect(page.locator("#act .av")).toHaveText("Catching up\u2026 25%");
  });
});
