import { expect, test } from "@playwright/test";
import { sendMessage, start } from "./helpers";

test.describe("message menu", () => {
  test("UC-msgmenu-1: the dots on a message rewind to before it, after asking first", async ({ page }) => {
    await start(page);
    await page.locator('.slot[data-topic="camille"]').click();
    await sendMessage(page, "remember A");
    await expect(page.locator(".msg.agent").last()).toContainText("Echo: remember A");
    await sendMessage(page, "remember B");
    await expect(page.locator(".msg.agent").last()).toContainText("Echo: remember B");
    const msg = page.locator(".msg.user", { hasText: "remember B" });
    await msg.click();
    await msg.hover();
    await msg.getByRole("button", { name: "Message options" }).click();
    await page.locator('[data-act="rewind-here"]').click();
    await expect(page.locator("#rwc")).toContainText("Restore the conversation to before this message (2 later messages leave it)");
    await page.getByRole("button", { name: "Restore", exact: true }).click();
    await expect(page.locator("#msgbox")).toHaveValue("remember B");
    await expect(page.locator(".msg.user .bubble", { hasText: "remember B" })).toHaveCount(0);
  });

  test("UC-msgmenu-2: Rewind to here on an agent answer keeps that answer and asks about the next message", async ({ page }) => {
    await start(page);
    await page.locator('.slot[data-topic="camille"]').click();
    await sendMessage(page, "remember C");
    await expect(page.locator(".msg.agent").last()).toContainText("Echo: remember C");
    await sendMessage(page, "remember D");
    await expect(page.locator(".msg.agent").last()).toContainText("Echo: remember D");
    const ans = page.locator(".msg.agent", { hasText: "Echo: remember C" });
    await ans.click();
    await ans.hover();
    await ans.getByRole("button", { name: "Message options" }).click();
    await page.locator('[data-act="rewind-here"]').click();
    await expect(page.locator("#rwc .rwq")).toHaveText("remember D");
    await page.getByRole("button", { name: "Never mind" }).click();
    await page.keyboard.press("Escape");
    const last = page.locator(".msg.agent", { hasText: "Echo: remember D" });
    await last.click();
    await last.hover();
    await last.getByRole("button", { name: "Message options" }).click();
    await expect(page.locator('[data-act="rewind-here"]')).toHaveCount(0);
  });

  test("UC-msgmenu-3: Quote in reply adds the quoted message to the box, keeping the draft", async ({ page }) => {
    await start(page);
    await page.locator('.slot[data-topic="camille"]').click();
    await sendMessage(page, "line one");
    await expect(page.locator(".msg.agent").last()).toContainText("Echo: line one");
    await page.locator("#msgbox").fill("my draft");
    const msg = page.locator(".msg.user", { hasText: "line one" });
    await msg.click();
    await msg.hover();
    await msg.getByRole("button", { name: "Message options" }).click();
    await page.locator('[data-act="quote-msg"]').click();
    await expect(page.locator("#msgbox")).toHaveValue("my draft\n\n> line one\n\n");
  });

  test("UC-scroll-1: coming back from Stats keeps the place in the conversation", async ({ page }) => {
    await start(page);
    await page.locator('.slot[data-topic="camille"]').click();
    for (let i = 0; i < 8; i++) {
      await sendMessage(page, `filler ${i}\n${"text\n".repeat(6)}`);
      await expect(page.locator(".msg.agent").last()).toContainText(`Echo: filler ${i}`);
    }
    const thread = page.locator("#thread");
    await thread.evaluate((el) => {
      el.scrollTop = 200;
      el.dispatchEvent(new Event("scroll"));
    });
    await page.locator("#statsBtn").click();
    await expect(page.locator("#thread")).toHaveCount(0);
    await page.locator("#statsBtn").click();
    await expect(page.locator("#thread")).toBeVisible();
    await expect.poll(() => page.locator("#thread").evaluate((el) => el.scrollTop)).toBe(200);
  });
});
