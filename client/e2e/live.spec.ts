import { expect, test } from "@playwright/test";
import { openTopic, post, start } from "./helpers";

test.describe("live agent", () => {
  test("a working agent shows live activity and sub-agents, their transcript opens", async ({ page, isMobile }) => {
    await start(page);
    await post(page, "/dev/start-turn", {});
    await openTopic(page, "nier");
    await expect(page.locator("#act .av")).toBeVisible();
    await expect(page.locator("#act .am")).toContainText("tokens");
    await expect(page.locator("#act .btn", { hasText: "Interrupt" })).toBeVisible();
    await expect(page.locator("#agChip")).toBeVisible({ timeout: 8000 });
    if (isMobile) await page.locator("#agChip").click();
    const row = page.locator("#agbody .agr").first();
    await expect(row).toBeVisible({ timeout: 8000 });
    await row.click();
    await expect(page.locator("#agview")).toBeVisible();
    await expect(page.locator("#agview .agmeta")).toContainText("Explore");
    await page.locator("#agBack").click();
    await expect(page.locator("#agview")).toHaveCount(0);
  });

  test("a new blocking item in another topic reaches the rail and the slot mark", async ({ page }) => {
    await start(page);
    await post(page, "/dev/simulate", { kind: "other" });
    await expect(page.locator(".slot[data-topic='kuro'] .dot")).toBeVisible();
  });

  test("stats screen shows the week, topics and the ledger", async ({ page }) => {
    await start(page);
    await page.locator("#statsBtn").click();
    await expect(page.locator("#weekCard")).toContainText("56%");
    await expect(page.locator("#topicTable")).toContainText("Outside Nier");
    await page.locator("#acctSeg button", { hasText: "Rom Ciel" }).click();
    await expect(page.locator("#weekCard")).toContainText("19%");
    await page.locator("#ledgerBox summary").click();
    await expect(page.locator("#ledger")).toContainText("Capacity");
    await page.locator("#statsBtn").click();
    await expect(page.locator("#v-chat")).toBeVisible();
  });
});
