import { expect, test } from "@playwright/test";
import { post, start } from "./helpers";

test.describe("fixed command line", () => {
  test("the running command is one fixed-height line and never moves the messages", async ({ page }) => {
    await start(page);
    await post(page, "/dev/start-turn", {});
    await page.keyboard.press("Alt+3");
    await expect(page.locator("#actCur")).toBeVisible();
    const samples: { h: number; slot: number; top: number; sh: number; y: number; cur: string }[] = [];
    for (let i = 0; i < 70; i++) {
      samples.push(
        await page.evaluate(() => {
          const th = document.querySelector("#thread") as HTMLElement;
          const act = document.querySelector("#act") as HTMLElement;
          const slot = document.querySelector(".actslot") as HTMLElement;
          return { h: act.getBoundingClientRect().height, slot: slot.getBoundingClientRect().height, top: th.scrollTop, sh: th.scrollHeight, y: slot.getBoundingClientRect().top, cur: document.querySelector("#actCur")?.textContent ?? "" };
        }),
      );
      await page.waitForTimeout(100);
    }
    expect(new Set(samples.map((s) => s.cur)).size).toBeGreaterThan(1);
    expect(new Set(samples.map((s) => s.h)).size).toBe(1);
    expect(new Set(samples.map((s) => s.slot)).size).toBe(1);
    expect(new Set(samples.map((s) => s.sh)).size).toBe(1);
    expect(new Set(samples.map((s) => s.top)).size).toBe(1);
    expect(new Set(samples.map((s) => s.y)).size).toBe(1);
  });

  test("clicking the line opens the step list without shifting the messages", async ({ page }) => {
    await start(page);
    await post(page, "/dev/start-turn", {});
    await page.keyboard.press("Alt+3");
    await expect(page.locator("#actCur")).toBeVisible();
    const before = await page.evaluate(() => (document.querySelector("#thread") as HTMLElement).scrollHeight);
    await page.locator("#actCur").click();
    await expect(page.locator("#act .tcl li").first()).toBeVisible();
    expect(await page.evaluate(() => (document.querySelector("#thread") as HTMLElement).scrollHeight)).toBe(before);
    await expect(page.locator("#actCur")).toHaveAttribute("title", /\S/);
  });
});
