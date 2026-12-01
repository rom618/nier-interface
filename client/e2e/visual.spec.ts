import { expect, test } from "@playwright/test";
import { start } from "./helpers";

const themes = ["light", "dark"] as const;

for (const theme of themes) {
  test.describe(`screens, ${theme}`, () => {
    test.use({ colorScheme: theme });

    const shot = async (page: import("@playwright/test").Page, name: string) => {
      await page.waitForTimeout(500);
      await expect(page).toHaveScreenshot(`${name}-${theme}.png`, { mask: [page.locator(".age, .prw, .utip")] });
    };

    test("conversation with the blocking prompt", async ({ page }) => {
      await start(page);
      await shot(page, "chat");
    });

    test("backend unreachable keeps the header inside the window", async ({ page }, info) => {
      if (info.project.name === "desktop") await page.setViewportSize({ width: 2000, height: 1230 });
      await page.route("**/api/**", (r) => r.abort());
      await page.goto("/");
      await expect(page.locator("#offline")).toBeVisible();
      const box = await page.evaluate(() => ({
        sw: document.documentElement.scrollWidth,
        cw: document.documentElement.clientWidth,
        brand: document.querySelector(".brand")!.getBoundingClientRect().left,
        gear: document.querySelector("#gear")!.getBoundingClientRect().right,
      }));
      expect(box.sw).toBe(box.cw);
      expect(box.brand).toBeGreaterThanOrEqual(16);
      expect(box.cw - box.gear).toBeGreaterThanOrEqual(8);
      await shot(page, "offline");
    });

    test("stats", async ({ page }) => {
      await start(page);
      await page.locator("#statsBtn").click();
      await shot(page, "stats");
    });

    test("switcher", async ({ page }) => {
      await start(page);
      await page.locator("#swBtn").click();
      await shot(page, "switcher");
    });

    test("sort", async ({ page }) => {
      await start(page);
      await page.locator("#gear").click();
      await page.locator("#helpBtn").click();
      await page.locator("#helpSort").click();
      await shot(page, "sort");
    });

    test("shortcuts", async ({ page }) => {
      await start(page);
      await page.locator("#gear").click();
      await page.locator("#helpBtn").click();
      await shot(page, "help");
    });
  });
}
