import { expect, test } from "@playwright/test";
import { post, start } from "./helpers";

const ago = (min: number) => Date.now() - min * 60000;

async function twoInNier(page: import("@playwright/test").Page) {
  await post(page, "/dev/item", { topic_id: 5, item: { thread_id: 7, kind: "permission", text: "Allow the hook test", short: "hook test", created: ago(60) } });
  await post(page, "/dev/item", { topic_id: 5, item: { thread_id: 6, kind: "check", text: "Does test 4 pass on the laptop?", short: "test 4 passes", created: ago(5) } });
}

test.describe("what waits on you opens its conversation", () => {
  test("a slot that needs you opens the thread it waits in, with its form, then the next one", async ({ page }) => {
    await start(page);
    await twoInNier(page);
    const slot = page.locator('.slot[data-topic="nier"]');
    await expect(slot.locator(".dot")).toBeVisible();
    await slot.click();
    await expect(page.locator("#crumb")).toContainText("permission hook waits for an answer");
    await expect(page.locator("#prompt .ptab.on")).toHaveText("Permission");
    await expect(page.locator("#prompt")).toBeInViewport();
    await slot.click();
    await expect(page.locator("#crumb")).toContainText("stage 0 engine spike");
    await expect(page.locator("#prompt .ptab.on")).toHaveText("Check");
    await slot.click();
    await expect(page.locator("#crumb")).toContainText("permission hook waits for an answer");
  });

  test("a topic that needs you, picked in topic search, opens the thread it waits in", async ({ page }) => {
    await start(page);
    await twoInNier(page);
    await page.keyboard.press("Control+k");
    await page.locator('.swopen[data-open="nier"]').click();
    await expect(page.locator("#crumb")).toContainText("permission hook waits for an answer");
    await expect(page.locator("#prompt .ptab.on")).toHaveText("Permission");
  });

  test("a blocked row in Other topics opens its thread with that form; its chevron still answers in place", async ({ page, isMobile }) => {
    await start(page);
    await page.locator('.slot[data-topic="nier"]').click();
    await expect(page.locator("#crumb .area").first()).toHaveText("nier");
    await page.locator(isMobile ? "#needChip" : "#todoBtn").click();
    const row = page.locator('#rb .ri[data-id="1"]');
    await row.locator(".chevb").click();
    await expect(row).toHaveClass(/open/);
    await row.locator(".rtx").click();
    await expect(page.locator("#crumb")).toContainText("backup timer fails at night");
    await expect(page.locator("#prompt .ptab.on")).toHaveText("Script");
    if (isMobile) await expect(page.locator("#rail")).not.toBeInViewport();
  });

  test("a topic heading under Blocked on you opens the thread it waits in", async ({ page, isMobile }) => {
    await start(page);
    await twoInNier(page);
    await page.locator(isMobile ? "#needChip" : "#todoBtn").click();
    await page.locator('#rb .th[data-topic="nier"]').first().click();
    await expect(page.locator("#crumb")).toContainText("permission hook waits for an answer");
    await expect(page.locator("#prompt .ptab.on")).toHaveText("Permission");
  });

  test("the amber count on Other topics opens the oldest waiting conversation, then the next", async ({ page, isMobile }) => {
    test.skip(isMobile, "the Other topics chip is not shown on a phone");
    await start(page);
    await page.locator("#todoB").click();
    await expect(page.locator("#crumb .area").first()).toHaveText("jetson");
    await expect(page.locator("#crumb")).toContainText("NVMe mount needs a sudo script");
    await page.locator("#todoB").click();
    await expect(page.locator("#crumb .area").first()).toHaveText("ciel");
    await expect(page.locator("#prompt .ptab.on")).toHaveText("Permission");
  });
});
