import { expect, test } from "@playwright/test";
import { openTopic, post, sendMessage, start } from "./helpers";

test.describe("background list and side questions", () => {
  test("UC-bg-3: /tasks opens the column and lists the background shell as running", async ({ page }) => {
    await start(page);
    await openTopic(page, "nier");
    await post(page, "/dev/start-turn", {});
    await post(page, "/dev/shell", { command: "sleep 600" });
    await sendMessage(page, "/tasks");
    const row = page.locator("#agcol .agr.shell", { hasText: "sleep 600" });
    await expect(row).toBeVisible();
    await expect(row).toContainText("running");
  });

  test("UC-btw-2: /btw shows the overlay with a spinner, then the answer, and Space closes it", async ({ page }) => {
    await start(page);
    await openTopic(page, "nier");
    await post(page, "/dev/btw", { ms: 800 });
    await sendMessage(page, "/btw what is the cat called");
    await expect(page.locator("#side #btwSpin")).toBeVisible();
    await expect(page.locator("#side #btwAnswer")).toContainText("Miso");
    const before = await page.locator(".msg").count();
    await page.keyboard.press("Space");
    await expect(page.locator("#side")).toHaveCount(0);
    expect(await page.locator(".msg").count()).toBe(before);
  });

  test("UC-btw-2: a failing side question shows the reason, Esc closes", async ({ page }) => {
    await start(page);
    await openTopic(page, "nier");
    await sendMessage(page, "/btw fail");
    await expect(page.locator("#side #btwError")).toContainText("no session yet");
    await page.keyboard.press("Escape");
    await expect(page.locator("#side")).toHaveCount(0);
  });
});

test.describe("left column views", () => {
  test("UC-bg-5: the left column is always shown on the desktop, Tasks & background by default, with nothing to fold it", async ({ page, isMobile }) => {
    test.skip(isMobile, "the phone keeps the full-screen column");
    await start(page);
    await expect(page.locator("#agcol .agin")).toBeVisible();
    await expect(page.locator("#tabAgents")).toHaveAttribute("aria-pressed", "true");
    await expect(page.locator("#agcol")).toContainText("Nothing in the background");
    await expect(page.locator("#agClose, #agStrip")).toHaveCount(0);
    await page.locator("#agChip").click();
    await expect(page.locator("#agcol .agin")).toBeVisible();
    await page.locator("#agChip").click();
    await expect(page.locator("#agcol .agin")).toBeVisible();
  });

  test("UC-bg-5: the background and files chips switch what the left column shows, in the same place", async ({ page, isMobile }) => {
    test.skip(isMobile, "the phone keeps the full-screen column");
    await start(page);
    const col = await page.locator("#agcol").boundingBox();
    await page.locator("#filesChip").click();
    await expect(page.locator("#agcol #filesPanel")).toBeVisible();
    await expect(page.locator("#filesChip")).toHaveAttribute("aria-pressed", "true");
    await expect(page.locator("#agChip")).toHaveAttribute("aria-pressed", "false");
    expect(await page.locator("#agcol").boundingBox()).toEqual(col);
    await page.locator("#filesChip").click();
    await expect(page.locator("#agcol #filesPanel")).toBeVisible();
    await page.locator("#agChip").click();
    await expect(page.locator("#filesPanel")).toHaveCount(0);
    await expect(page.locator("#agcol .bgh, #agcol .swg").first()).toBeVisible();
    await expect(page.locator("#agChip")).toHaveAttribute("aria-pressed", "true");
  });

  test("UC-bg-5: each thread keeps the view last chosen, also after a reload", async ({ page, isMobile }) => {
    test.skip(isMobile, "the phone keeps the full-screen column");
    await start(page);
    await openTopic(page, "nier");
    await page.locator("#filesChip").click();
    await expect(page.locator("#agcol #filesPanel")).toBeVisible();
    await openTopic(page, "camera");
    await expect(page.locator("#tabAgents")).toHaveAttribute("aria-pressed", "true");
    await expect(page.locator("#filesPanel")).toHaveCount(0);
    await openTopic(page, "nier");
    await expect(page.locator("#agcol #filesPanel")).toBeVisible();
    await page.reload();
    await expect(page.locator(".slot[data-topic]").first()).toBeVisible();
    await openTopic(page, "nier");
    await expect(page.locator("#tabFiles")).toHaveAttribute("aria-pressed", "true");
    await expect(page.locator("#agcol #filesPanel")).toBeVisible();
  });

  test("UC-bg-5: on the phone the chips still open the column full screen and Collapse goes back", async ({ page, isMobile }) => {
    test.skip(!isMobile, "phone layout");
    await start(page);
    await expect(page.locator("#agcol")).toBeHidden();
    await page.locator("#filesChip").click();
    await expect(page.locator("#agcol #filesPanel")).toBeVisible();
    await page.locator("#agClose").click();
    await expect(page.locator("#agcol")).toBeHidden();
  });
});
