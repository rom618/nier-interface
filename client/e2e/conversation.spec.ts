import { expect, test } from "@playwright/test";
import { openTopic, post, sendMessage, start } from "./helpers";

test.describe("conversation", () => {
  test("UC-nier-1: open a topic, send a message, the reply appears live", async ({ page }) => {
    await start(page);
    await openTopic(page, "camera");
    await expect(page.locator(".msg.agent").last()).toContainText("4 volumes added");
    await sendMessage(page, "which volume is unmatched?");
    await expect(page.locator(".msg.user .bubble").last()).toHaveText("which volume is unmatched?");
    await expect(page.locator(".msg.agent").last()).toContainText("Echo: which volume is unmatched?");
  });

  test("UC-send-10: a message shows Sent, then Read by the agent, then Answered", async ({ page }) => {
    await start(page);
    await openTopic(page, "camera");
    await post(page, "/dev/hold-read", { on: true });
    await post(page, "/dev/hold-reply", { on: true });
    await sendMessage(page, "ticks please");
    const msg = page.locator(".msg.user", { hasText: "ticks please" });
    await expect(msg.locator(".tick.sent")).toHaveAttribute("aria-label", "Sent");
    await post(page, "/dev/hold-read", { on: false });
    await sendMessage(page, "read me");
    const second = page.locator(".msg.user", { hasText: "read me" });
    await expect(second.locator(".tick.read")).toHaveAttribute("aria-label", "Read by the agent");
    await post(page, "/dev/hold-reply", { on: false });
    await sendMessage(page, "answer me");
    const third = page.locator(".msg.user", { hasText: "answer me" });
    await expect(third.locator(".tick.answered")).toHaveAttribute("aria-label", "Answered");
    await expect(second.locator(".tick.answered")).toBeVisible();
    await expect(msg.locator(".tick.answered")).toHaveCount(0);
  });

  test("UC-send-10: a message the agent never read is red with Resend and Edit", async ({ page }) => {
    await start(page);
    await openTopic(page, "camera");
    await post(page, "/dev/hold-reply", { on: true });
    await sendMessage(page, "lost one");
    await expect(page.locator(".msg.user", { hasText: "lost one" }).locator(".tick")).toBeVisible();
    await post(page, "/dev/not-delivered", { thread_id: 9 });
    const stamp = page.locator(".msg.user .stamp.failed").last();
    await expect(stamp).toContainText("not delivered: the agent never read it");
    await expect(stamp.getByRole("button", { name: "Resend" })).toBeVisible();
    await expect(stamp.getByRole("button", { name: "Edit" })).toBeVisible();
    await expect(page.locator(".msg.user", { hasText: "lost one" }).locator(".tick")).toHaveCount(0);
  });

  test("UC-nier-2: reload keeps the conversation and the scroll position at the end", async ({ page }) => {
    await start(page);
    await openTopic(page, "camera");
    await sendMessage(page, "remember this line");
    await expect(page.locator(".msg.agent").last()).toContainText("Echo: remember this line");
    await page.reload();
    await expect(page.locator("#crumb .area").first()).toHaveText("camera");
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
    await openTopic(page, "camera");
    await page.reload();
    await expect(page.locator("#crumb .area").first()).toHaveText("camera");
    await expect(page.locator(".msg.user .bubble").last()).toContainText("line 11");
    const atEnd = await page.locator("#thread").evaluate((el) => el.scrollHeight > el.clientHeight && el.scrollHeight - el.scrollTop - el.clientHeight < 4);
    expect(atEnd).toBe(true);
  });

  test("UC-nier-2: scrolling up a little stays put while new lines arrive, and the end follows again", async ({ page, isMobile }) => {
    test.skip(isMobile, "mouse wheel");
    await start(page);
    for (let i = 0; i < 12; i++) await post(page, "/api/threads/9/messages", { text: `line ${i} ${"x".repeat(60)}` });
    await openTopic(page, "camera");
    await expect(page.locator(".msg.user .bubble").last()).toContainText("line 11");
    const thread = page.locator("#thread");
    const dist = () => thread.evaluate((el) => el.scrollHeight - el.scrollTop - el.clientHeight);
    await thread.hover();
    await page.mouse.wheel(0, -60);
    await expect.poll(dist).toBeGreaterThan(20);
    await post(page, "/api/threads/9/messages", { text: "arrives while reading" });
    await expect(page.locator(".msg.agent").last()).toContainText("Echo: arrives while reading");
    await page.waitForTimeout(300);
    expect(await dist()).toBeGreaterThan(20);
    await page.mouse.wheel(0, 5000);
    await expect.poll(dist).toBeLessThan(4);
    await post(page, "/api/threads/9/messages", { text: "follows again" });
    await expect(page.locator(".msg.agent").last()).toContainText("Echo: follows again");
    await expect.poll(dist).toBeLessThan(4);
  });

  test("UC-nier-2: away from the end a button above the box jumps to the latest message", async ({ page }) => {
    await start(page);
    for (let i = 0; i < 20; i++) await post(page, "/api/threads/9/messages", { text: `line ${i} ${"x".repeat(60)}` });
    await openTopic(page, "camera");
    await expect(page.locator(".msg.user .bubble").last()).toContainText("line 19");
    const thread = page.locator("#thread");
    const dist = () => thread.evaluate((el) => el.scrollHeight - el.scrollTop - el.clientHeight);
    await expect(page.locator("#toBottom")).toHaveCount(0);
    await thread.evaluate((el) => (el.scrollTop = el.scrollHeight - el.clientHeight - 600));
    await expect.poll(dist).toBeGreaterThan(500);
    await expect(page.locator("#toBottom")).toBeVisible();
    await page.locator("#toBottom").click();
    await expect.poll(dist).toBeLessThan(4);
    await expect(page.locator("#toBottom")).toHaveCount(0);
    await thread.evaluate((el) => (el.scrollTop = 0));
    await expect(page.locator("#toBottom")).toBeVisible();
    await page.waitForTimeout(1500);
    expect(await thread.evaluate((el) => el.scrollTop)).toBeLessThan(50);
  });

  test("UC-tools-1: an opened command row shows the whole command", async ({ page }) => {
    await start(page);
    await page.locator(".tools summary").first().click();
    const row = page.locator(".tools li", { hasText: "nightly-update.timer" });
    await row.locator(".trl").click();
    const targ = row.locator(".targ");
    await expect(targ).toContainText("ExecStart");
    expect(await targ.evaluate((el) => el.scrollWidth <= el.clientWidth + 1 && el.scrollHeight <= el.clientHeight + 1)).toBe(true);
    await expect(row.locator(".to")).toBeVisible();
  });

  test("UC-nier-6: a status button press shows in the topic list line", async ({ page }) => {
    await start(page);
    await page.locator("#swBtn").click();
    const row = page.locator(".swr").filter({ has: page.locator('.swopen[data-open="camera"]') });
    await post(page, "/dev/button", { thread_id: 9, verb: "status", text: "Importing volume 3 of 5" });
    await expect(row).toContainText("Importing volume 3 of 5");
  });

  test("UC-nier-6: a stream line that lands while the first refresh is in flight survives the refresh", async ({ page }) => {
    let topicsCalls = 0;
    let fulfilled: () => void = () => undefined;
    const answered = new Promise<void>((r) => (fulfilled = r));
    await page.route("**/api/topics", async (route) => {
      if (route.request().method() !== "GET") return route.fallback();
      topicsCalls++;
      if (topicsCalls !== 2) return route.fallback();
      const stale = await route.fetch();
      await post(page, "/dev/button", { thread_id: 9, verb: "status", text: "Importing volume 4 of 5" });
      await page.waitForTimeout(500);
      await route.fulfill({ response: stale });
      fulfilled();
    });
    await start(page);
    await answered;
    await page.waitForTimeout(300);
    await page.locator("#swBtn").click();
    const row = page.locator(".swr").filter({ has: page.locator('.swopen[data-open="camera"]') });
    await expect(row).toContainText("Importing volume 4 of 5");
    expect(topicsCalls).toBeGreaterThanOrEqual(2);
  });

  test("slash commands and shell mode go through the composer", async ({ page }) => {
    await start(page);
    await openTopic(page, "camera");
    await sendMessage(page, "/status");
    await expect(page.locator(".sysline").last()).toContainText("Engine claude-code");
    await sendMessage(page, "!ls");
    await expect(page.locator(".bubble.sh").last()).toHaveText("! ls");
    await expect(page.locator(".msg.user .shout").last()).toContainText("ran: ls");
  });

  test("a done thread says so and reopens", async ({ page }) => {
    await start(page);
    await openTopic(page, "camera");
    await page.locator("#done").click();
    await expect(page.locator("#done")).toHaveText("Reopen");
    await page.locator("#done").click();
    await expect(page.locator("#done")).toHaveText("Done");
  });
});

test.describe("reply rendering", () => {
  const say = async (page: import("@playwright/test").Page, text: string) => {
    await page.request.post("/dev/assistant", { data: { thread_id: 1, text } });
    await expect(page.locator(".msg.agent").last()).toBeVisible();
  };

  test("UC-render-1: a rust block shows colored code with a copy button", async ({ page }) => {
    await start(page);
    await say(page, "```rust\nfn main() {\n    let s = \"hi\";\n}\n```");
    const code = page.locator(".msg.agent").last().locator(".code");
    await expect(code.locator(".hljs-keyword").first()).toBeVisible();
    const kw = await code.locator(".hljs-keyword").first().evaluate((el) => getComputedStyle(el).color);
    const plain = await code.locator("pre").evaluate((el) => getComputedStyle(el).color);
    expect(kw).not.toBe(plain);
    await expect(code.locator('[data-act="copy-code"]')).toHaveCount(1);
  });

  test("UC-render-1: mermaid and math render, an svg fence is an image, under the app CSP", async ({ page }) => {
    await page.route("**/", async (route) => {
      const res = await route.fetch();
      await route.fulfill({
        response: res,
        headers: { ...res.headers(), "content-security-policy": "default-src 'self'; connect-src 'self'; style-src 'self' 'unsafe-inline'; font-src 'self' data:; img-src 'self' data: blob:" },
      });
    });
    const errors: string[] = [];
    page.on("console", (m) => {
      if (m.type() === "error" && /Content Security Policy/i.test(m.text())) errors.push(m.text());
    });
    await start(page);
    await say(
      page,
      "```mermaid\ngraph TD\n  A[Start] --> B[Done]\n```\n\n```mermaid\nnot a diagram at all\n```\n\nenergy $$E=mc^2$$ and \\(a^2+b^2\\) here\n\n```svg\n<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"20\" height=\"20\"><rect width=\"20\" height=\"20\"/></svg>\n```",
    );
    const msg = page.locator(".msg.agent").last();
    await expect(msg.locator('.diagram[data-state="ready"] svg')).toHaveCount(1, { timeout: 15000 });
    await expect(msg.locator('.diagram[data-state="failed"] pre')).toContainText("not a diagram at all", { timeout: 15000 });
    await expect(msg.locator('.math[data-state="ready"] .katex')).toHaveCount(2, { timeout: 15000 });
    await expect(msg.locator("img.mdsvg")).toHaveAttribute("src", /^data:image\/svg\+xml/);
    expect(await msg.locator('svg[width="20"]').count()).toBe(0);
    expect(errors).toEqual([]);
  });

  test("UC-render-2: a topic path in a reply opens the file viewer", async ({ page }) => {
    await start(page);
    await say(page, "I wrote out/notes.md for you.");
    await page.locator(".msg.agent").last().locator('.mdfile[data-path="out/notes.md"]').click();
    await expect(page.locator("#filePreview")).toContainText("timer fires at 02:00");
  });

  test("UC-render-3: owner/repo#12 links to the GitHub issue", async ({ page }) => {
    await start(page);
    await say(page, "tracked in rom618/nier#12 today");
    await expect(page.locator(".msg.agent").last().locator("a")).toHaveAttribute("href", "https://github.com/rom618/nier/issues/12");
  });

  test("UC-render-4: typing :tada: in the box turns it into the emoji", async ({ page }) => {
    await start(page);
    await openTopic(page, "camera");
    const box = page.locator("#msgbox");
    await box.click();
    await box.pressSequentially("ship :tada: now :nope:");
    await expect(box).toHaveValue(`ship ${String.fromCodePoint(0x1f389)} now :nope:`);
  });

  test("UC-render-4: :heart: renders as an emoji", async ({ page }) => {
    await start(page);
    await say(page, "thanks :heart: :tada:");
    await expect(page.locator(".msg.agent").last()).toContainText(String.fromCodePoint(0x2764, 0xfe0f));
    await expect(page.locator(".msg.agent").last()).not.toContainText(":heart:");
  });
});

test.describe("long threads", () => {
  test("UC-older-1: a thread past one page shows Earlier messages, which loads the older ones above without moving the view", async ({ page }) => {
    await start(page);
    for (let n = 0; n < 220; n++) await page.request.post("/dev/assistant", { data: { thread_id: 1, text: `old reply ${n}` } });
    await page.reload();
    await expect(page.locator(".msg.agent").last()).toContainText("old reply 219");
    await expect(page.locator("#thread").getByText("old reply 0", { exact: true })).toHaveCount(0);
    const btn = page.locator('[data-act="older"]');
    await expect(btn).toHaveText("Earlier messages");
    await btn.click();
    await expect(page.locator("#thread").getByText("old reply 0", { exact: true })).toHaveCount(1);
    await expect(btn).toHaveCount(0);
  });
});
