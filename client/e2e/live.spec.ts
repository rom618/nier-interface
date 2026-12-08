import { expect, test } from "@playwright/test";
import { openTopic, post, start } from "./helpers";

test.describe("live agent", () => {
  test("a working agent shows live activity and sub-agents, their transcript opens", async ({ page }) => {
    await start(page);
    await post(page, "/dev/start-turn", {});
    await openTopic(page, "nier");
    await expect(page.locator("#act .av")).toBeVisible();
    await expect(page.locator("#act .am")).toContainText("tokens");
    await expect(page.locator("#act .btn", { hasText: "Interrupt" })).toBeVisible();
    await expect(page.locator("#agChip")).toBeVisible({ timeout: 8000 });
    await page.locator("#agChip").click();
    const row = page.locator("#agbody .agr").first();
    await expect(row).toBeVisible({ timeout: 8000 });
    await row.click();
    await expect(page.locator("#agview")).toBeVisible();
    await expect(page.locator("#agview .agmeta")).toContainText("Explore");
    await expect(page.locator("#agview .agmeta .agtok")).toHaveAttribute("title", /Context at last request: .*\nOutput total: .*\nCache read total: .*\nCache write total: .*\nNew input total: /);
    await page.locator("#agBack").click();
    await expect(page.locator("#agview")).toHaveCount(0);
  });

  test("UC-agents-2: background tasks show above the box, the chip counts running ones, finished ones fold", async ({ page }) => {
    await start(page);
    await post(page, "/dev/start-turn", {});
    await openTopic(page, "nier");
    await expect(page.locator("#bgLine")).toBeVisible({ timeout: 8000 });
    await expect(page.locator("#bgLine")).toContainText("in background");
    await page.locator("#bgLine").click();
    await expect(page.locator("#agbody .agr").first()).toBeVisible();
    await expect
      .poll(() =>
        page.evaluate(() => {
          const line = document.querySelector("#bgLine .bgl")?.textContent ?? "0";
          const chip = [...document.querySelectorAll("#agChip span")].pop()?.textContent ?? "";
          return (line.match(/\d+/)?.[0] ?? "0") === chip;
        }),
      )
      .toBe(true);
    await expect(page.locator("#agcol .agdone")).not.toHaveAttribute("open", "");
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
    await sudo.locator(".rr").click();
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
    await empty.locator(".rr").click();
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
    await expect(page.locator(".sent")).toContainText("sent 1 answer");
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
