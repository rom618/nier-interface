import { expect, test } from "@playwright/test";
import { post, start } from "./helpers";

const SHOTS = process.env.SHOTS ?? "test-results";

for (const theme of ["light", "dark"] as const) {
  test.describe(`database update, ${theme}`, () => {
    test.use({ colorScheme: theme });

    test("UC-boot-1: while the server answers migrating the banner says the database is updating, not connection lost, and it goes away when the server is back", async ({ page }, info) => {
      await start(page);
      await expect(page.locator("#booting")).toHaveCount(0);

      await post(page, "/dev/boot", { step: "backup", done: 312 * 1024 ** 2, total: 1033 * 1024 ** 2, pending: [43] });
      const banner = page.locator("#booting");
      await expect(banner).toContainText("Updating the database");
      await expect(banner).toContainText("copying 312 / 1033 MB");
      await expect(banner).toHaveAttribute("title", /can take several minutes/);
      await expect(page.locator("#offline")).toHaveCount(0);
      await page.screenshot({ path: `${SHOTS}/boot-${theme}-${info.project.name}.png` });

      await post(page, "/dev/boot", { off: true });
      await expect(banner).toHaveCount(0, { timeout: 15000 });
      await expect(page.locator("#offline")).toHaveCount(0);
      await expect(page.locator(".slot[data-topic]").first()).toBeVisible();
    });

    test("UC-boot-2: a window opened while the server is migrating shows the banner and opens by itself once it is back", async ({ page }, info) => {
      await post(page, "/dev/reset", {});
      await post(page, "/dev/boot", { step: "migrate", pending: [43] });
      await page.goto("/");
      const banner = page.locator("#booting");
      await expect(banner).toContainText("Updating the database");
      await expect(banner).toContainText("applying 43");
      await expect(page.locator("#offline")).toHaveCount(0);
      await expect(page.locator(".slot[data-topic]")).toHaveCount(0);
      await page.screenshot({ path: `${SHOTS}/boot-open-${theme}-${info.project.name}.png` });

      await post(page, "/dev/boot", { off: true });
      await expect(banner).toHaveCount(0, { timeout: 15000 });
      await expect(page.locator(".slot[data-topic]").first()).toBeVisible();
      await expect(page.locator("#crumb")).toContainText("rabbit");
      await expect(page.locator("#offline")).toHaveCount(0);
    });
  });
}
