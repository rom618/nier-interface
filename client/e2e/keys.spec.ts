import { expect, test } from "@playwright/test";
import { post, start } from "./helpers";

test.describe("keyboard", () => {
  test.skip(({ isMobile }) => !!isMobile, "keys are for the desktop client");

  test("digit keys switch slots outside the composer, shift for slots 11-20", async ({ page }) => {
    await start(page);
    await page.locator("body").click({ position: { x: 5, y: 450 } });
    await page.keyboard.press("5");
    await expect(page.locator("#crumb .area").first()).toHaveText("camille");
    await page.keyboard.press("3");
    await expect(page.locator("#crumb .area").first()).toHaveText("nier");
    await page.keyboard.press("0");
    await expect(page.locator("#crumb .area").first()).toHaveText("nier");
    await page.keyboard.press("Shift+Digit1");
    await expect(page.locator("#crumb .area").first()).toHaveText("kuro");
    await page.keyboard.press("Digit1");
    await expect(page.locator("#crumb .area").first()).toHaveText("roberta");
  });

  test("digits type into the composer instead of switching", async ({ page }) => {
    await start(page);
    await page.locator('.slot[data-topic="camille"]').click();
    await page.locator("#msgbox").click();
    await page.keyboard.type("123");
    await expect(page.locator("#msgbox")).toHaveValue("123");
    await expect(page.locator("#crumb .area").first()).toHaveText("camille");
  });

  test("Alt shows the slot numbers", async ({ page }) => {
    await start(page);
    await page.keyboard.down("Alt");
    await expect(page.locator("body.alt")).toHaveCount(1);
    await page.keyboard.up("Alt");
    await expect(page.locator("body.alt")).toHaveCount(0);
  });

  test("Ctrl K opens the switcher, Enter opens, Ctrl K in the composer kills the line", async ({ page }) => {
    await start(page);
    await page.keyboard.press("Control+k");
    await expect(page.locator("#swq")).toBeFocused();
    await page.keyboard.type("mephisto");
    await page.keyboard.press("Enter");
    await expect(page.locator("#crumb .area").first()).toHaveText("mephisto");
    await page.locator("#msgbox").click();
    await page.keyboard.type("hello world");
    await page.keyboard.press("Home");
    await page.keyboard.press("ArrowRight");
    await page.keyboard.press("ArrowRight");
    await page.keyboard.press("ArrowRight");
    await page.keyboard.press("ArrowRight");
    await page.keyboard.press("ArrowRight");
    await page.keyboard.press("Control+k");
    await expect(page.locator("#msgbox")).toHaveValue("hello");
    await expect(page.locator("#sw")).toHaveCount(0);
  });

  test("question mark opens the shortcuts, Escape closes", async ({ page }) => {
    await start(page);
    await page.locator("body").click({ position: { x: 5, y: 450 } });
    await page.keyboard.press("?");
    await expect(page.locator("#help")).toContainText("Jump to slot 1-10");
    await expect(page.locator("#help")).toContainText("Same as Claude Code");
    await page.keyboard.press("Escape");
    await expect(page.locator("#help")).toHaveCount(0);
  });

  test("t goes through other topics' blocking items, one at a time, then review and send", async ({ page }) => {
    await start(page);
    await page.locator("body").click({ position: { x: 5, y: 450 } });
    await page.keyboard.press("t");
    await expect(page.locator("#tri")).toContainText("1 of 3");
    await expect(page.locator("#tri")).toContainText("jetson");
    await page.keyboard.press("s");
    await expect(page.locator("#tri")).toContainText("2 of 3");
    await page.keyboard.press("Enter");
    await expect(page.locator("#tri")).toContainText("3 of 3");
    await page.keyboard.press("s");
    await expect(page.locator("#tri .trh")).toHaveText("Review");
    await page.keyboard.press("Control+Enter");
    await expect(page.locator("#tri")).toHaveCount(0);
    await expect(page.locator(".fl", { hasText: "allowed once: restart ciel-gate" })).toHaveCount(0);
    await expect
      .poll(async () => ((await (await page.request.get("/api/pending")).json()) as { id: number }[]).some((i) => i.id === 19))
      .toBe(false);
  });

  test("Esc interrupts a working agent and Ctrl O shows details", async ({ page }) => {
    await start(page);
    await post(page, "/dev/start-turn", {});
    await page.keyboard.press("3");
    await expect(page.locator("#act .av")).toBeVisible();
    await expect(page.locator(".tcl li").first()).toBeVisible();
    await page.keyboard.press("Control+o");
    await expect(page.locator("#detailTag")).toBeVisible();
    await page.keyboard.press("Control+o");
    await page.locator("body").click({ position: { x: 5, y: 450 } });
    await page.keyboard.press("Escape");
    await expect(page.locator("#act")).toHaveCount(0);
    await expect(page.locator(".msg.agent").last()).toContainText("Interrupted");
  });
});
