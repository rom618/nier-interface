import { expect, test } from "@playwright/test";
import { openTopic, post, sendMessage, start } from "./helpers";

test.describe("keyboard", () => {
  test.skip(({ isMobile }) => !!isMobile, "keys are for the desktop client");

  test("UC-slots-4: Alt+digit switches slots, Alt+Shift for slots 11-20", async ({ page }) => {
    await start(page);
    await page.locator("body").click({ position: { x: 5, y: 450 } });
    await page.keyboard.press("Alt+Digit5");
    await expect(page.locator("#crumb .area").first()).toHaveText("camera");
    await page.keyboard.press("Alt+Digit3");
    await expect(page.locator("#crumb .area").first()).toHaveText("nier");
    await page.keyboard.press("Alt+Digit0");
    await expect(page.locator("#swAssign")).toContainText("Slot 10 is empty");
    await page.keyboard.press("Escape");
    await expect(page.locator("#crumb .area").first()).toHaveText("nier");
    await page.keyboard.press("Alt+Shift+Digit1");
    await expect(page.locator("#crumb .area").first()).toHaveText("kiosk");
    await page.keyboard.press("Alt+Digit1");
    await expect(page.locator("#crumb .area").first()).toHaveText("rabbit");
  });

  test("UC-composer-12: typing with the focus outside the box writes in the box, digits included, and switches nothing", async ({ page }) => {
    await start(page);
    await page.locator('.slot[data-topic="camera"]').click();
    await page.locator("#msgbox").fill("start ");
    await page.locator("body").click({ position: { x: 5, y: 450 } });
    await expect(page.locator("#msgbox")).not.toBeFocused();
    await page.keyboard.type("go 3 c t g?");
    await expect(page.locator("#msgbox")).toHaveValue("start go 3 c t g?");
    await expect(page.locator("#msgbox")).toBeFocused();
    await expect(page.locator("#crumb .area").first()).toHaveText("camera");
    await expect(page.locator("#tri")).toHaveCount(0);
    await expect(page.locator("#sw")).toHaveCount(0);
  });

  test("UC-composer-12: Ctrl+V with the focus outside the box pastes into the box", async ({ page }) => {
    await start(page);
    await page.locator('.slot[data-topic="camera"]').click();
    await page.locator("body").click({ position: { x: 5, y: 450 } });
    await page.evaluate(() => {
      const box = document.getElementById("msgbox") as HTMLTextAreaElement;
      box.addEventListener("paste", (e) => e.clipboardData && document.activeElement === box && box.setAttribute("data-pasted", "1"));
    });
    await page.keyboard.press("Control+v");
    await expect(page.locator("#msgbox")).toBeFocused();
    await expect(page.locator("#msgbox")).toHaveAttribute("data-pasted", "1");
  });

  test("UC-composer-12: keys keep their meaning in a field, a window, on a button and in an empty box", async ({ page }) => {
    await start(page);
    await page.locator('.slot[data-topic="camera"]').click();
    await page.locator("body").click({ position: { x: 5, y: 450 } });
    await page.keyboard.press("?");
    await expect(page.locator("#help")).toBeVisible();
    await page.keyboard.type("ab");
    await expect(page.locator("#msgbox")).toHaveValue("");
    await page.keyboard.press("Escape");
    await page.keyboard.press("Control+k");
    await page.keyboard.type("mus");
    await expect(page.locator("#msgbox")).toHaveValue("");
  });

  test("UC-slots-1: Ctrl+digit places and pins the open topic, Ctrl+Shift+digit in 11-20, swapping when occupied", async ({ page }) => {
    await start(page);
    await page.locator('.slot[data-topic="camera"]').click();
    await page.keyboard.press("Control+Shift+Digit5");
    await expect(page.locator('.slot[data-i="14"]')).toHaveAttribute("data-topic", "camera");
    await expect(page.locator('.slot[data-i="4"]')).not.toHaveAttribute("data-topic", /.+/);
    await expect.poll(async () => ((await (await page.request.get("/api/slots")).json()) as { pinned: boolean[] }).pinned[14]).toBe(true);
    await page.keyboard.press("Control+Digit1");
    await expect(page.locator('.slot[data-i="0"]')).toHaveAttribute("data-topic", "camera");
    await expect(page.locator('.slot[data-i="14"]')).toHaveAttribute("data-topic", "rabbit");
    await expect(page.locator("#crumb .area").first()).toHaveText("camera");
  });

  test("UC-slots-4: Alt+digit switches while typing in the box", async ({ page }) => {
    await start(page);
    await page.locator('.slot[data-topic="camera"]').click();
    await page.locator("#msgbox").click();
    await page.keyboard.type("draft");
    await page.keyboard.press("Alt+Digit3");
    await expect(page.locator("#crumb .area").first()).toHaveText("nier");
    await page.locator('.slot[data-topic="camera"]').click();
    await expect(page.locator("#msgbox")).toHaveValue("draft");
  });

  test("UC-slots-2: clicking an empty slot opens the switcher to choose what goes there", async ({ page, isMobile }) => {
    test.skip(isMobile, "the slot bar is a strip on the phone");
    await start(page);
    await page.locator('.slot.empty[data-i="8"]').click();
    await expect(page.locator("#swAssign")).toContainText("Slot 9 is empty");
    await page.keyboard.type("music");
    await page.keyboard.press("Enter");
    await expect(page.locator('.slot[data-i="8"]')).toHaveAttribute("data-topic", "music");
  });

  test("UC-slots-2: the key of an empty slot opens the switcher to choose what goes there", async ({ page }) => {
    await start(page);
    await page.locator('.slot[data-topic="camera"]').click();
    await page.keyboard.press("Control+Shift+Digit5");
    await expect(page.locator('.slot[data-i="4"]')).not.toHaveAttribute("data-topic", /.+/);
    await page.locator("body").click({ position: { x: 5, y: 450 } });
    await page.keyboard.press("Alt+Digit5");
    await expect(page.locator("#swAssign")).toContainText("Slot 5 is empty");
    await page.keyboard.type("music");
    await page.keyboard.press("Enter");
    await expect(page.locator('.slot[data-i="4"]')).toHaveAttribute("data-topic", "music");
    await expect(page.locator("#crumb .area").first()).toHaveText("music");
    await expect(page.locator("#swAssign")).toHaveCount(0);
  });

  test("UC-slots-3: Alt+Shift digit on an empty second-row slot opens the switcher for it", async ({ page }) => {
    await start(page);
    await page.locator("body").click({ position: { x: 5, y: 450 } });
    await page.keyboard.press("Alt+Shift+Digit8");
    await expect(page.locator("#swAssign")).toContainText("Slot 18 is empty");
    await page.keyboard.press("Escape");
    await expect(page.locator("#swAssign")).toHaveCount(0);
  });

  test("digits type into the composer instead of switching", async ({ page }) => {
    await start(page);
    await page.locator('.slot[data-topic="camera"]').click();
    await page.locator("#msgbox").click();
    await page.keyboard.type("123");
    await expect(page.locator("#msgbox")).toHaveValue("123");
    await expect(page.locator("#crumb .area").first()).toHaveText("camera");
  });

  test("a slot with a new reply shows a filled blue dot and a bold name", async ({ page, isMobile }) => {
    test.skip(isMobile, "the slot bar is a strip on the phone");
    await start(page);
    const slot = page.locator('.slot[data-topic="dotfiles"]');
    await expect(slot).toHaveAttribute("aria-label", /your turn/);
    await expect(slot).toHaveClass(/unread/);
    await expect(slot.locator(".dot.new")).toBeVisible();
    expect(await slot.locator(".sl").evaluate((el) => getComputedStyle(el).fontWeight)).toBe("700");
    await expect(page.locator('.slot.unread[aria-label$="idle"]')).toHaveCount(0);
    expect(await page.locator('.slot[aria-label$="idle"]').count()).toBeGreaterThan(0);
  });

  test("a topic with nothing waiting reopens on the thread you used last, also after a restart", async ({ page }) => {
    await start(page);
    await page.locator('.slot[data-topic="nier"]').click();
    await page.locator("#crumb .tpick").click();
    await page.locator('[data-thread="7"]').click();
    await expect(page.locator("#crumb .tpick")).toContainText("permission hook waits");
    await page.locator('.slot[data-topic="camera"]').click();
    await expect(page.locator("#crumb .area").first()).toHaveText("camera");
    await page.reload();
    await page.locator('.slot[data-topic="nier"]').click();
    await expect(page.locator("#crumb .tpick")).toContainText("permission hook waits");
  });

  test("a slot closes with its x or a middle-click, and the topic stays reachable", async ({ page, isMobile }) => {
    test.skip(isMobile, "the slot bar is a strip on the phone");
    await start(page);
    const kiosk = page.locator('.slot[data-topic="kiosk"]');
    await kiosk.hover();
    await kiosk.locator(".sx").click();
    await expect(page.locator('.slot[data-topic="kiosk"]')).toHaveCount(0);
    await expect(page.locator("#crumb .area").first()).not.toHaveText("kiosk");
    await page.locator('.slot[data-topic="music"]').click({ button: "middle" });
    await expect(page.locator('.slot[data-topic="music"]')).toHaveCount(0);
    await page.keyboard.press("Control+k");
    await expect(page.locator("#swq")).toBeFocused();
    await page.keyboard.type("kiosk");
    await page.locator('.swopen[data-open="kiosk"]').click();
    await expect(page.locator("#crumb .area").first()).toHaveText("kiosk");
  });

  test("Ctrl Z in the box undoes a paste and Ctrl Shift Z redoes it, also after the box was cleared by sending", async ({ page }) => {
    await start(page);
    await openTopic(page, "camera");
    const box = page.locator("#msgbox");
    await box.click();
    await page.keyboard.type("hello");
    await page.keyboard.insertText(" WRONG PASTE");
    await expect(box).toHaveValue("hello WRONG PASTE");
    await page.keyboard.press("Control+z");
    await expect(box).toHaveValue("hello");
    await page.keyboard.press("Control+Shift+z");
    await expect(box).toHaveValue("hello WRONG PASTE");
    await page.keyboard.press("Control+z");
    await page.keyboard.press("Enter");
    await expect(box).toHaveValue("");
    await page.keyboard.press("Control+z");
    await expect(box).toHaveValue("hello");
  });

  test("backslash then Enter in the box adds a new line instead of sending, as in Claude Code", async ({ page }) => {
    await start(page);
    await openTopic(page, "camera");
    const box = page.locator("#msgbox");
    await box.click();
    await page.keyboard.type("its blurry\\");
    await page.keyboard.press("Enter");
    await expect(box).toHaveValue("its blurry\n");
    await page.keyboard.type("in the settings");
    await page.keyboard.press("Enter");
    await expect(box).toHaveValue("");
    await expect(page.locator(".msg.user .bubble").last()).toHaveText("its blurry\nin the settings");
  });

  test("Alt shows the slot numbers", async ({ page }) => {
    await start(page);
    await page.keyboard.down("Alt");
    await expect(page.locator("body.alt")).toHaveCount(1);
    await page.keyboard.up("Alt");
    await expect(page.locator("body.alt")).toHaveCount(0);
  });

  test("holding Ctrl alone shows the slot numbers, a Ctrl shortcut does not", async ({ page }) => {
    await start(page);
    await page.keyboard.down("Control");
    await expect(page.locator("body.alt")).toHaveCount(1);
    await page.keyboard.up("Control");
    await expect(page.locator("body.alt")).toHaveCount(0);
    await page.keyboard.down("Control");
    await page.keyboard.press("k");
    await page.waitForTimeout(600);
    await expect(page.locator("body.alt")).toHaveCount(0);
    await page.keyboard.up("Control");
    await page.keyboard.press("Escape");
    await page.locator('.slot[data-topic="camera"]').click();
    await page.locator("#msgbox").click();
    await page.keyboard.down("Control");
    await page.keyboard.press("k");
    await page.waitForTimeout(600);
    await expect(page.locator("body.alt")).toHaveCount(0);
    await page.keyboard.up("Control");
  });

  test("Ctrl K opens the switcher, Enter opens, Ctrl K in the composer kills the line", async ({ page }) => {
    await start(page);
    await page.keyboard.press("Control+k");
    await expect(page.locator("#swq")).toBeFocused();
    await page.keyboard.type("music");
    await page.keyboard.press("Enter");
    await expect(page.locator("#crumb .area").first()).toHaveText("music");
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

  test("question mark opens the shortcuts when no question or text field is active, Escape closes", async ({ page }) => {
    await start(page);
    await openTopic(page, "camera");
    await expect(page.locator("#prompt")).toHaveCount(0);
    await page.locator("body").click({ position: { x: 5, y: 450 } });
    await page.keyboard.press("?");
    await expect(page.locator("#help")).toContainText("Jump to slot 1-10");
    await expect(page.locator("#help")).toContainText("Move the open topic to slot 1-10");
    await expect(page.locator("#help")).toContainText("Same as Claude Code");
    await page.keyboard.press("Escape");
    await expect(page.locator("#help")).toHaveCount(0);
  });

  test("question mark with a question open is typed into Other, not the shortcuts", async ({ page }) => {
    await start(page);
    await expect(page.locator("#prompt")).toBeVisible();
    await page.locator("body").click({ position: { x: 5, y: 450 } });
    await page.keyboard.press("?");
    await expect(page.locator("#help")).toHaveCount(0);
    await expect(page.locator("#prompt .opt.cur")).toContainText("Other");
    await expect(page.locator("#prompt textarea.pfin")).toHaveValue("?");
  });

  test("Go through blocking walks other topics' blocking items, one at a time, then review and send", async ({ page }) => {
    await start(page);
    await page.locator("#todoBtn").click();
    await page.locator('[data-act="triage"].goall').click();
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
    await expect(page.locator(".fl", { hasText: "allow: restart ciel-gate" })).toHaveCount(0);
    await expect
      .poll(async () => ((await (await page.request.get("/api/items")).json()) as { id: number }[]).some((i) => i.id === 19))
      .toBe(false);
  });

  test("Esc interrupts a working agent and Ctrl O shows details", async ({ page }) => {
    await start(page);
    await post(page, "/dev/start-turn", {});
    await page.keyboard.press("Alt+3");
    await expect(page.locator("#act .av")).toBeVisible();
    await expect(page.locator("#actCur")).toBeVisible();
    await page.keyboard.press("Control+o");
    await expect(page.locator("#detailTag")).toBeVisible();
    await page.keyboard.press("Control+o");
    await page.locator("body").click({ position: { x: 5, y: 450 } });
    await page.keyboard.press("Escape");
    await expect(page.locator("#act")).toHaveCount(0);
    await expect(page.locator(".msg.agent").last()).toContainText("Interrupted");
  });

  test("UC-bg-2: Ctrl+B with nothing running says so", async ({ page }) => {
    await start(page);
    await page.keyboard.press("Alt+3");
    await page.locator("body").click({ position: { x: 5, y: 450 } });
    await page.keyboard.press("Control+b");
    await expect(page.locator("#toastT")).toHaveText("no worker is running");
  });

  test("UC-esc-1: Esc Esc with text clears the box", async ({ page }) => {
    await start(page);
    await page.locator('.slot[data-topic="camera"]').click();
    const box = page.locator("#msgbox");
    await box.click();
    await box.pressSequentially("half a thought");
    await page.keyboard.press("Escape");
    await page.keyboard.press("Escape");
    await expect(box).toHaveValue("");
    await expect(page.locator("#rw")).toHaveCount(0);
  });

  test("UC-esc-2: Esc while working interrupts and keeps the text", async ({ page }) => {
    await start(page);
    await post(page, "/dev/start-turn", {});
    await page.keyboard.press("Alt+3");
    await expect(page.locator("#act .av")).toBeVisible();
    const box = page.locator("#msgbox");
    await box.click();
    await box.pressSequentially("next question");
    await page.keyboard.press("Escape");
    await expect(page.locator("#act")).toHaveCount(0);
    await expect(page.locator(".msg.agent").last()).toContainText("Interrupted");
    await expect(box).toHaveValue("next question");
  });

  test("UC-esc-3: Esc Esc idle with an empty box opens Rewind", async ({ page }) => {
    await start(page);
    await page.locator('.slot[data-topic="camera"]').click();
    await page.locator("body").click({ position: { x: 5, y: 450 } });
    await page.keyboard.press("Escape");
    await page.keyboard.press("Escape");
    await expect(page.locator("#rw")).toBeVisible();
    await page.keyboard.press("Escape");
    await expect(page.locator("#rw")).toHaveCount(0);
  });

  test("UC-esc-4: Esc refuses like Claude Code: a permission is denied and a question is dismissed", async ({ page }) => {
    await start(page);
    const tabs = page.locator("#prompt .ptab");
    const before = await tabs.count();
    await page.getByRole("tab", { name: "Permission" }).click();
    await page.locator("body").click({ position: { x: 5, y: 450 } });
    await page.keyboard.press("Escape");
    await expect(page.getByRole("radio", { name: "Deny" })).toBeChecked();
    await expect(tabs).toHaveCount(before);
    await page.locator("#prompt").focus();
    await page.keyboard.press("Escape");
    await expect(page.getByRole("tab", { name: "Permission" })).toHaveCount(0);
    await expect(tabs).toHaveCount(before - 1);
    await page.getByRole("tab", { name: /question|backup/i }).first().click();
    await page.locator("#prompt").focus();
    await page.keyboard.press("Escape");
    await expect(tabs).toHaveCount(before - 2);
  });

  test("UC-rewind-1: Rewind asks first, Restore removes the later messages and puts the text in the box", async ({ page }) => {
    await start(page);
    await page.locator('.slot[data-topic="camera"]').click();
    await sendMessage(page, "remember A");
    await expect(page.locator(".msg.agent").last()).toContainText("Echo: remember A");
    await sendMessage(page, "remember B");
    await expect(page.locator(".msg.agent").last()).toContainText("Echo: remember B");
    await page.locator("body").click({ position: { x: 5, y: 450 } });
    await page.keyboard.press("Escape");
    await page.keyboard.press("Escape");
    await page.locator("#rwres button", { hasText: "remember B" }).click();
    await expect(page.locator("#rwc")).toContainText("Restore the conversation to before this message (2 later messages leave it)");
    await expect(page.locator(".msg.user .bubble", { hasText: "remember B" })).toHaveCount(1);
    await page.getByRole("button", { name: "Never mind" }).click();
    await expect(page.locator("#rwres")).toBeVisible();
    await page.locator("#rwres button", { hasText: "remember B" }).click();
    await page.getByRole("button", { name: "Restore", exact: true }).click();
    await expect(page.locator("#rw")).toHaveCount(0);
    await expect(page.locator("#msgbox")).toHaveValue("remember B");
    await expect(page.locator(".msg.user .bubble", { hasText: "remember B" })).toHaveCount(0);
    await expect(page.locator(".msg.agent", { hasText: "Echo: remember A" })).toHaveCount(1);
    await expect(page.locator(".marker").last()).toHaveText("Rewound to an earlier message");
  });

  test("UC-tasks-1: the thread's tasks sit in the left column above Background, always shown, never in the conversation; Alt+T shows them from another view", async ({ page }) => {
    await page.addInitScript(() => localStorage.setItem("nier-prefs", JSON.stringify({ tasksOpen: false })));
    await start(page, { clearStorage: false });
    await post(page, "/dev/tasks", {
      thread_id: 6,
      tasks: [
        { id: "1", text: "fix image pasting", state: "run", progress: 3, note: "branch fix/paste-image, waiting for review" },
        { id: "2", text: "rename threads", state: "todo" },
        { id: "3", text: "old request", state: "done" },
      ],
    });
    await page.keyboard.press("Alt+3");
    await expect(page.locator("#tasksHead .tkc")).toHaveText("2");
    await expect(page.locator("#thread #tasklist, #thread #tasks")).toHaveCount(0);
    const list = page.locator("#agcol #tasklist");
    await expect(list.locator("li")).toHaveCount(2);
    await expect(page.locator("#agbody > :first-child")).toHaveId("tasks");
    const run = list.locator("li.run");
    await expect(run).toHaveAttribute("title", "3/5 \u2014 branch fix/paste-image, waiting for review");
    await expect(run.locator(".tkp i.on")).toHaveCount(3);
    await expect(run.locator(".tkp i")).toHaveCount(5);
    await expect(page.locator("#agcol .tkdone summary")).toHaveText("Done (1)");
    await page.locator("#agcol .tkdone summary").click();
    await expect(page.locator("#agcol .tkdone li.done .tkp i.on")).toHaveCount(5);
    await page.locator("#tabFiles").click();
    await expect(list).toHaveCount(0);
    await page.locator("#msgbox").click();
    await page.keyboard.press("Alt+t");
    await expect(list.locator("li")).toHaveCount(2);
    await expect(page.locator("#tabAgents")).toHaveAttribute("aria-pressed", "true");
    await page.keyboard.press("Alt+t");
    await expect(list.locator("li")).toHaveCount(2);
    await page.locator("#tabAgents").click();
    await expect(list.locator("li")).toHaveCount(2);
    await expect(page.locator("[id=help], .mbox")).toHaveCount(0);
  });

  test("UC-tasks-1: a checklist update that lands while the thread's task list is loading wins over the older list", async ({ page }) => {
    let released: () => void = () => undefined;
    const done = new Promise<void>((r) => (released = r));
    let calls = 0;
    await page.route("**/api/threads/6/tasks", async (route) => {
      calls++;
      if (calls !== 1) return route.fallback();
      const stale = await route.fetch();
      await post(page, "/dev/tasks", { thread_id: 6, tasks: [{ id: "1", text: "first", state: "done" }, { id: "2", text: "second", state: "done" }] });
      await page.waitForTimeout(400);
      await route.fulfill({ response: stale });
      released();
    });
    await start(page);
    await post(page, "/dev/tasks", { thread_id: 6, tasks: [{ id: "1", text: "first", state: "done" }, { id: "2", text: "second", state: "todo" }] });
    await page.keyboard.press("Alt+3");
    await done;
    await page.waitForTimeout(300);
    await expect(page.locator("#tasksHead .tkc")).toHaveText("0");
  });

  test("UC-tasks-1: a finished task moves under Done and the open count follows", async ({ page }) => {
    await start(page);
    await post(page, "/dev/tasks", { thread_id: 6, tasks: [{ id: "1", text: "first", state: "done" }, { id: "2", text: "second", state: "todo" }] });
    await page.keyboard.press("Alt+3");
    await page.locator("#tabAgents").click();
    await expect(page.locator("#agcol #tasklist li")).toHaveCount(1);
    await post(page, "/dev/tasks", { thread_id: 6, tasks: [{ id: "1", text: "first", state: "done" }, { id: "2", text: "second", state: "done" }] });
    await expect(page.locator("#agcol #tasklist li")).toHaveCount(0);
    await expect(page.locator("#agcol .tkdone summary")).toHaveText("Done (2)");
    await expect(page.locator("#tasksHead .tkc")).toHaveText("0");
  });
});
