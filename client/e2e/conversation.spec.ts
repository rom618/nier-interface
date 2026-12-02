import { expect, test } from "@playwright/test";
import { openTopic, post, sendMessage, start } from "./helpers";

test.describe("conversation", () => {
  test("UC-nier-1: open a topic, send a message, the reply appears live", async ({ page }) => {
    await start(page);
    await openTopic(page, "camille");
    await expect(page.locator(".msg.agent").last()).toContainText("4 volumes added");
    await sendMessage(page, "which volume is unmatched?");
    await expect(page.locator(".msg.user .bubble").last()).toHaveText("which volume is unmatched?");
    await expect(page.locator(".msg.agent").last()).toContainText("Echo: which volume is unmatched?");
  });

  test("UC-nier-2: reload keeps the conversation and the scroll position at the end", async ({ page }) => {
    await start(page);
    await openTopic(page, "camille");
    await sendMessage(page, "remember this line");
    await expect(page.locator(".msg.agent").last()).toContainText("Echo: remember this line");
    await page.reload();
    await expect(page.locator("#crumb .area").first()).toHaveText("camille");
    await expect(page.locator(".msg.user .bubble").last()).toHaveText("remember this line");
    await expect(page.locator(".msg.agent").last()).toContainText("Echo: remember this line");
    const atEnd = await page.locator("#thread").evaluate((el) => el.scrollHeight - el.scrollTop - el.clientHeight < 4);
    expect(atEnd).toBe(true);
  });

  test("UC-nier-2: a long conversation reloads scrolled to the end", async ({ page }) => {
    await start(page);
    for (let i = 0; i < 12; i++) {
      await post(page, "/api/threads/9/messages", { text: `line ${i} ${"x".repeat(60)}` });
    }
    await openTopic(page, "dotfiles");
    await openTopic(page, "camille");
    await page.reload();
    await expect(page.locator("#crumb .area").first()).toHaveText("camille");
    await expect(page.locator(".msg.user .bubble").last()).toContainText("line 11");
    const atEnd = await page.locator("#thread").evaluate((el) => el.scrollHeight > el.clientHeight && el.scrollHeight - el.scrollTop - el.clientHeight < 4);
    expect(atEnd).toBe(true);
  });

  test("UC-nier-6: a status button press shows in the topic list line", async ({ page }) => {
    await start(page);
    await page.locator("#swBtn").click();
    const row = page.locator(".swr").filter({ has: page.locator('.swopen[data-open="camille"]') });
    await expect(async () => {
      await post(page, "/dev/button", { thread_id: 9, verb: "status", text: "Importing volume 3 of 5" });
      await expect(row).toContainText("Importing volume 3 of 5", { timeout: 1000 });
    }).toPass({ timeout: 10000 });
  });

  test("slash commands and shell mode go through the composer", async ({ page }) => {
    await start(page);
    await openTopic(page, "camille");
    await sendMessage(page, "/status");
    await expect(page.locator(".sysline").last()).toContainText("Engine claude-code");
    await sendMessage(page, "!ls");
    await expect(page.locator(".bubble.sh").last()).toHaveText("! ls");
    await expect(page.locator(".sysline").last()).toContainText("ran in shell");
  });

  test("a done thread says so and reopens", async ({ page }) => {
    await start(page);
    await openTopic(page, "camille");
    await page.locator("#done").click();
    await expect(page.locator("#done")).toHaveText("Reopen");
    await page.locator("#done").click();
    await expect(page.locator("#done")).toHaveText("Done");
  });
});
