import { expect, test } from "@playwright/test";
import { post, start } from "./helpers";

const spin = '#slotbar .slot[data-topic="aether"] .spin';

test.describe("slot spinner", () => {
  test("a missed worker update is resynced when the server says the stream lagged", async ({ page }) => {
    await start(page);
    await expect(page.locator(spin)).toBeVisible();
    await page.waitForTimeout(1000);
    await post(page, "/dev/worker-quiet", { thread_id: 8, state: "warm" });
    await page.waitForTimeout(1000);
    await expect(page.locator(spin)).toBeVisible();
    await post(page, "/dev/lagged", { skipped: 3 });
    await expect(page.locator(spin)).toHaveCount(0);
  });

  test("after a stream reconnect the spinners and the slots match the server", async ({ page }) => {
    await start(page);
    await expect(page.locator(spin)).toBeVisible();
    await expect(page.locator('#slotbar .slot[data-topic="kiosk"]')).toBeVisible();
    await post(page, "/dev/worker-quiet", { thread_id: 8, state: "warm" });
    await post(page, "/dev/slots-quiet", { slots: [1, 2, 5, 6, 7, 9, 3, 4, null, null, null, 8, null, null, null, null, null, null, null, null] });
    await post(page, "/dev/drop-stream", {});
    await expect(page.locator(spin)).toHaveCount(0);
    await expect(page.locator('#slotbar .slot[data-topic="kiosk"]')).toHaveCount(0);
  });
});
