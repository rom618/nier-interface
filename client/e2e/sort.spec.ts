import { expect, test } from "@playwright/test";
import { openTopic, start } from "./helpers";

test.describe("sort, engine and usage", () => {
  test("Sort lists proposals by action with the reason; accept, edit, refuse, accept all", async ({ page }) => {
    await start(page);
    await page.locator("#swBtn").click();
    await page.locator("#swSort").click();
    await expect(page.locator("#v-sort h2")).toHaveText("Sort");
    await expect(page.locator('[data-group="area"]')).toContainText("Recurring machine, many sessions over weeks");
    await expect(page.locator('[data-group="merge_into"] .tag')).toHaveText("ciel");
    await page.locator('[data-group="archive"] [data-act="accept"]').click();
    await expect(page.locator('[data-group="archive"]')).toHaveCount(0);
    await page.locator('[data-group="rename"]').getByRole("button", { name: "Edit" }).click();
    await page.getByLabel("Target").fill("audit-october-2026");
    await page.locator('[data-group="rename"] [data-act="accept"]').click();
    await expect(page.locator('[data-group="rename"]')).toHaveCount(0);
    await page.locator('[data-group="merge_into"] [data-act="refuse"]').click();
    await expect(page.locator('[data-group="merge_into"]')).toHaveCount(0);
    await page.locator('[data-group="area"] [data-act="accept-all"]').click();
    await expect(page.locator("#v-sort")).toContainText("Nothing to sort");
    await page.locator("#sortBack").click();
    await expect(page.locator("#v-chat")).toBeVisible();
  });

  test("Sort is also reachable from the shortcuts", async ({ page }) => {
    await start(page);
    await page.locator("#gear").click();
    await page.locator("#helpBtn").click();
    await page.locator("#helpSort").click();
    await expect(page.locator("#v-sort")).toBeVisible();
  });

  test("a pi topic says it has no permission prompts; the engine picker switches it", async ({ page }) => {
    await start(page);
    await openTopic(page, "kuro");
    await expect(page.locator("#engineNote")).toBeVisible();
    await expect(page.locator("#engineNote")).toHaveText("pi, no permission prompts");
    await page.locator("#more").click();
    await expect(page.locator('[data-engine="pi"]')).toHaveAttribute("aria-checked", "true");
    await page.locator('[data-engine="claude-code"]').click();
    await expect(page.locator("#engineNote")).toBeHidden();
    const topics = await (await page.request.get("/api/topics")).json();
    expect(topics.find((t: { name: string }) => t.name === "kuro").engine).toBe("claude-code");
  });

  test("usage bars show 5h and 7d per account, month in the tooltip", async ({ page, isMobile }) => {
    await start(page);
    if (isMobile) {
      await expect(page.locator("#ustrip .ub")).toHaveCount(4);
      await page.locator("#ustrip").click();
    } else {
      await expect(page.locator(".ua").first().locator(".ubr")).toHaveCount(2);
      await page.locator(".ua").first().hover();
    }
    await expect(page.locator("#utip")).toContainText("month");
  });
});
