import { expect, test } from "@playwright/test";
import { start } from "./helpers";

test.describe("agent writes", () => {
  test("UC-agent-9: Stats lists what agents changed, with key, route and summary", async ({ page }) => {
    await start(page);
    await page.locator("#statsBtn").click();
    const box = page.locator("#agentWrites");
    await expect(box.locator("h3")).toHaveText("Agent writes");
    await expect(box.locator(".agw")).toHaveCount(3);
    const first = box.locator('.agw[data-write="1"]');
    await expect(first).toContainText("auto-sort");
    await expect(first).toContainText("POST /api/agent/topics/14/rename");
    await expect(first).toContainText("renamed ciel-jobs-old to ciel-jobs");
    await expect(box.locator('.agw[data-write="3"] .tag.bad')).toHaveText("403");
  });

  test("UC-agent-9: Undo shows the plan first, then reverts the write", async ({ page }) => {
    await start(page);
    await page.locator("#statsBtn").click();
    const box = page.locator("#agentWrites");
    await expect(box.locator('.agw[data-write="2"] [data-act="undo"]')).toHaveCount(0);
    await expect(box.locator('.agw[data-write="3"] [data-act="undo"]')).toHaveCount(0);
    const row = box.locator('.agw[data-write="1"]');
    await row.locator('[data-act="undo"]').click();
    await expect(row.locator(".uplan")).toContainText("undo: renamed ciel-jobs-old to ciel-jobs");
    let topics = (await (await page.request.get("/api/topics")).json()) as { id: number; name: string }[];
    expect(topics.find((t) => t.id === 14)!.name).toBe("ciel-jobs");
    await row.locator('[data-act="undo-confirm"]').click();
    await expect(row.locator('[data-act="undo"]')).toHaveCount(0);
    await expect(row.locator(".uplan")).toHaveCount(0);
    topics = (await (await page.request.get("/api/topics")).json()) as { id: number; name: string }[];
    expect(topics.find((t) => t.id === 14)!.name).toBe("ciel-jobs-old");
  });
});
