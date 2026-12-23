import { expect, test } from "@playwright/test";
import { openTopic, post, sideView, start } from "./helpers";

const themes = ["light", "dark"] as const;

for (const theme of themes) {
  test.describe(`screens, ${theme}`, () => {
    test.use({ colorScheme: theme });

    const shot = async (page: import("@playwright/test").Page, name: string) => {
      await page.waitForTimeout(500);
      await expect(page).toHaveScreenshot(`${name}-${theme}.png`, { mask: [page.locator(".age, .prw, .utip, .slot .sa")] });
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

    test("header, pool usage with its tooltip", async ({ page }, info) => {
      await start(page);
      await post(page, "/dev/usage", { model: "pool" });
      await page.reload();
      await (info.project.name === "desktop" ? page.locator("#upool").hover() : page.locator("#ustrip").click());
      await expect(page.locator("#utip .ur").first()).toContainText("Today");
      await page.waitForTimeout(500);
      await expect(page).toHaveScreenshot(`header-pool-${theme}.png`, { mask: [page.locator(".age, .prw, .slot .sa")] });
    });

    test("stats, pool usage", async ({ page }) => {
      await start(page);
      await post(page, "/dev/usage", { model: "pool" });
      await page.reload();
      await page.locator("#statsBtn").click();
      await expect(page.locator("#poolCard")).toBeVisible();
      await shot(page, "stats-pool");
    });

    test("switcher", async ({ page }) => {
      await start(page);
      await page.locator("#swBtn").dispatchEvent("click");
      await shot(page, "switcher");
    });

    test("background", async ({ page }) => {
      await start(page);
      await post(page, "/dev/bg", { thread_id: 10, running: 2 });
      await post(page, "/dev/bg", { thread_id: 9, running: 2 });
      await expect(page.locator('#slotbar .slot[data-topic="camera"] .spin.bg')).toBeVisible();
      await page.locator("#swBtn").dispatchEvent("click");
      await shot(page, "background");
    });

    test("sort", async ({ page }) => {
      await start(page);
      await page.locator("#gear").click();
      await page.locator("#helpBtn").click();
      await page.locator("#helpSort").click();
      await shot(page, "sort");
    });

    test("files panel", async ({ page }) => {
      await start(page);
      await sideView(page, "files");
      await expect(page.locator('#filesPanel [data-path="out/report.html"]')).toBeVisible();
      await shot(page, "files");
    });

    test("files preview", async ({ page }) => {
      await start(page);
      await sideView(page, "files");
      await page.locator('#filesPanel [data-path="out/notes.md"] .frn').click();
      await expect(page.locator("#filePreview h2")).toBeVisible();
      await shot(page, "files-preview");
    });

    test("earlier sessions", async ({ page }) => {
      await start(page);
      await page.locator("#history summary").click();
      await page.locator('.hs[data-transcript="101"] .hrow').click();
      await expect(page.locator('.hs[data-transcript="101"] .hbody .msg').first()).toBeVisible();
      await page.locator("#history").scrollIntoViewIfNeeded();
      await shot(page, "history");
    });

    test("app messages, folded and one open", async ({ page }) => {
      await start(page);
      await openTopic(page, "music");
      await page.locator(".msg.fromapp", { hasText: "Message from" }).locator("summary").click({ position: { x: 6, y: 6 } });
      await page.locator(".msg.fromapp").first().evaluate((el) => el.scrollIntoView({ block: "start" }));
      await shot(page, "app-messages");
    });

    test("topic info", async ({ page }) => {
      await start(page);
      await page.locator('.slot[data-topic="nier"]').click();
      await expect(page.locator("#crumb .area").first()).toHaveText("nier");
      await page.locator("#more").click();
      await page.locator("#topicInfo").click();
      await expect(page.locator("#infoGoal")).toHaveValue(/desktop client/);
      await shot(page, "info");
    });

    test("sort applied and accept all preview", async ({ page }) => {
      await start(page);
      await page.locator("#gear").click();
      await page.locator("#helpBtn").click();
      await page.locator("#helpSort").click();
      await page.locator("#acceptAllRun").click();
      await expect(page.locator("#acceptPreview")).toBeVisible();
      await shot(page, "sort-preview");
      await page.locator("#tabApplied").click();
      await expect(page.locator("#appliedList .sortr").first()).toBeVisible();
      await shot(page, "applied");
    });

    test("shortcuts", async ({ page }) => {
      await start(page);
      await page.locator("#gear").click();
      await page.locator("#helpBtn").click();
      await shot(page, "help");
    });
  });
}
