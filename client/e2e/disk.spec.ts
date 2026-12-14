import { expect, test } from "@playwright/test";
import { openTopic, post, sendMessage, start } from "./helpers";

const SHOTS = process.env.SHOTS ?? "test-results";

for (const theme of ["light", "dark"] as const) {
  test.describe(`disk full, ${theme}`, () => {
    test.use({ colorScheme: theme });

    test("UC-send-7: the line shows while the disk is full, a send is marked failed with the server text, and it clears when space is back", async ({ page }, info) => {
      await start(page);
      await openTopic(page, "camera");
      const line = page.locator("#diskBanner");
      await expect(line).toHaveCount(0);

      await post(page, "/dev/disk", { low: true, free_bytes: 3 * 1024 ** 3 });
      await expect(line).toHaveText("Disk almost full: 3 GB free on /");

      await post(page, "/dev/disk", { full: true, low: true, free_bytes: 120 * 1024 ** 2 });
      await expect(line).toHaveText("Disk full: 120 MB free on / — agent replies can't be saved. Free space; Nier resumes by itself.");
      await expect(line).toHaveAttribute("title", /125,829,120 bytes free on \//);
      await page.screenshot({ path: `${SHOTS}/disk-${theme}-${info.project.name}.png` });

      await sendMessage(page, "while full");
      const stamp = page.locator(".msg.user .stamp.failed").last();
      await expect(stamp).toContainText("not sent: disk full: 120 MB free on /");

      await post(page, "/dev/disk", { full: false, low: false, free_bytes: 50 * 1024 ** 3 });
      await expect(line).toHaveCount(0);
      await stamp.getByRole("button", { name: "Retry" }).click();
      await expect(page.locator(".stamp.failed")).toHaveCount(0);
      await expect(page.locator(".msg.agent").last()).toContainText("Echo: while full", { timeout: 8000 });
    });
  });
}

test("UC-settings-health: Settings says not healthy, with the reason, when the server answers 503", async ({ page }) => {
  await start(page);
  await post(page, "/dev/disk", { full: true, low: true, free_bytes: 1024 ** 2 });
  await page.locator("#gear").click();
  await expect(page.locator("#v-settings")).toContainText("not healthy, disk full (1 MB free)");
  await expect(page.locator("#v-settings")).not.toContainText("not reachable");
});
