import { expect, test } from "@playwright/test";
import { openTopic, post, sendMessage, start } from "./helpers";

test.describe("composer", () => {
  test("UC-nier-7: a draft stays with its conversation when you switch and come back", async ({ page }) => {
    await start(page);
    await openTopic(page, "camera");
    const box = page.locator("#msgbox");
    await box.click();
    await box.fill("half written\nsecond line");
    await openTopic(page, "rabbit");
    await expect(box).toHaveValue("");
    await openTopic(page, "camera");
    await expect(box).toHaveValue("half written\nsecond line");
  });

  test("UC-nier-7: a draft survives a reload", async ({ page }) => {
    await start(page);
    await openTopic(page, "camera");
    await page.locator("#msgbox").fill("keep me");
    await page.reload();
    await expect(page.locator("#crumb .area").first()).toHaveText("camera");
    await expect(page.locator("#msgbox")).toHaveValue("keep me");
  });

  test("UC-nier-8: a sent message keeps its line breaks", async ({ page }) => {
    await start(page);
    await openTopic(page, "camera");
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
    await openTopic(page, "camera");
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
    await openTopic(page, "camera");
    await page.locator("#todoBtn").click();
    await expect(page.locator("#v-chat")).toHaveAttribute("data-rail", "open");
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

  test("UC-nier-14: long pasted text folds into a label that shows and hides, and goes in full", async ({ page }) => {
    await start(page);
    await openTopic(page, "camera");
    const box = page.locator("#msgbox");
    await box.click();
    await box.pressSequentially("read ");
    const text = "line 1\nline 2\nline 3\nline 4\nline 5";
    await box.evaluate((el, t) => {
      const dt = new DataTransfer();
      dt.setData("text/plain", t);
      el.dispatchEvent(new ClipboardEvent("paste", { clipboardData: dt, bubbles: true, cancelable: true }));
    }, text);
    await expect(box).toHaveValue("read [Pasted text #1 +5 lines] ");
    const chip = page.locator("#pastes .pastec");
    await expect(chip).toHaveText("Pasted text #1 +5 lines · Show");
    await chip.click();
    await expect(box).toHaveValue(`read ${text} `);
    await expect(chip).toHaveText("Pasted text #1 +5 lines · Hide");
    await chip.click();
    await expect(box).toHaveValue("read [Pasted text #1 +5 lines] ");
    await box.evaluate((el: HTMLTextAreaElement) => {
      el.focus();
      el.setSelectionRange(10, 10);
      el.dispatchEvent(new MouseEvent("click", { bubbles: true }));
    });
    await expect(box).toHaveValue(`read ${text} `);
    await page.locator("#pastes .pastec").click();
    const sent = page.waitForRequest((r) => r.method() === "POST" && /\/messages$/.test(r.url()));
    await box.press("End");
    await page.keyboard.press("Enter");
    expect((await sent).postDataJSON().text).toBe(`read ${text}`);
  });

  test("UC-nier-13: pasting an image attaches it to the topic and mentions it in the message", async ({ page }) => {
    await start(page);
    await openTopic(page, "camera");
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
    await expect(box).toHaveValue("look at this [Image #1] ");
    const sent = page.waitForRequest((r) => r.method() === "POST" && /\/messages$/.test(r.url()));
    await page.keyboard.press("Enter");
    expect((await sent).postDataJSON().text).toMatch(/^look at this @in\/pasted-\d{8}-\d{6}\.png$/);
    const bubble = page.locator(".msg.user .bubble").last();
    await expect(bubble.locator(".imgchip")).toHaveText("Image 1");
    await expect(bubble).not.toContainText("pasted-");
  });

  test("UC-nier-13: a screenshot pasted in the desktop app, which WebKitGTK leaves out of the paste event, is read from the clipboard and attached", async ({ page }) => {
    await start(page);
    await openTopic(page, "camera");
    const box = page.locator("#msgbox");
    await box.click();
    await box.pressSequentially("look");
    await page.evaluate(() => {
      const png = new Blob([new Uint8Array([137, 80, 78, 71])], { type: "image/png" });
      Object.defineProperty(navigator.clipboard, "read", { value: () => Promise.resolve([new ClipboardItem({ "image/png": png })]) });
    });
    const put = page.waitForRequest((r) => r.method() === "PUT" && /\/folder\/in\/pasted-\d{8}-\d{6}\.png/.test(r.url()));
    await box.evaluate((el) => {
      el.dispatchEvent(new ClipboardEvent("paste", { clipboardData: new DataTransfer(), bubbles: true, cancelable: true }));
    });
    await put;
    await expect(box).toHaveValue("look [Image #1] ");
  });

  test("UC-nier-13: pasting text leaves it to the box and never reads the clipboard", async ({ page }) => {
    await start(page);
    await openTopic(page, "camera");
    const box = page.locator("#msgbox");
    await box.click();
    const got = await box.evaluate((el) => {
      let read = false;
      Object.defineProperty(navigator.clipboard, "read", { value: () => ((read = true), Promise.resolve([])) });
      const dt = new DataTransfer();
      dt.setData("text/plain", "hello");
      const cancelled = !el.dispatchEvent(new ClipboardEvent("paste", { clipboardData: dt, bubbles: true, cancelable: true }));
      return { cancelled, read };
    });
    expect(got).toEqual({ cancelled: false, read: false });
  });

  test("UC-attach-1: the paperclip picks files, uploads them to the topic and mentions them", async ({ page }) => {
    await start(page);
    await openTopic(page, "camera");
    const box = page.locator("#msgbox");
    const put = page.waitForRequest((r) => r.method() === "PUT" && /\/folder\/in\/notes\.txt/.test(r.url()));
    const chooser = page.waitForEvent("filechooser");
    await page.locator("#attachBtn").click();
    await (await chooser).setFiles({ name: "notes.txt", mimeType: "text/plain", buffer: Buffer.from("hello") });
    await put;
    await expect(box).toHaveValue(/@in\/notes\.txt/);
  });

  test("UC-nier-14: an agent reply renders as formatted text, not one block", async ({ page }) => {
    await start(page);
    await openTopic(page, "camera");
    await page.request.post("/dev/assistant", { data: { thread_id: 9, text: "## Result\n\n- first **bold**\n- second `code`\n\n1. one\n2. two\n\n| a | b |\n|---|---|\n| 1 | 2 |" } });
    await page.reload();
    await openTopic(page, "camera");
    const last = page.locator(".msg.agent").last();
    await expect(last.locator("h3, h2")).toHaveCount(1, { timeout: 8000 });
    await expect(last.locator("ul li")).toHaveCount(2);
    await expect(last.locator("ol li")).toHaveCount(2);
    await expect(last.locator("table td")).toHaveCount(2);
  });

  test("UC-commands-5: the menu lists skills from the server and never /memory", async ({ page }) => {
    await start(page);
    await openTopic(page, "camera");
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
    await openTopic(page, "camera");
    await sendMessage(page, "/compact keep the numbers");
    await expect(page.locator(".marker").last()).toHaveText("Conversation compacted");
    await expect(page.locator(".bubble").filter({ hasText: "/compact" })).toHaveCount(0);
  });

  test("UC-commands-3: a blocked command typed in full is refused with its reason", async ({ page }) => {
    await start(page);
    await openTopic(page, "camera");
    await sendMessage(page, "/memory");
    await expect(page.locator("#toastT")).toContainText("not available in Nier");
  });

  test("UC-commands-4: a skill goes to the agent as a message", async ({ page }) => {
    await start(page);
    await openTopic(page, "camera");
    await sendMessage(page, "/ciel check issues");
    await expect(page.locator(".msg.user .bubble").last()).toHaveText("/ciel check issues");
  });
  test("UC-send-1: the box clears and the bubble shows before the server answers", async ({ page }) => {
    await start(page);
    await openTopic(page, "camera");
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

  test("UC-send-3: a message the server accepted but has not typed yet says queued", async ({ page }) => {
    await start(page);
    await openTopic(page, "camera");
    await post(page, "/dev/hold-delivery", { on: true });
    await sendMessage(page, "held back");
    await expect(page.locator(".msg.user .stamp.queued")).toHaveText("queued", { timeout: 4000 });
    await expect(page.locator(".msg.user .stamp.sending")).toHaveCount(0);
  });

  test("UC-send-2: a failed send says Not sent with Retry and Edit", async ({ page }) => {
    await start(page);
    await openTopic(page, "camera");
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
    await openTopic(page, "camera");
    await post(page, "/dev/fail-delivery", { on: true });
    await sendMessage(page, "fix me");
    await page.locator(".msg.user .stamp.failed").last().getByRole("button", { name: "Edit" }).click();
    await expect(page.locator("#msgbox")).toHaveValue("fix me");
    await expect(page.locator(".msg.user .bubble", { hasText: "fix me" })).toHaveCount(0);
  });

  test("UC-send-11: Interrupt while the agent starts puts the waiting message back in the box", async ({ page }) => {
    await start(page);
    await openTopic(page, "camera");
    const box = page.locator("#msgbox");
    await post(page, "/dev/hold-delivery", { on: true });
    await sendMessage(page, "first words");
    await expect(page.locator(".msg.user .stamp.queued")).toBeVisible();
    await box.fill("kept draft");
    await page.request.post("/api/threads/9/interrupt");
    await expect(box).toHaveValue("first words\n\nkept draft");
    await expect(page.locator(".msg.user .bubble", { hasText: "first words" })).toHaveCount(0);
    await expect(page.locator(".stamp.failed")).toHaveCount(0);
    await expect(page.locator("#act [data-act=interrupt]")).toHaveCount(0);
  });

  test("UC-send-2: a send the server refused with a 5xx says not sent yet and Retry sends it again at once", async ({ page }) => {
    await start(page);
    await openTopic(page, "camera");
    let refuse = true;
    await page.route("**/api/threads/*/messages", async (route) => {
      if (route.request().method() === "POST" && refuse) return route.fulfill({ status: 500, contentType: "application/json", body: JSON.stringify({ error: "server down" }) });
      return route.continue();
    });
    await sendMessage(page, "offline one");
    const stamp = page.locator(".msg.user .stamp.failed").last();
    await expect(stamp).toContainText("not sent yet, retrying");
    refuse = false;
    await stamp.getByRole("button", { name: "Retry" }).click();
    await expect(page.locator(".stamp.failed")).toHaveCount(0);
    await expect(page.locator(".msg.agent").last()).toContainText("Echo: offline one", { timeout: 8000 });
    await expect(page.locator(".msg.user .bubble", { hasText: "offline one" })).toHaveCount(1);
  });
  test("UC-composer-1: Ctrl+C clears the typed text and Up brings it back", async ({ page }) => {
    await start(page);
    await openTopic(page, "camera");
    const box = page.locator("#msgbox");
    await box.click();
    await box.fill("draft to lose");
    await box.press("Control+c");
    await expect(box).toHaveValue("");
    await box.press("ArrowUp");
    await expect(box).toHaveValue("draft to lose");
  });

  test("UC-composer-1: Ctrl+C with a selection copies and keeps the text", async ({ page }) => {
    await start(page);
    await openTopic(page, "camera");
    const box = page.locator("#msgbox");
    await box.click();
    await box.fill("keep this");
    await box.press("Control+a");
    await box.press("Control+c");
    await expect(box).toHaveValue("keep this");
  });

  test("UC-composer-2: Esc Esc clears the box and the cleared text can be recalled with Up", async ({ page }) => {
    await start(page);
    await openTopic(page, "camera");
    const box = page.locator("#msgbox");
    await box.click();
    await box.fill("cleared by escape");
    await page.keyboard.press("Escape");
    await page.keyboard.press("Escape");
    await expect(box).toHaveValue("");
    await box.click();
    await box.press("ArrowUp");
    await expect(box).toHaveValue("cleared by escape");
  });

  test("UC-composer-3: Ctrl+S stashes the text and it returns after the next send", async ({ page }) => {
    await start(page);
    await openTopic(page, "camera");
    const box = page.locator("#msgbox");
    await box.click();
    await box.fill("put aside");
    await box.press("Control+s");
    await expect(box).toHaveValue("");
    await expect(page.locator("#stashTag")).toBeVisible();
    await box.fill("quick question");
    await box.press("Enter");
    await expect(box).toHaveValue("put aside");
    await expect(page.locator("#stashTag")).toBeHidden();
  });

  test("UC-composer-3: Ctrl+S in an empty box brings the stash back", async ({ page }) => {
    await start(page);
    await openTopic(page, "camera");
    const box = page.locator("#msgbox");
    await box.click();
    await box.fill("aside again");
    await box.press("Control+s");
    await box.press("Control+s");
    await expect(box).toHaveValue("aside again");
    await expect(page.locator("#stashTag")).toBeHidden();
  });

  test("UC-composer-4: Ctrl+R opens the prompt history search", async ({ page }) => {
    await start(page);
    await openTopic(page, "camera");
    await page.locator("#msgbox").click();
    await page.keyboard.press("Control+r");
    await expect(page.locator("#hs")).toBeVisible();
  });

  test("UC-composer-5: Ctrl+F finds in the conversation, Enter and Shift+Enter move, Esc closes", async ({ page }) => {
    await start(page);
    await openTopic(page, "camera");
    await page.keyboard.press("Control+f");
    const input = page.locator("#findInput");
    await expect(input).toBeFocused();
    await input.fill("a");
    await expect(page.locator("#findCount")).toHaveText(/^1 of \d+$/);
    await input.press("Enter");
    await expect(page.locator("#findCount")).toHaveText(/^2 of \d+$/);
    await input.press("Shift+Enter");
    await expect(page.locator("#findCount")).toHaveText(/^1 of \d+$/);
    const marked = await page.evaluate(() => {
      const css = CSS as unknown as { highlights?: Map<string, { size: number }> };
      return css.highlights ? (css.highlights.get("find-cur")?.size ?? 0) : 1;
    });
    expect(marked).toBe(1);
    await input.fill("zzzzqq");
    await expect(page.locator("#findCount")).toHaveText("no matches");
    await input.press("Escape");
    await expect(page.locator("#findbar")).toHaveCount(0);
  });

  test("UC-composer-6: Alt+Up and Alt+Down outside the box jump between your own messages", async ({ page }) => {
    await start(page);
    await openTopic(page, "camera");
    await sendMessage(page, "first mark");
    await expect(page.locator(".msg.agent").last()).toContainText("Echo: first mark", { timeout: 8000 });
    const long = "filler ".repeat(120);
    for (let n = 0; n < 8; n++) await post(page, "/dev/assistant", { thread_id: 9, text: `${long} ${n}` });
    await sendMessage(page, "second mark");
    await expect(page.locator(".msg.agent").last()).toContainText("Echo: second mark", { timeout: 8000 });
    await page.evaluate(() => (document.activeElement as HTMLElement | null)?.blur());
    const thread = page.locator("#thread");
    const bottom = await thread.evaluate((el) => el.scrollTop);
    await page.keyboard.press("Alt+ArrowUp");
    const first = page.locator(".msg.user .bubble", { hasText: "first mark" });
    await expect
      .poll(async () => {
        const t = (await thread.boundingBox())!.y;
        const b = (await first.boundingBox())!.y;
        return Math.abs(b - t) < 30;
      })
      .toBe(true);
    const afterUp = await thread.evaluate((el) => el.scrollTop);
    expect(afterUp).toBeLessThan(bottom);
    await page.keyboard.press("Alt+ArrowDown");
    await expect.poll(() => thread.evaluate((el) => el.scrollTop)).toBeGreaterThan(afterUp);
  });

  test("UC-composer-7: ? in an empty box opens the help and in a box with text types the character", async ({ page }) => {
    await start(page);
    await openTopic(page, "camera");
    const box = page.locator("#msgbox");
    await box.click();
    await box.press("?");
    await expect(page.locator("#help")).toBeVisible();
    await page.keyboard.press("Escape");
    await expect(page.locator("#help")).toHaveCount(0);
    await box.click();
    await box.pressSequentially("why?");
    await expect(box).toHaveValue("why?");
  });

  test("UC-composer-8: a slash after a space opens the commands menu and Tab takes the top match", async ({ page }) => {
    await start(page);
    await openTopic(page, "camera");
    const box = page.locator("#msgbox");
    await box.click();
    await box.pressSequentially("please run /comp");
    const menu = page.locator("#ac");
    await expect(menu).toContainText("/compact");
    await box.press("Tab");
    await expect(box).toHaveValue("please run /compact ");
    await expect(menu).toHaveCount(0);
  });

  test("UC-composer-9: a slash inside a word does not open the menu", async ({ page }) => {
    await start(page);
    await openTopic(page, "camera");
    const box = page.locator("#msgbox");
    await box.click();
    await box.pressSequentially("and/or src/co");
    await expect(page.locator("#ac")).toHaveCount(0);
  });

  test("UC-composer-10: on pi, Ctrl+] then a character moves the caret to its next occurrence", async ({ page }) => {
    await start(page);
    await openTopic(page, "kiosk");
    const box = page.locator("#msgbox");
    await box.click();
    await box.fill("hello world");
    await box.press("Home");
    await box.press("Control+]");
    await expect(page.locator("#jumpTag")).toBeVisible();
    await box.press("o");
    await expect(page.locator("#jumpTag")).toBeHidden();
    await expect(box).toHaveValue("hello world");
    expect(await box.evaluate((el) => (el as HTMLTextAreaElement).selectionStart)).toBe(4);
  });

  test("UC-composer-11: the word ultrathink shows a small tag and is still sent as typed", async ({ page }) => {
    await start(page);
    await openTopic(page, "camera");
    const box = page.locator("#msgbox");
    await box.click();
    await expect(page.locator("#ultraTag")).toBeHidden();
    await box.fill("please ultrathink about this");
    await expect(page.locator("#ultraTag")).toBeVisible();
    await box.press("Enter");
    await expect(page.locator(".msg.user .bubble").last()).toHaveText("please ultrathink about this");
    await expect(page.locator("#ultraTag")).toBeHidden();
  });

  test("UC-model-3: the chip shows model, effort and context, choosing high calls the route", async ({ page }) => {
    await start(page);
    await openTopic(page, "camera");
    const chip = page.locator("#metaChip");
    await expect(chip).toHaveText("Opus 4.7medium34%");
    await chip.click();
    await expect(page.locator("#meta")).toBeVisible();
    await expect(page.locator("#metaCtx")).toContainText("68.0k / 200.0k tokens, 34%");
    await expect(page.locator("#metaCache")).toContainText("cache warm");
    const req = page.waitForRequest((r) => /\/api\/threads\/\d+\/model$/.test(r.url()) && r.method() === "POST");
    await page.locator('#meta [data-effort="high"]').click();
    expect((await req).postDataJSON()).toEqual({ effort: "high" });
    await expect(chip).toHaveText("Opus 4.7high34%");
    await expect(page.locator('#meta [data-effort="high"]')).toHaveAttribute("aria-checked", "true");
    await page.locator('#meta [data-model="sonnet"]').click();
    await expect(chip).toHaveText("Sonnet 4.7high34%");
    await expect(page.locator("#metaNote")).toHaveCount(0);
    const older = page.waitForRequest((r) => /\/api\/threads\/\d+\/model$/.test(r.url()) && r.method() === "POST");
    await page.locator('#meta [data-model="claude-opus-4-8"]').click();
    expect((await older).postDataJSON()).toEqual({ model: "claude-opus-4-8" });
    await expect(page.locator('#meta [data-model="claude-opus-4-8"]')).toHaveAttribute("aria-checked", "true");
  });

  test("UC-model-3: the context percentage turns amber at 80 or more and the menu runs Compact", async ({ page }) => {
    await start(page);
    await openTopic(page, "camera");
    const chip = page.locator("#metaChip");
    await expect(chip).not.toHaveClass(/high/);
    await post(page, "/dev/meta", { thread_id: 9, meta: { ctx_pct: 85, ctx_used: 170000 } });
    await expect(chip).toHaveText("Opus 4.7medium85%");
    await expect(chip).toHaveClass(/high/);
    await chip.click();
    await page.locator("#meta .btn", { hasText: "Compact" }).click();
    await expect(page.locator("#meta")).toHaveCount(0);
    await expect(page.locator(".marker").last()).toHaveText("Conversation compacted");
  });

  test("UC-model-3: a change during a turn says it applies after the turn", async ({ page }) => {
    await start(page);
    await post(page, "/dev/start-turn", {});
    await openTopic(page, "nier");
    await expect(page.locator("#act .av")).toBeVisible();
    await page.locator("#metaChip").click();
    await page.locator('#meta [data-effort="max"]').click();
    await expect(page.locator("#metaNote")).toHaveText("applies after this turn");
  });

  test("UC-model-3: Alt+P opens the model menu from the box and Esc closes it", async ({ page, isMobile }) => {
    test.skip(isMobile, "keys are for the desktop client");
    await start(page);
    await openTopic(page, "camera");
    await page.locator("#msgbox").click();
    await page.keyboard.press("Alt+p");
    await expect(page.locator("#meta")).toBeVisible();
    await page.keyboard.press("Escape");
    await expect(page.locator("#meta")).toHaveCount(0);
    await page.locator("#msgbox").click();
    await page.keyboard.type("/effort ");
    await page.keyboard.press("Enter");
    await expect(page.locator("#meta")).toBeVisible();
  });

  test("UC-model-3: /effort high sets the effort without opening the menu", async ({ page }) => {
    await start(page);
    await openTopic(page, "camera");
    await sendMessage(page, "/effort high");
    await expect(page.locator("#metaChip")).toHaveText("Opus 4.7high34%");
    await expect(page.locator("#meta")).toHaveCount(0);
  });

  test("UC-model-3: on a phone the menu fits the screen", async ({ page, isMobile }) => {
    test.skip(!isMobile, "phone only");
    await start(page);
    await openTopic(page, "camera");
    await page.locator("#metaChip").click();
    const box = await page.locator("#meta .mbox").boundingBox();
    const vp = page.viewportSize()!;
    expect(box!.x).toBeGreaterThanOrEqual(0);
    expect(box!.x + box!.width).toBeLessThanOrEqual(vp.width);
    expect(box!.y + box!.height).toBeLessThanOrEqual(vp.height + 1);
    await expect(page.locator('#meta [data-effort="max"]')).toBeVisible();
  });

  const holdTurn = async (page: import("@playwright/test").Page) => {
    await start(page);
    await post(page, "/dev/hold", { on: true });
    await post(page, "/dev/start-turn", {});
    await openTopic(page, "nier");
    await expect(page.locator("#act .av")).toBeVisible();
  };

  test("UC-shell-1: a ! command runs once, the box goes back to normal and the next message goes to the agent", async ({ page }) => {
    await start(page);
    await openTopic(page, "camera");
    const box = page.locator("#msgbox");
    await box.click();
    await box.pressSequentially("!git status");
    await expect(page.locator("#shellTag")).toBeVisible();
    await expect(page.locator("#cbox .shmark")).toHaveText("!");
    await box.press("Enter");
    await expect(page.locator("#shellTag")).toBeHidden();
    await expect(page.locator("#cbox .shmark")).toHaveCount(0);
    const cmd = page.locator(".msg.user").filter({ has: page.locator(".bubble.sh") }).last();
    await expect(cmd.locator(".bubble")).toHaveText("! git status");
    await expect(cmd.locator(".shcwd")).toHaveText(/^in \/home\/dev\/\.local\/share\/nier\/topics\/\d+$/);
    await expect(cmd.locator(".shse")).toHaveText("fatal: not a git repository (or any of the parent directories): .git");
    await expect(page.locator(".bubble.sh")).toHaveCount(1);
    await expect(page.locator("#thread")).not.toContainText("<bash-");
    const sent = page.waitForRequest((r) => r.method() === "POST" && /\/messages$/.test(r.url()));
    await box.pressSequentially("also review this");
    await box.press("Enter");
    expect((await sent).postDataJSON().text).toBe("also review this");
    await expect(page.locator(".msg.user .bubble").last()).toHaveText("also review this");
    await expect(page.locator(".msg.agent").last()).toContainText("Echo: also review this");
  });

  test("UC-shell-2: a command with no output says so, a long one folds", async ({ page }) => {
    await start(page);
    await openTopic(page, "camera");
    await sendMessage(page, "!true");
    await expect(page.locator(".msg.user .shout").last().locator(".shnone")).toHaveText("(no output)");
    await sendMessage(page, "!seq 40");
    const out = page.locator(".msg.user .shout").last();
    await expect(out.locator(".shmore")).toHaveText("Show all 40 lines");
    await expect(out.locator(".shbody")).toHaveClass(/fold/);
    await out.locator(".shmore").click();
    await expect(out.locator(".shbody")).not.toHaveClass(/fold/);
  });

  test("UC-shell-3: Esc in shell mode leaves it and keeps the text, without interrupting a running turn", async ({ page, isMobile }) => {
    test.skip(isMobile, "keys are for the desktop client");
    await holdTurn(page);
    let interrupted = false;
    page.on("request", (r) => {
      if (/\/interrupt$/.test(r.url())) interrupted = true;
    });
    const box = page.locator("#msgbox");
    await box.click();
    await box.pressSequentially("!ls -la");
    await expect(page.locator("#shellTag")).toBeVisible();
    await box.press("Escape");
    await expect(page.locator("#shellTag")).toBeHidden();
    await expect(box).toHaveValue("ls -la");
    await page.waitForTimeout(300);
    expect(interrupted).toBe(false);
    await expect(page.locator("#act .av")).toBeVisible();
  });

  test("UC-shell-4: an image pasted in shell mode is attached and the box leaves shell mode", async ({ page }) => {
    await start(page);
    await openTopic(page, "camera");
    const box = page.locator("#msgbox");
    await box.click();
    await box.pressSequentially("!");
    await expect(page.locator("#shellTag")).toBeVisible();
    const put = page.waitForRequest((r) => r.method() === "PUT" && /\/folder\/in\/pasted-\d{8}-\d{6}\.png/.test(r.url()));
    await box.evaluate((el) => {
      const dt = new DataTransfer();
      dt.items.add(new File([new Uint8Array([137, 80, 78, 71])], "image.png", { type: "image/png" }));
      el.dispatchEvent(new ClipboardEvent("paste", { clipboardData: dt, bubbles: true, cancelable: true }));
    });
    await put;
    await expect(page.locator("#shellTag")).toBeHidden();
    await expect(box).toHaveValue("[Image #1] ");
    const sent = page.waitForRequest((r) => r.method() === "POST" && /\/messages$/.test(r.url()));
    await box.pressSequentially("this is what shows");
    await box.press("Enter");
    expect((await sent).postDataJSON().text).toMatch(/^@in\/pasted-\d{8}-\d{6}\.png this is what shows$/);
  });

  test("UC-queue-8: Up in an empty box takes back the queued message", async ({ page, isMobile }) => {
    test.skip(isMobile, "keys are for the desktop client");
    await holdTurn(page);
    await sendMessage(page, "check the lock file too");
    const held = page.locator("#held [data-held]");
    await expect(held).toHaveCount(1);
    await expect(held).toContainText("check the lock file too");
    await expect(held).toContainText("Up to edit");
    await expect(page.locator(".msg.user:not([data-held]) .bubble").filter({ hasText: "check the lock file too" })).toHaveCount(0);
    await page.locator("#msgbox").press("ArrowUp");
    await expect(page.locator("#msgbox")).toHaveValue("check the lock file too");
    await expect(held).toHaveCount(0);
    const rows = (await (await page.request.get("/api/threads/6/held")).json()) as unknown[];
    expect(rows).toHaveLength(0);
  });

  test("UC-queue-8: without a held message Up still recalls the previous message", async ({ page, isMobile }) => {
    test.skip(isMobile, "keys are for the desktop client");
    await start(page);
    await openTopic(page, "camera");
    await sendMessage(page, "first line");
    await expect(page.locator(".msg.user .bubble").last()).toHaveText("first line");
    await page.locator("#msgbox").press("ArrowUp");
    await expect(page.locator("#msgbox")).toHaveValue("first line");
  });

  test("UC-queue-8: taking back a message the server already sent says Already sent and keeps a copy", async ({ page, isMobile }) => {
    test.skip(isMobile, "keys are for the desktop client");
    await holdTurn(page);
    await sendMessage(page, "too late to take back");
    await expect(page.locator("#held [data-held]")).toHaveCount(1);
    await post(page, "/dev/steal-held", {});
    await page.locator("#msgbox").press("ArrowUp");
    await expect(page.locator("#msgbox")).toHaveValue("too late to take back");
    await expect(page.locator("#toast")).toContainText("Already sent");
  });

  test("UC-queue-3: Ctrl+Enter with text during a turn sends it now instead of holding it", async ({ page, isMobile }) => {
    test.skip(isMobile, "keys are for the desktop client");
    await holdTurn(page);
    const box = page.locator("#msgbox");
    await box.fill("use the other branch");
    await box.press("Control+Enter");
    await expect(page.locator(".msg.user .bubble").last()).toHaveText("use the other branch");
    await expect(page.locator("#held [data-held]")).toHaveCount(0);
    await expect(box).toHaveValue("");
  });

  test("UC-queue-3: Ctrl+Enter in an empty box sends the queued messages now", async ({ page, isMobile }) => {
    test.skip(isMobile, "keys are for the desktop client");
    await holdTurn(page);
    await sendMessage(page, "queued note");
    await expect(page.locator("#held [data-held]")).toHaveCount(1);
    await page.locator("#msgbox").press("Control+Enter");
    await expect(page.locator("#held [data-held]")).toHaveCount(0);
    await expect(page.locator(".msg.user .bubble").last()).toHaveText("queued note");
  });

  test("UC-queue-1: a held message becomes a normal message when the turn ends", async ({ page }) => {
    await holdTurn(page);
    await sendMessage(page, "after you finish");
    await expect(page.locator("#held [data-held]")).toHaveCount(1);
    await page.locator('#act [data-act="interrupt"]').click();
    await expect(page.locator("#held [data-held]")).toHaveCount(0);
    await expect(page.locator(".msg.user .bubble").last()).toHaveText("after you finish");
  });

  test("UC-nier-9: a message sent while the server is down stays, shows as not sent yet, and arrives once when it is back", async ({ page }) => {
    await start(page);
    await openTopic(page, "camera");
    await post(page, "/dev/fail-post", { on: true, status: 502 });
    await sendMessage(page, "sent during the restart");
    const stamp = page.locator(".msg.user .stamp.failed").last();
    await expect(stamp).toContainText("not sent yet, retrying");
    await expect.poll(() => page.evaluate(() => Object.values(localStorage).some((v) => v.includes("sent during the restart")))).toBe(true);
    await post(page, "/dev/fail-post", { on: false });
    await expect(stamp).toHaveCount(0, { timeout: 15000 });
    await expect(page.locator(".msg.user .bubble", { hasText: "sent during the restart" })).toHaveCount(1);
    await page.waitForTimeout(2500);
    await expect(page.locator(".msg.user .bubble", { hasText: "sent during the restart" })).toHaveCount(1);
    await expect.poll(() => page.evaluate(() => localStorage.getItem("nier.pending.9"))).toBeNull();
  });

  test("UC-nier-9: a refused message (4xx) comes back in the box with the server's error", async ({ page }) => {
    await start(page);
    await openTopic(page, "camera");
    await post(page, "/dev/fail-post", { on: true, status: 409 });
    await sendMessage(page, "refused text");
    await expect(page.locator("#toastT")).toContainText("the server could not store the message");
    await expect(page.locator("#msgbox")).toHaveValue("refused text");
    await expect(page.locator(".msg.user .bubble", { hasText: "refused text" })).toHaveCount(0);
  });
});
