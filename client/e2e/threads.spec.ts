import { expect, test } from "@playwright/test";
import { openTopic, post, start } from "./helpers";

test.describe("thread list", () => {
  test("UC-thread-order-1: a long thread list scrolls without a visible bar, most recent first, and a thread with a new message moves to the top", async ({ page }) => {
    await start(page);
    const first = ((await (await post(page, "/dev/threads", { topic: "rabbit", n: 25 })).json()) as { first: number }).first;
    await openTopic(page, "rabbit");
    await page.locator(".tpick").click();
    const menu = page.locator(".menu.tlist");
    await expect(menu.locator(`[data-thread="${first + 24}"]`)).toBeVisible();
    const ids = async () => (await menu.locator("button[data-thread]").evaluateAll((els) => els.map((e) => Number(e.getAttribute("data-thread")))));
    const side = (await ids()).filter((id) => id >= first);
    expect(side).toEqual(Array.from({ length: 25 }, (_, i) => first + 24 - i));
    const box = await menu.evaluate((el) => ({ scroll: el.scrollHeight, client: el.clientHeight, bottom: el.getBoundingClientRect().bottom, bar: getComputedStyle(el).scrollbarWidth }));
    expect(box.scroll).toBeGreaterThan(box.client);
    expect(box.bottom).toBeLessThanOrEqual(page.viewportSize()!.height);
    expect(box.bar).toBe("none");
    const last = menu.locator(`[data-thread="${first}"]`);
    await last.scrollIntoViewIfNeeded();
    await expect(last).toBeInViewport();
    await post(page, "/dev/assistant", { thread_id: first, text: "back on it" });
    await expect.poll(async () => (await ids())[0]).toBe(first);
  });

  test("UC-thread-cache-1: a live message for a thread never opened does not hide its history when the thread is opened", async ({ page, isMobile }) => {
    test.skip(isMobile, "the thread menu is a desktop surface");
    await start(page);
    await openTopic(page, "nier");
    const id = ((await (await post(page, "/dev/threads", { topic: "nier", n: 1 })).json()) as { first: number }).first;
    await post(page, "/dev/assistant", { thread_id: id, text: "late live line" });
    await page.locator(".tpick").click();
    await page.locator(`.menu.tlist [data-thread="${id}"]`).click();
    await expect(page.locator("#thread")).toContainText("late live line");
    await expect(page.locator("#thread")).toContainText("work 1");
  });

  test("UC-thread-archive-1: Archive thread hides it under Archived threads (N); Unarchive brings it back; a running thread is refused", async ({ page, isMobile }) => {
    test.skip(isMobile, "the thread menu is a desktop surface");
    await start(page);
    await openTopic(page, "nier");
    const pick = async (id: number) => {
      await page.locator(".tpick").click();
      await page.locator(`.menu.tlist [data-thread="${id}"]`).click();
    };
    await pick(7);
    await page.locator("#more").click();
    await page.locator("#archiveThread").click();
    await expect(page.locator("#toastT")).toContainText("running session");
    await pick(6);
    await expect(page.locator(".tpick")).toContainText("stage 0 engine spike");
    await page.locator("#more").click();
    await expect(page.locator("#archiveThread")).toHaveText("Archive thread");
    await page.locator("#archiveThread").click();
    await expect(page.locator("#toastT")).toHaveText("Thread stage 0 engine spike archived");
    await expect(page.locator(".tpick")).toContainText("permission hook waits for an answer");
    await page.locator(".tpick").click();
    await expect(page.locator('.menu.tlist [data-thread="6"]')).toHaveCount(0);
    await expect(page.locator("#archivedThreads")).toHaveText("Archived threads (1)");
    await page.locator("#archivedThreads").click();
    await page.locator('.menu.tlist [data-thread="6"]').click();
    await expect(page.locator("#cArchived")).toBeVisible();
    await page.locator("#more").click();
    await expect(page.locator("#archiveThread")).toHaveText("Unarchive thread");
    await page.locator("#archiveThread").click();
    await expect(page.locator("#toastT")).toHaveText("Thread stage 0 engine spike unarchived");
    await expect(page.locator("#cArchived")).toHaveCount(0);
    await page.locator(".tpick").click();
    await expect(page.locator('.menu.tlist [data-thread="6"]')).toBeVisible();
    await expect(page.locator("#archivedThreads")).toHaveCount(0);
  });

  test("UC-thread-scroll-1: the left column and the rail scroll without a visible bar", async ({ page, isMobile }) => {
    test.skip(isMobile, "both columns are desktop surfaces");
    await start(page);
    const bars = await page.evaluate(() => ["#agbody", ".rb"].map((s) => getComputedStyle(document.querySelector(s)!).scrollbarWidth));
    expect(bars).toEqual(["none", "none"]);
  });
});
