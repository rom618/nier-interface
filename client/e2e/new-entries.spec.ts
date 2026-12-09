import { expect, test } from "@playwright/test";
import { openTopic, start } from "./helpers";

const SHOTS = "/home/dev/.cache/nier/topics/75/tmp/new-entries";

test.describe("new topic and new thread entries", () => {
  test.skip(({ isMobile }) => isMobile, "desktop surface");

  test("UC-new-topic-1: typing a name offers New topic first; Enter creates it and opens it", async ({ page }) => {
    await start(page);
    await page.keyboard.press("Control+k");
    await expect(page.locator("#swq")).toBeFocused();
    await expect(page.locator("#swNew")).toHaveText("New topic…");
    await page.locator("#swq").fill("fresh idea");
    const first = page.locator("#swres .swr").first();
    await expect(first.locator("#swNew")).toHaveText("New topic “fresh idea”");
    await expect(first).toHaveClass(/sel/);
    await page.screenshot({ path: `${SHOTS}/switcher-typed-${test.info().project.name}.png` });
    await page.keyboard.press("Enter");
    await expect(page.locator("#crumb .area").first()).toHaveText("fresh idea");
    await expect(page.locator("#sw")).toHaveCount(0);
  });

  test("UC-new-topic-2: with an exact match the entry goes last; an existing name is refused with the server's message", async ({ page }) => {
    await start(page);
    await page.keyboard.press("Control+k");
    await page.locator("#swq").fill("rabbit");
    const rows = page.locator("#swres .swr");
    await expect(rows.last().locator("#swNew")).toBeVisible();
    await expect(rows.first().locator("#swNew")).toHaveCount(0);
    await page.locator("#swNew").click();
    await expect(page.locator("#swNewError")).toContainText("exists");
    await page.screenshot({ path: `${SHOTS}/switcher-exact-${test.info().project.name}.png` });
  });

  test("UC-new-topic-3: the empty field offers a plain New topic… that asks for the name", async ({ page }) => {
    await start(page);
    await page.keyboard.press("Control+k");
    await page.locator("#swNew").click();
    await expect(page.locator("#swq")).toHaveAttribute("placeholder", "Name the new topic");
    await expect(page.locator("#swq")).toBeFocused();
    await page.keyboard.type("from the empty field");
    await page.keyboard.press("ArrowUp");
    await page.keyboard.press("Enter");
    await expect(page.locator("#crumb .area").first()).toHaveText("from the empty field");
  });

  test("UC-new-thread-1: New thread is the first entry of the thread menu; Enter creates and opens it, Esc cancels", async ({ page }) => {
    await start(page);
    await openTopic(page, "nier");
    await page.locator(".tpick").click();
    const menu = page.locator(".menu.tlist");
    await expect(menu.locator("button").first()).toHaveText("New thread");
    await page.screenshot({ path: `${SHOTS}/thread-menu-${test.info().project.name}.png` });
    await menu.locator("#newThread").click();
    await expect(page.locator("#newThreadName")).toBeFocused();
    await page.keyboard.press("Escape");
    await expect(page.locator("#newThreadName")).toHaveCount(0);
    await expect(menu.locator("#newThread")).toBeVisible();
    const before = await menu.locator("button[data-thread]").count();
    await menu.locator("#newThread").click();
    await page.keyboard.type("brand new thread");
    await page.screenshot({ path: `${SHOTS}/thread-naming-${test.info().project.name}.png` });
    await page.keyboard.press("Enter");
    await expect(page.locator(".tpick")).toContainText("brand new thread");
    await page.locator(".tpick").click();
    await expect(page.locator(".menu.tlist button[data-thread]")).toHaveCount(before + 1);
  });

  test("UC-new-thread-2: an area with a single thread still has the menu, so a thread can be added", async ({ page }) => {
    await start(page);
    await openTopic(page, "ciel");
    await page.locator(".tpick").click();
    await expect(page.locator(".menu.tlist button").first()).toHaveText("New thread");
  });

  test("UC-new-thread-3: a task topic has no New thread entry", async ({ page }) => {
    await start(page);
    await openTopic(page, "kiosk");
    await expect(page.locator(".tpick")).toHaveCount(0);
  });
});
