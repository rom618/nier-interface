import { expect, test } from "@playwright/test";
import { openTopic, start } from "./helpers";

const SHOTS = "/home/dev/.cache/nier/topics/75/tmp/search-all";

test.describe("search in all conversations", () => {
  test.skip(({ isMobile }) => isMobile, "desktop surface");

  test("UC-search-all-1: text that names no topic lists hits from every conversation; Enter opens the thread on the message", async ({ page }) => {
    await start(page);
    await openTopic(page, "ciel");
    await page.keyboard.press("Control+k");
    await page.locator("#swq").fill("package lock");
    const all = page.locator("#swAll");
    await expect(all.locator(".swg")).toHaveText("Search in all conversations");
    const hit = all.locator(".swhit").first();
    await expect(hit).toContainText("rabbit › backup timer fails at night");
    await expect(hit).toContainText("still holds the package lock");
    await page.screenshot({ path: `${SHOTS}/switcher-hits.png` });
    await page.keyboard.press("ArrowDown");
    await expect(hit).toHaveClass(/sel/);
    await page.keyboard.press("Enter");
    await expect(page.locator("#sw")).toHaveCount(0);
    await expect(page.locator("#crumb")).toContainText("rabbit");
    const jumped = page.locator("#inner > .msg.jumped");
    await expect(jumped).toContainText("still holds the package lock");
    await expect(jumped).toBeInViewport();
  });

  test("UC-search-all-2: a hit in an earlier session opens that session and loads it up to the message", async ({ page }) => {
    await start(page);
    await openTopic(page, "ciel");
    await page.keyboard.press("Control+k");
    await page.locator("#swq").fill("question 201 of session 103");
    const hit = page.locator("#swAll .swhit").first();
    await expect(hit).toContainText("Question 201 of session 103");
    await hit.locator(".swopen").click();
    await expect(page.locator("#history")).toHaveAttribute("open", "");
    const jumped = page.locator('.hs[data-transcript="103"] .msg.jumped');
    await expect(jumped).toContainText("Question 201 of session 103");
    await expect(jumped).toBeInViewport();
    await page.screenshot({ path: `${SHOTS}/jumped-session.png` });
  });

  test("UC-search-all-3: a session title hit marks the session; a topic name shows no conversation search", async ({ page }) => {
    await start(page);
    await page.keyboard.press("Control+k");
    await page.locator("#swq").fill("rabbit");
    await expect(page.locator('[data-open="rabbit"]')).toBeVisible();
    await expect(page.locator("#swAll")).toHaveCount(0);
    await page.locator("#swq").fill("long backup investigation");
    const hit = page.locator("#swAll .swhit").first();
    await expect(hit).toContainText("session");
    await hit.locator(".swopen").click();
    await expect(page.locator('.hs.jumped[data-transcript="103"]')).toBeVisible();
    await page.locator("#history").evaluate((d) => d.removeAttribute("open"));
    await page.keyboard.press("Control+k");
    await page.locator("#swq").fill("zzqx nothing");
    await expect(page.locator("#swAll .swg")).toHaveText("No match in any conversation");
  });
});
