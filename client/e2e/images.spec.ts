import { expect, test } from "@playwright/test";
import { post, start } from "./helpers";

test.describe("images", () => {
  test("UC-images-1: an image a message names shows as a thumbnail that opens a zoomable viewer", async ({ page }) => {
    await start(page);
    await post(page, "/api/threads/1/messages", { text: "what do you see in @out/chart.png ?" });
    const thumb = page.locator('.msg.user .thumb[data-path="out/chart.png"]').last();
    await expect(thumb.locator("img")).toBeVisible();
    await thumb.click();
    const box = page.locator("#lightbox");
    await expect(box).toBeVisible();
    await expect(box).toContainText("chart.png");
    await expect(page.locator("#lbPct")).toHaveText("100%");
    await page.getByRole("button", { name: "Zoom in" }).click();
    await expect(page.locator("#lbPct")).toHaveText("125%");
    const stage = box.locator(".lbstage");
    const b = await stage.boundingBox();
    await page.mouse.move(b!.x + b!.width / 2, b!.y + b!.height / 2);
    await page.mouse.wheel(0, -100);
    await expect(page.locator("#lbPct")).not.toHaveText("125%");
    await page.locator("#lbFit").click();
    await expect(page.locator("#lbPct")).toHaveText("100%");
    await page.keyboard.press("Escape");
    await expect(box).toHaveCount(0);
  });

  test("UC-images-2: a path outside the topic folder gets no thumbnail", async ({ page }) => {
    await start(page);
    await post(page, "/api/threads/1/messages", { text: "not this one /etc/x.png or src/logo.png" });
    await expect(page.locator(".msg.user").last()).toContainText("not this one");
    await expect(page.locator(".msg.user").last().locator(".thumb")).toHaveCount(0);
  });
});
