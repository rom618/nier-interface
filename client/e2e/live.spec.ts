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
    await page.locator("#agBack").click();
    await expect(page.locator("#agview")).toHaveCount(0);
  });

  test("UC-agents-2: background tasks show above the box, the chip counts running ones, finished ones fold", async ({ page }) => {
    await start(page);
    await post(page, "/dev/start-turn", {});
    await openTopic(page, "nier");
    await expect(page.locator("#bgLine")).toBeVisible({ timeout: 8000 });
    await expect(page.locator("#bgLine")).toContainText("in background");
    const running = await page.locator("#bgLine .bgl").textContent();
    await page.locator("#bgLine").click();
    await expect(page.locator("#agbody .agr").first()).toBeVisible();
    const n = Number(running?.match(/\d+/)?.[0] ?? "0");
    await expect(page.locator("#agChip span").last()).toHaveText(String(n));
    await expect(page.locator("#agcol .agdone")).not.toHaveAttribute("open", "");
  });

  test("a new blocking item in another topic reaches the rail and the slot mark", async ({ page }) => {
    await start(page);
    await post(page, "/dev/simulate", { kind: "other" });
    await expect(page.locator(".slot[data-topic='kuro'] .dot")).toBeVisible();
  });

  test("a non-sudo script runs from the rail and closes with its log, a sudo one says why not", async ({ page, isMobile }) => {
    await start(page);
    await openTopic(page, "camille");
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
    await openTopic(page, "camille");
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
    await openTopic(page, "camille");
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
    await expect(page.locator("#topicTable")).toContainText("Outside Nier");
    await page.locator("#acctSeg button", { hasText: "Rom Ciel" }).click();
    await expect(page.locator("#weekCard")).toContainText("19%");
    await page.locator("#ledgerBox summary").click();
    await expect(page.locator("#ledger")).toContainText("Capacity");
    await page.locator("#statsBtn").click();
    await expect(page.locator("#v-chat")).toBeVisible();
  });
});
