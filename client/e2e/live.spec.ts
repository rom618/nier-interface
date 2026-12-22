import { expect, test } from "@playwright/test";
import { isPhone, openTopic, post, sideView, start } from "./helpers";

test.describe("live agent", () => {
  test("a working agent shows live activity and sub-agents, their transcript opens", async ({ page }) => {
    await start(page);
    await post(page, "/dev/start-turn", {});
    await openTopic(page, "nier");
    await expect(page.locator("#act .av")).toBeVisible();
    await expect(page.locator("#act .am")).toContainText("tokens");
    await expect(page.locator("#act .btn", { hasText: "Interrupt" })).toBeVisible();
    if (isPhone(page)) await expect(page.locator("#agChip")).toBeVisible({ timeout: 8000 });
    await sideView(page, "agents");
    const row = page.locator("#agbody .agr").first();
    await expect(row).toBeVisible({ timeout: 8000 });
    await row.click();
    await expect(page.locator("#agview")).toBeVisible();
    await expect(page.locator("#agview .agmeta")).toContainText("Explore");
    await expect(page.locator("#agview .agmeta .agtok")).toHaveAttribute("title", /Context at last request: .*\nOutput total: .*\nCache read total: .*\nCache write total: .*\nNew input total: /);
    await page.locator("#agBack").click();
    await expect(page.locator("#agview")).toHaveCount(0);
  });

  test("UC-agents-2: the left column lists running shells above agents under Background, the chip counts them, finished ones fold, no bar above the box", async ({ page }) => {
    await start(page);
    await post(page, "/dev/start-turn", {});
    await openTopic(page, "nier");
    await post(page, "/dev/shell", { command: "sleep 600" });
    await expect(page.locator(isPhone(page) ? "#agChip" : "#tabAgents")).toContainText("background");
    await sideView(page, "agents");
    await expect(page.locator("#agbody > .agr").first()).toBeVisible({ timeout: 8000 });
    await expect(page.locator("#agbody .bgh")).toHaveText("Background");
    await expect(page.locator("#tabAgents")).toHaveText("Tasks & background");
    await expect(page.locator("#bgLine, .bgline")).toHaveCount(0);
    await expect
      .poll(() =>
        page.evaluate(() => {
          const rows = [...document.querySelectorAll("#agbody > .agr")];
          const kinds = rows.map((r) => (r.classList.contains("shell") ? "s" : "a")).join("");
          const chip = [...document.querySelectorAll("#agChip span")].pop()?.textContent ?? "";
          return /^s*a*$/.test(kinds) && kinds.includes("s") && (!document.querySelector("#agChip:not([hidden])") || String(rows.length) === chip);
        }),
      )
      .toBe(true);
    await expect(page.locator("#agcol .agdone")).toBeVisible({ timeout: 15000 });
    await expect(page.locator("#agcol .agdone")).not.toHaveAttribute("open", "");
  });

  test("UC-tasks-2: on the phone the tasks chip opens the column with the thread's tasks above Background", async ({ page, isMobile }) => {
    test.skip(!isMobile, "phone layout");
    await start(page);
    await post(page, "/dev/tasks", { thread_id: 6, tasks: [{ id: "1", text: "fix image pasting", state: "run", progress: 2 }] });
    await openTopic(page, "nier");
    await expect(page.locator("#tasksN")).toHaveText("1");
    await page.locator("#tasksChip").click();
    await expect(page.locator("#agcol")).toBeVisible();
    await expect(page.locator("#agcol #tasklist li .tkp i.on")).toHaveCount(2);
    await expect(page.locator("#thread #tasklist")).toHaveCount(0);
  });

  test("UC-read-1: a read conversation stays read after a reload, a new reply elsewhere marks it again", async ({ page }) => {
    await start(page);
    const slot = page.locator(".slot[data-topic='camera']");
    await expect(slot).toHaveAttribute("aria-label", /your turn/);
    await openTopic(page, "camera");
    await openTopic(page, "aether");
    await expect(slot).not.toHaveAttribute("aria-label", /your turn/);
    await page.reload();
    await page.waitForSelector(".slot");
    await expect(slot).toHaveAttribute("aria-label", /idle/);
    await post(page, "/dev/reply", { thread_id: 9 });
    await expect(slot).toHaveAttribute("aria-label", /your turn/);
    await openTopic(page, "camera");
    await post(page, "/dev/reply", { thread_id: 9 });
    await openTopic(page, "aether");
    await expect(slot).toHaveAttribute("aria-label", /idle/);
  });

  test("a new blocking item in another topic reaches the rail and the slot mark", async ({ page }) => {
    await start(page);
    await post(page, "/dev/simulate", { kind: "other" });
    await expect(page.locator(".slot[data-topic='kiosk'] .dot")).toBeVisible();
  });

  test("a non-sudo script runs from the rail and closes with its log, a sudo one says why not", async ({ page, isMobile }) => {
    await start(page);
    await openTopic(page, "camera");
    await page.locator(isMobile ? "#needChip" : "#todoBtn").click();
    const row = page.locator('#rb .ri[data-id="20"]');
    await row.locator(".rr").click();
    await row.getByRole("button", { name: "Run", exact: true }).click();
    await expect(page.locator('#rb .ri.closed[data-id="20"]')).toContainText("ran refresh-index.sh", { timeout: 8000 });
    const sudo = page.locator('#rb .ri[data-id="5"]');
    await sudo.locator(".chevb").click();
    await sudo.getByRole("button", { name: /Run, asks your password/ }).click();
    await expect(sudo).toContainText("not available yet");
  });

  test("UC-todo-script-view: view script shows the text, and says so when the script text is empty", async ({ page, isMobile }) => {
    await page.route("**/api/items*", async (route) => {
      const res = await route.fetch();
      const list = (await res.json()) as { id: number; body?: string | null }[];
      await route.fulfill({ response: res, json: list.map((i) => (i.id === 5 ? { ...i, body: "" } : i)) });
    });
    await start(page);
    await openTopic(page, "camera");
    await page.locator(isMobile ? "#needChip" : "#todoBtn").click();
    const withText = page.locator('#rb .ri[data-id="20"]');
    await withText.locator(".rr").click();
    await withText.getByText("view script").click();
    await expect(withText.locator("pre.cmd")).toContainText("rescan --all");
    const empty = page.locator('#rb .ri[data-id="5"]');
    await empty.locator(".chevb").click();
    await empty.getByText("view script").click();
    await expect(empty.locator("pre.cmd")).toHaveCount(0);
    await expect(empty).toContainText("The script text is not available here");
  });

  test("UC-todo-script-dismiss: Not now on a script card removes it without running it", async ({ page, isMobile }) => {
    await start(page);
    await openTopic(page, "camera");
    await page.locator(isMobile ? "#needChip" : "#todoBtn").click();
    const row = page.locator('#rb .ri[data-id="20"]');
    await row.locator(".rr").click();
    await row.getByText("Not now").click();
    await expect(page.locator('#rb .ri[data-id="20"]')).toHaveCount(0);
  });

  test("a selected non-blocking answer waits in the outbox, Send now delivers it as results", async ({ page }) => {
    await start(page);
    await page.locator("#laterChip").click();
    const li = page.locator('.laterpop .ri[data-id="4"]');
    await li.locator(".rr").click();
    await li.getByRole("button", { name: "Done", exact: true }).click();
    await page.keyboard.press("Escape");
    await expect(page.locator("#outbox")).toContainText("1 answer go with your next message");
    await page.locator('#outbox [data-act="obsend"]').click();
    await expect(page.locator(".sent")).toContainText("Your answers in Nier (1)");
    await expect(page.locator("#outbox")).toHaveCount(0);
  });

  test("stats screen shows the week, topics and the ledger", async ({ page }) => {
    await start(page);
    await page.locator("#statsBtn").click();
    await expect(page.locator("#weekCard")).toContainText("56%");
    await expect(page.locator("#topicTable")).toContainText("Claude Code outside Nier");
    await expect(page.locator("#topicTable")).toContainText("Not Claude Code");
    await expect(page.locator("#monthCard")).toContainText("of this billing month");
    await page.locator("#acctSeg button", { hasText: "Rom Ciel" }).click();
    await expect(page.locator("#weekCard")).toContainText("19%");
    await page.locator("#ledgerBox summary").click();
    await expect(page.locator("#ledger")).toContainText("Capacity");
    await page.locator("#statsBtn").click();
    await expect(page.locator("#v-chat")).toBeVisible();
  });
});

test.describe("task review", () => {
  test("UC-tasks-3: Review sends the premade review prompt to the agent of the thread", async ({ page, isMobile }) => {
    test.skip(isMobile, "the left column is a desktop surface");
    await start(page);
    await post(page, "/dev/tasks", { thread_id: 6, tasks: [{ id: "1", text: "fix image pasting", state: "run", progress: 2 }] });
    await openTopic(page, "nier");
    await page.locator('#agcol [data-act="review-tasks"]').click();
    await expect(page.locator(".msg.user").last()).toContainText("Review your task list.");
    await expect(page.locator(".msg.user").last()).toContainText("Needs me");
  });

  test("UC-tasks-5: Do kept sends the premade prompt to work through the agent's own to-dos", async ({ page, isMobile }) => {
    test.skip(isMobile, "the left column is a desktop surface");
    await start(page);
    await expect(page.locator('#agcol [data-act="do-kept"]')).toHaveCount(0);
    const later = { kind: "later", short: "U1: to test", choices: [{ id: "done", label: "Done" }], allow_other: false, blocking: false, owner: "agent" };
    await post(page, "/dev/item", { topic_id: 1, item: { ...later, text: "La Poste U1: to test with a real message" } });
    const btn = page.locator('#agcol [data-act="do-kept"]');
    await expect(btn).toHaveText("Do them");
    await expect(page.locator("#agcol .tkkept summary")).toContainText("Kept by the agent (1)");
    await btn.click();
    await expect(page.locator("#agcol .tkkept")).not.toHaveAttribute("open", "");
    await expect(page.locator(".msg.user").last()).toContainText("Do the to-dos you kept for yourself");
    await expect(page.locator(".msg.user").last()).toContainText("item-done");
  });
});

test.describe("task activity", () => {
  test("UC-tasks-4: an in-progress task spins only while the conversation's agent works, else it shows a still mark", async ({ page, isMobile }) => {
    test.skip(isMobile, "the left column is a desktop surface");
    await start(page);
    await post(page, "/dev/tasks", { thread_id: 6, tasks: [{ id: "1", text: "fix image pasting", state: "run", progress: 2 }] });
    await openTopic(page, "nier");
    const row = page.locator("#agcol #tasklist li.run");
    await expect(row).toHaveAttribute("data-active", "false");
    await expect(row.locator(".tkidle")).toBeVisible();
    await expect(row.locator(".spin")).toHaveCount(0);
    await post(page, "/dev/start-turn", {});
    await expect(row).toHaveAttribute("data-active", "true");
    await expect(row.locator(".spin")).toBeVisible();
  });
});
