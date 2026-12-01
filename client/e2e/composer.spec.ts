import { expect, test } from "@playwright/test";
import { openTopic, start } from "./helpers";

test.describe("composer", () => {
  test("UC-nier-7: a draft stays with its conversation when you switch and come back", async ({ page }) => {
    await start(page);
    await openTopic(page, "camille");
    const box = page.locator("#msgbox");
    await box.click();
    await box.fill("half written\nsecond line");
    await openTopic(page, "roberta");
    await expect(box).toHaveValue("");
    await openTopic(page, "camille");
    await expect(box).toHaveValue("half written\nsecond line");
  });

  test("UC-nier-7: a draft survives a reload", async ({ page }) => {
    await start(page);
    await openTopic(page, "camille");
    await page.locator("#msgbox").fill("keep me");
    await page.reload();
    await expect(page.locator("#crumb .area").first()).toHaveText("camille");
    await expect(page.locator("#msgbox")).toHaveValue("keep me");
  });

  test("UC-nier-8: a sent message keeps its line breaks", async ({ page }) => {
    await start(page);
    await openTopic(page, "camille");
    const box = page.locator("#msgbox");
    await box.click();
    await box.pressSequentially("one");
    await box.press("Shift+Enter");
    await box.pressSequentially("two");
    await expect(box).toHaveValue("one\ntwo");
    await box.press("Enter");
    const bubble = page.locator(".msg.user .bubble").last();
    await expect(bubble).toHaveCSS("white-space", "pre-wrap");
    expect(await bubble.evaluate((el) => (el as HTMLElement).innerText)).toBe("one\ntwo");
  });

  test("UC-nier-9: typing in the box does not toggle the open item in the rail", async ({ page }) => {
    await start(page);
    await openTopic(page, "camille");
    await page.evaluate(() => window.dispatchEvent(new Event("resize")));
    const box = page.locator("#msgbox");
    await box.click();
    await box.press("Shift+Enter");
    await expect(box).toHaveValue("\n");
    await expect(page.locator("#rb .ri.open")).toHaveCount(0);
  });

  test("UC-nier-10: typing with the todo rail open does not move the rail's scroll or resize the layout", async ({ page, isMobile }) => {
    test.skip(isMobile, "the rail is a bottom sheet on the phone");
    await start(page);
    await openTopic(page, "camille");
    if ((await page.locator("#rail").count()) === 0) await page.locator("#todoBtn").click();
    const rb = page.locator("#rb");
    await rb.evaluate((el) => {
      el.scrollTop = el.scrollHeight;
    });
    expect(await rb.evaluate((el) => el.scrollTop)).toBeGreaterThan(0);
    const box = page.locator("#msgbox");
    await box.click();
    const tops = new Set<number>();
    const heights = new Set<number>();
    await box.fill("line\nline\nline\nline");
    tops.add(await rb.evaluate((el) => el.scrollTop));
    for (const ch of " typing a fairly long sentence into the box while the list stays still".split("")) {
      await box.pressSequentially(ch);
      tops.add(await rb.evaluate((el) => el.scrollTop));
      heights.add(await rb.evaluate((el) => el.clientHeight));
    }
    expect(tops.size).toBe(1);
    expect(heights.size).toBeLessThanOrEqual(2);
    await box.press("Shift+Enter");
    await box.pressSequentially("second line");
    expect(await box.evaluate((el) => el.clientHeight)).toBeGreaterThan(60);
  });
});
