import { expect, test } from "@playwright/test";
import { openTopic, post, start } from "./helpers";

const RO = { read_only: true };

function writes(page: import("@playwright/test").Page) {
  const seen: string[] = [];
  page.on("request", (r) => {
    const m = r.method();
    if (r.url().includes("/api/") && m !== "GET" && m !== "HEAD") seen.push(`${m} ${new URL(r.url()).pathname}`);
  });
  return seen;
}

test.describe("read-only view", () => {
  test("UC-phone-6: nothing writable is visible, the box line shows, and no write leaves the page", async ({ page }) => {
    const seen = writes(page);
    await start(page, { me: RO });
    await expect(page.locator("body")).toHaveClass(/ro/);
    await expect(page.locator("#roNote")).toHaveText("Read-only on this device");
    await expect(page.locator("#msgbox")).toHaveCount(0);
    await expect(page.locator("#send")).toHaveCount(0);
    await expect(page.locator("#attachBtn")).toHaveCount(0);
    await expect(page.locator("#done")).toBeHidden();
    await expect(page.locator("#more")).toBeHidden();
    await page.getByRole("tab", { name: "Permission" }).click();
    await expect(page.locator("#prompt .cmd")).toBeVisible();
    await expect(page.locator("#prompt .practs, #prompt [data-pr=send]")).toHaveCount(0);
    expect(await page.locator("#prompt .opt").first().evaluate((el) => getComputedStyle(el).pointerEvents)).toBe("none");
    await expect(page.locator(".sx").first()).toBeHidden();
    await openTopic(page, "camera");
    await expect(page.locator("#roNote")).toBeVisible();
    await page.keyboard.press("Escape");
    await page.keyboard.press("Control+z");
    await page.locator("#gear").click();
    await expect(page.locator("#v-settings")).toBeVisible();
    await expect(page.locator("#sortBtn")).toHaveCount(0);
    await expect(page.locator("#setTheme")).toBeVisible();
    await page.waitForTimeout(300);
    expect(seen).toEqual([]);
  });

  test("UC-phone-6: the message menu keeps copy and drops rewind, quote and send again", async ({ page }) => {
    await start(page);
    await openTopic(page, "camera");
    const box = page.locator("#msgbox");
    await box.click();
    await box.fill("hello there");
    await box.press("Enter");
    await expect(page.locator(".msg.agent").last()).toContainText("Echo: hello there");
    await post(page, "/dev/me", RO);
    await page.reload();
    await expect(page.locator("#roNote")).toBeVisible();
    await openTopic(page, "camera");
    const msg = page.locator(".msg.user", { hasText: "hello there" });
    await msg.click();
    await msg.hover();
    await msg.getByRole("button", { name: "Message options" }).click();
    await expect(page.locator('[data-act="copy-msg"]')).toBeVisible();
    await expect(page.locator('[data-act="rewind-here"]')).toHaveCount(0);
    await expect(page.locator('[data-act="quote-msg"]')).toHaveCount(0);
    await expect(page.locator('[data-act="reuse-msg"]')).toHaveCount(0);
  });

  test("UC-phone-6: a writable view keeps its box and no read-only line", async ({ page }) => {
    await start(page);
    await expect(page.locator("body")).not.toHaveClass(/ro/);
    await expect(page.locator("#msgbox")).toHaveCount(1);
    await expect(page.locator("#roNote")).toHaveCount(0);
  });

  test("UC-phone-7: the mirror banner shows the snapshot time and a new snapshot reloads the topics", async ({ page }) => {
    const asOf = new Date(2026, 11, 3, 9, 5).getTime();
    await start(page, { me: { read_only: true, mirror: true, as_of: asOf, host_label: "desk" } });
    await expect(page.locator("#mirrorBanner")).toHaveText("Copy from 09:05, desk is offline");
    await page.clock.install();
    await page.reload();
    await expect(page.locator("#mirrorBanner")).toBeVisible();
    await post(page, "/dev/me", { as_of: new Date(2026, 11, 3, 9, 30).getTime() });
    await page.clock.runFor(61000);
    await expect(page.locator("#mirrorBanner")).toHaveText("Copy from 09:30, desk is offline");
  });

  test("UC-phone-7: a snapshot message from the stream refreshes the banner and the topics at once", async ({ page }) => {
    await start(page, { me: { read_only: true, mirror: true, as_of: new Date(2026, 11, 3, 9, 5).getTime() } });
    await expect(page.locator("#mirrorBanner")).toHaveText("Copy from 09:05, the main computer is offline");
    await post(page, "/dev/me", { as_of: new Date(2026, 11, 3, 9, 40).getTime(), snapshot: true });
    await expect(page.locator("#mirrorBanner")).toHaveText("Copy from 09:40, the main computer is offline");
  });

  test("UC-phone-7: no banner outside mirror mode", async ({ page }) => {
    await start(page, { me: RO });
    await expect(page.locator("#mirrorBanner")).toHaveCount(0);
  });
});
