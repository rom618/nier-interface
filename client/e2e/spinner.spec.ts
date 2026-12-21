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

const slot = (topic: string) => `#slotbar .slot[data-topic="${topic}"]`;

test.describe("quieter spinner for background work", () => {
  test("an idle topic with sub-agents running shows the quiet spinner, and loses it when they end", async ({ page }) => {
    await start(page);
    await post(page, "/dev/bg", { thread_id: 10, running: 2 });
    const quiet = page.locator(`${slot("music")} .spin.bg`);
    await expect(quiet).toBeVisible();
    await expect(page.locator(`${slot("music")} .spin:not(.bg)`)).toHaveCount(0);
    await expect(page.locator(slot("music"))).toHaveAttribute("title", /in background/);
    await expect(quiet).toHaveAttribute("title", /in the background/);
    await post(page, "/dev/bg", { thread_id: 10, running: 0 });
    await expect(quiet).toHaveCount(0);
  });

  test("a worker going cold drops the quiet spinner", async ({ page }) => {
    await start(page);
    await post(page, "/dev/bg", { thread_id: 10, running: 1 });
    await expect(page.locator(`${slot("music")} .spin.bg`)).toBeVisible();
    await post(page, "/dev/worker", { thread_id: 10, state: "cold" });
    await expect(page.locator(`${slot("music")} .spin.bg`)).toHaveCount(0);
  });

  test("after a reload the snapshot brings the quiet spinner back", async ({ page }) => {
    await start(page);
    await post(page, "/dev/bg", { thread_id: 10, running: 2 });
    await expect(page.locator(`${slot("music")} .spin.bg`)).toBeVisible();
    await page.reload();
    await expect(page.locator(`${slot("music")} .spin.bg`)).toBeVisible();
  });

  test("your turn and background show side by side", async ({ page }) => {
    await start(page);
    await post(page, "/dev/bg", { thread_id: 9, running: 2 });
    await expect(page.locator(`${slot("camera")} .spin.bg`)).toBeVisible();
    await expect(page.locator(`${slot("camera")} .dot.new`)).toBeVisible();
    await expect(page.locator(slot("camera"))).toHaveAttribute("title", /your turn, 2 in background/);
  });
});
