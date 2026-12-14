import { expect, test } from "@playwright/test";
import { start } from "./helpers";

test.describe("settings", () => {
  test("UC-settings-1: the gear opens Settings; theme, transparency, text size and command details stick after a reload", async ({ page }) => {
    await start(page);
    await page.locator("#gear").click();
    await expect(page.locator("#v-settings h2")).toHaveText("Settings");
    await page.locator('#setTheme [data-v="dark"]').click();
    await expect(page.locator("html")).toHaveAttribute("data-theme", "dark");
    await page.locator('#setGlass [data-v="strong"]').click();
    await expect(page.locator("html")).toHaveAttribute("data-glass", "strong");
    await page.locator('#setText [data-v="large"]').click();
    expect(await page.evaluate(() => getComputedStyle(document.documentElement).fontSize)).toBe("17.5px");
    await page.locator('#setDetail [data-v="open"]').click();
    await expect(page.locator("#setServer")).toContainText("Server running");
    await page.reload();
    await expect(page.locator("html")).toHaveAttribute("data-theme", "dark");
    await expect(page.locator("html")).toHaveAttribute("data-glass", "strong");
    expect(await page.evaluate(() => getComputedStyle(document.documentElement).fontSize)).toBe("17.5px");
    expect(await page.evaluate(() => getComputedStyle(document.querySelector(".app")!).backgroundColor)).toMatch(/rgba\(.*, 0\.5\)|color\(srgb .* \/ 0\.5\)/);
    await expect(page.locator(".tools").first()).toHaveAttribute("open", "");
    await page.locator("#gear").click();
    await expect(page.locator("#v-settings")).toBeVisible();
    await page.locator('#setGlass [data-v="off"]').click();
    await expect(page.locator("html")).not.toHaveAttribute("data-glass", /.*/);
    await page.locator("#gear").click();
    await expect(page.locator("#v-settings")).toHaveCount(0);
  });

  test("UC-update-5: no update row when the machine does not update itself", async ({ page }) => {
    await start(page);
    await page.locator("#gear").click();
    await expect(page.locator("#setServer")).toContainText("Server running");
    await expect(page.locator("#updateBtn")).toHaveCount(0);
    await expect(page.locator("#v-settings")).not.toContainText("Version");
  });

  test("UC-update-6: the button shows when a newer build exists, a click posts and shows Updating", async ({ page }) => {
    await start(page);
    await page.request.post("/dev/update", { data: { enabled: true, current: "aaaa", latest: "bbbb", available: true } });
    await page.locator("#gear").click();
    await expect(page.locator("#v-settings")).toContainText("Version aaaa");
    await expect(page.locator("#updateBtn")).toHaveText("Update to bbbb");
    await page.locator("#updateBtn").click();
    await expect(page.locator("#updateBtn")).toHaveText("Updating...");
    await expect(page.locator("#updateBtn")).toBeDisabled();
    await page.request.post("/dev/update", { data: { state: { state: "rolled_back", build: "bbbb", step: "health", error: "health: late", at: 1 } } });
    await expect(page.locator("#v-settings")).toContainText("Update rolled back: health: late", { timeout: 8000 });
    await expect(page.locator("#updateBtn")).toHaveText("Update to bbbb");
  });
});
