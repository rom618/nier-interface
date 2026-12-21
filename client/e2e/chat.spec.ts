import { expect, test } from "@playwright/test";
import { post, sendMessage, start } from "./helpers";

test.describe("chat", () => {
  test("UC-chat-3: Alt+C opens Chat, again returns, also from the box", async ({ page, isMobile }) => {
    test.skip(isMobile, "keys are for the desktop client");
    await start(page);
    await expect(page.locator("#crumb .area").first()).toHaveText("rabbit");
    await page.keyboard.press("Alt+c");
    await expect(page.locator("#crumb .area").first()).toHaveText("Chat");
    await expect(page.locator("#msgbox")).toBeFocused();
    await page.locator("#msgbox").press("Alt+c");
    await expect(page.locator("#crumb .area").first()).toHaveText("rabbit");
    await page.locator("#msgbox").focus();
    await page.locator("#msgbox").press("Alt+c");
    await expect(page.locator("#crumb .area").first()).toHaveText("Chat");
  });

  test("UC-chat-3: the Chat button opens Chat and a message gets an answer", async ({ page }) => {
    await start(page);
    await page.locator("#chatBtn").click();
    await expect(page.locator("#crumb .area").first()).toHaveText("Chat");
    await expect(page.locator("#chatBtn")).toHaveAttribute("aria-pressed", "true");
    await sendMessage(page, "what is 2 plus 2");
    await expect(page.locator(".msg.agent").last()).toContainText("Echo: what is 2 plus 2");
  });

  test("UC-chat-3: Chat is not a slot and not in the switcher", async ({ page }) => {
    await start(page);
    await page.locator("#chatBtn").click();
    await expect(page.locator("#crumb .area").first()).toHaveText("Chat");
    await expect(page.locator('.slot[data-topic="Chat"]')).toHaveCount(0);
    await page.locator("#swBtn").dispatchEvent("click");
    await expect(page.locator("#swres")).toBeVisible();
    await expect(page.locator('.swopen[data-open="Chat"]')).toHaveCount(0);
  });

  test("UC-chat-2: a route card sends nothing until the click, then Send to camera delivers it and Open follows", async ({ page }) => {
    await start(page);
    await page.locator("#chatBtn").click();
    await expect(page.locator("#crumb .area").first()).toHaveText("Chat");
    await post(page, "/dev/route", { topic: "camera", text: "import the new volumes" });
    const card = page.locator("#routecards .routecard");
    await expect(card).toHaveCount(1);
    await expect(card.locator('[data-act="route-send"]')).toHaveText("Send to camera");
    await expect(card.locator('[data-act="route-dismiss"]')).toHaveText("Not now");
    const events = async () => ((await (await page.request.get("/api/threads/9/events")).json()) as { kind: string; body: { text?: string } }[]).filter((e) => e.kind === "user_text" && e.body.text === "import the new volumes");
    expect(await events()).toHaveLength(0);
    await card.locator('[data-act="route-send"]').click();
    await expect(page.locator("#toastT")).toHaveText("Sent to camera");
    await expect(page.locator("#routecards")).toHaveCount(0);
    expect(await events()).toHaveLength(1);
    await page.locator("#toastGo").click();
    await expect(page.locator("#crumb .area").first()).toHaveText("camera");
  });

  test("UC-chat-2: Not now sends nothing", async ({ page }) => {
    await start(page);
    await page.locator("#chatBtn").click();
    await post(page, "/dev/route", { topic: "camera", text: "import the new volumes" });
    await page.locator('#routecards [data-act="route-dismiss"]').click();
    await expect(page.locator("#routecards")).toHaveCount(0);
    const list = (await (await page.request.get("/api/threads/9/events")).json()) as { body: { text?: string } }[];
    expect(list.filter((e) => e.body.text === "import the new volumes")).toHaveLength(0);
  });
});
