import { expect, test } from "@playwright/test";
import { openTopic, post, sideView, start } from "./helpers";

test("sub-agents of a sub-agent stay under a count chip on their caller, and their view names it", async ({ page }) => {
  await start(page);
  await openTopic(page, "nier");
  await post(page, "/dev/nested", {});
  await sideView(page, "agents");
  const chip = page.locator("#agbody .agline .agchip");
  await expect(chip).toHaveText("3 \u25B8");
  await expect(chip).toHaveAttribute("aria-label", "3 sub-agents, running");
  await expect(page.locator("#agbody > .agfam")).toHaveCount(1);
  await expect(page.locator("#agbody .agdone .agr")).toHaveCount(1);
  await expect(page.locator("#agbody .agr")).toHaveCount(2);
  const cut = await page.locator("#agbody .agline .agm").first().evaluate((el) => el.scrollWidth > el.clientWidth);
  expect(cut, "model, active time and tokens of the caller are shown in full").toBe(false);
  await chip.click();
  const rows = page.locator("#agbody .agtbl tbody tr");
  await expect(rows.locator(".agdesc")).toHaveText(["Blind review of the provided diff files", "Code agent engine-switch route", "Code app messages folded"]);
  await expect(rows.nth(1)).toContainText("4h 45m");
  await expect(rows.nth(1)).toContainText("14h 15m");
  await rows.nth(1).click();
  await expect(page.locator("#agview .agfrom")).toHaveText("Launched by Plan and drive the engine switch");
  await page.locator("#agview .agfrom button").click();
  await expect(page.locator("#agview .agtbl tbody tr")).toHaveCount(3);
  await expect(page.locator("#agview .agfrom")).toHaveCount(0);
});
