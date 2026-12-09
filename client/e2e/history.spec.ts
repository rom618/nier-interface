import { expect, test } from "@playwright/test";
import { start } from "./helpers";

test.describe("earlier sessions", () => {
  test("UC-history-8: earlier sessions are folded above the first live message", async ({ page }) => {
    await start(page);
    const hist = page.locator("#history");
    await expect(hist.locator("summary")).toHaveText("Earlier sessions (3)");
    await expect(hist).not.toHaveAttribute("open", "");
    const firstChild = await page.locator("#inner > *").first().getAttribute("id");
    expect(firstChild).toBe("history");
    await expect(page.locator("#inner .msg.user").first()).toContainText("The backup timer failed again");
  });

  test("UC-history-8: opening a session shows read-only messages with engine, range, title and count", async ({ page }) => {
    await start(page);
    await page.locator("#history summary").click();
    const row = page.locator('.hs[data-transcript="101"]');
    await expect(row).toContainText("Claude Code");
    await expect(row).toContainText("Backup timer first look");
    await expect(row).toContainText("3 messages");
    await expect(page.locator('.hs[data-transcript="102"]')).toContainText("Session ff00ee11");
    await expect(page.locator('.hs[data-transcript="102"]')).toContainText("pi");
    await row.locator(".hrow").click();
    const body = row.locator(".hbody");
    await expect(body).toHaveAttribute("data-readonly", "true");
    await expect(body.locator(".msg")).toHaveCount(6);
    await expect(body).toContainText("Question 1 of session 101");
    await expect(body.locator("button, input, textarea")).toHaveCount(0);
    await expect(page.locator("#inner > .msg", { hasText: "of session 101" })).toHaveCount(0);
    await row.locator(".hrow").click();
    await expect(body).toHaveCount(0);
  });

  test("UC-history-12: a terminal session still in progress says why it is empty", async ({ page }) => {
    await page.route("**/api/threads/*/history", async (route) => {
      const res = await route.fetch();
      const list = (await res.json()) as { transcript_id: number }[];
      const changed = Date.now() - 4 * 60000;
      await route.fulfill({ response: res, json: list.map((e) => (e.transcript_id === 101 ? { ...e, events: 0, import_state: "settling", last_change: changed, settles_at: changed + 600000 } : e)) });
    });
    await start(page);
    await page.locator("#history summary").click();
    const row = page.locator('.hs[data-transcript="101"]');
    await row.locator(".hrow").click();
    await expect(row.locator(".hbody")).toContainText("Running in a terminal, shown here once it has been quiet for 10 minutes. Last changed 4m ago.");
    await expect(row.locator(".hbody")).not.toContainText("No messages in this session");
  });

  test("UC-history-8: a long session loads page by page", async ({ page }) => {
    await start(page);
    await page.locator("#history summary").click();
    const row = page.locator('.hs[data-transcript="103"]');
    await row.locator(".hrow").click();
    await expect(row.locator(".hbody .msg")).toHaveCount(200);
    await row.locator('[data-act="more-history"]').click();
    await expect(row.locator(".hbody .msg")).toHaveCount(230);
    await expect(row.locator('[data-act="more-history"]')).toHaveCount(0);
  });

  test("UC-history-8: a topic without earlier sessions shows no history line", async ({ page }) => {
    await start(page);
    await page.locator('.slot[data-topic="ciel"]').click();
    await expect(page.locator("#crumb .area").first()).toHaveText("ciel");
    await expect(page.locator("#history")).toHaveCount(0);
  });
});
