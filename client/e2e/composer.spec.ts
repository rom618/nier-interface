import { expect, test } from "@playwright/test";
import { openTopic, post, sendMessage, start } from "./helpers";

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
    await expect.poll(() => bubble.evaluate((el) => (el as HTMLElement).innerText)).toBe("one\ntwo");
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

  test("UC-nier-13: pasting an image attaches it to the topic and mentions it in the message", async ({ page }) => {
    await start(page);
    await openTopic(page, "camille");
    const box = page.locator("#msgbox");
    await box.click();
    await box.pressSequentially("look at this");
    const put = page.waitForRequest((r) => r.method() === "PUT" && /\/folder\/in\/pasted-\d{8}-\d{6}\.png/.test(r.url()));
    await box.evaluate((el) => {
      const dt = new DataTransfer();
      dt.items.add(new File([new Uint8Array([137, 80, 78, 71])], "image.png", { type: "image/png" }));
      el.dispatchEvent(new ClipboardEvent("paste", { clipboardData: dt, bubbles: true, cancelable: true }));
    });
    await put;
    await expect(box).toHaveValue(/^look at this @in\/pasted-\d{8}-\d{6}\.png $/);
  });

  test("UC-nier-14: an agent reply renders as formatted text, not one block", async ({ page }) => {
    await start(page);
    await openTopic(page, "camille");
    await page.request.post("/dev/assistant", { data: { thread_id: 9, text: "## Result\n\n- first **bold**\n- second `code`\n\n1. one\n2. two\n\n| a | b |\n|---|---|\n| 1 | 2 |" } });
    await page.reload();
    await openTopic(page, "camille");
    const last = page.locator(".msg.agent").last();
    await expect(last.locator("h3, h2")).toHaveCount(1, { timeout: 8000 });
    await expect(last.locator("ul li")).toHaveCount(2);
    await expect(last.locator("ol li")).toHaveCount(2);
    await expect(last.locator("table td")).toHaveCount(2);
  });

  test("UC-commands-5: the menu lists skills from the server and never /memory", async ({ page }) => {
    await start(page);
    await openTopic(page, "camille");
    const box = page.locator("#msgbox");
    await box.click();
    await box.pressSequentially("/");
    const menu = page.locator("#ac");
    await expect(menu).toContainText("/compact");
    await expect(menu).toContainText("/ciel");
    await expect(menu).not.toContainText("/memory");
    await box.pressSequentially("mem");
    await expect(menu).toHaveCount(0);
  });

  test("UC-commands-1: /compact adds a divider marker and shows no raw command", async ({ page }) => {
    await start(page);
    await openTopic(page, "camille");
    await sendMessage(page, "/compact keep the numbers");
    await expect(page.locator(".marker").last()).toHaveText("Conversation compacted");
    await expect(page.locator(".bubble").filter({ hasText: "/compact" })).toHaveCount(0);
  });

  test("UC-commands-3: a blocked command typed in full is refused with its reason", async ({ page }) => {
    await start(page);
    await openTopic(page, "camille");
    await sendMessage(page, "/memory");
    await expect(page.locator("#toastT")).toContainText("not available in Nier");
  });

  test("UC-commands-4: a skill goes to the agent as a message", async ({ page }) => {
    await start(page);
    await openTopic(page, "camille");
    await sendMessage(page, "/ciel check issues");
    await expect(page.locator(".msg.user .bubble").last()).toHaveText("/ciel check issues");
  });
  test("UC-send-1: the box clears and the bubble shows before the server answers", async ({ page }) => {
    await start(page);
    await openTopic(page, "camille");
    await post(page, "/dev/delay", { ms: 2500 });
    const box = page.locator("#msgbox");
    await box.click();
    await box.fill("snappy one");
    await box.press("Enter");
    await expect(box).toHaveValue("", { timeout: 300 });
    await expect(page.locator(".msg.user .bubble").last()).toHaveText("snappy one", { timeout: 300 });
    await expect(page.locator(".msg.user .stamp.sending")).toBeVisible();
    await expect(page.locator(".msg.agent").last()).toContainText("Echo: snappy one", { timeout: 8000 });
    await expect(page.locator(".msg.user .bubble", { hasText: "snappy one" })).toHaveCount(1);
    await expect(page.locator(".stamp.sending, .stamp.failed")).toHaveCount(0);
  });

  test("UC-send-2: a failed send says Not sent with Retry and Edit", async ({ page }) => {
    await start(page);
    await openTopic(page, "camille");
    await post(page, "/dev/fail-delivery", { on: true });
    await sendMessage(page, "will fail");
    const stamp = page.locator(".msg.user .stamp.failed").last();
    await expect(stamp).toContainText("not sent: the worker did not start");
    await expect(stamp.getByRole("button", { name: "Retry" })).toBeVisible();
    await expect(stamp.getByRole("button", { name: "Edit" })).toBeVisible();
    await post(page, "/dev/fail-delivery", { on: false });
    await stamp.getByRole("button", { name: "Retry" }).click();
    await expect(page.locator(".stamp.failed")).toHaveCount(0);
    await expect(page.locator(".msg.agent").last()).toContainText("Echo: will fail", { timeout: 8000 });
  });

  test("UC-send-2: Edit on a failed send puts the text back in the box and removes the bubble", async ({ page }) => {
    await start(page);
    await openTopic(page, "camille");
    await post(page, "/dev/fail-delivery", { on: true });
    await sendMessage(page, "fix me");
    await page.locator(".msg.user .stamp.failed").last().getByRole("button", { name: "Edit" }).click();
    await expect(page.locator("#msgbox")).toHaveValue("fix me");
    await expect(page.locator(".msg.user .bubble", { hasText: "fix me" })).toHaveCount(0);
  });

  test("UC-send-2: a send the network refused says Not sent and Retry sends it again", async ({ page }) => {
    await start(page);
    await openTopic(page, "camille");
    let refuse = true;
    await page.route("**/api/threads/*/messages", async (route) => {
      if (route.request().method() === "POST" && refuse) return route.fulfill({ status: 500, contentType: "application/json", body: JSON.stringify({ error: "server down" }) });
      return route.continue();
    });
    await sendMessage(page, "offline one");
    const stamp = page.locator(".msg.user .stamp.failed").last();
    await expect(stamp).toContainText("not sent: server down");
    refuse = false;
    await stamp.getByRole("button", { name: "Retry" }).click();
    await expect(page.locator(".stamp.failed")).toHaveCount(0);
    await expect(page.locator(".msg.agent").last()).toContainText("Echo: offline one", { timeout: 8000 });
    await expect(page.locator(".msg.user .bubble", { hasText: "offline one" })).toHaveCount(1);
  });
});
