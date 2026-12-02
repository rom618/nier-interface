import { expect, test } from "@playwright/test";
import { openTopic, post, sendMessage, start } from "./helpers";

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

test.describe("background list and side questions", () => {
  test("UC-bg-3: /tasks opens the column and lists the background shell as running", async ({ page }) => {
    await start(page);
    await openTopic(page, "nier");
    await post(page, "/dev/start-turn", {});
    await post(page, "/dev/shell", { command: "sleep 600" });
    await sendMessage(page, "/tasks");
    const row = page.locator("#agcol .agr.shell", { hasText: "sleep 600" });
    await expect(row).toBeVisible();
    await expect(row).toContainText("running");
  });

  test("UC-btw-2: /btw shows the overlay with a spinner, then the answer, and Space closes it", async ({ page }) => {
    await start(page);
    await openTopic(page, "nier");
    await post(page, "/dev/btw", { ms: 800 });
    await sendMessage(page, "/btw what is the cat called");
    await expect(page.locator("#side #btwSpin")).toBeVisible();
    await expect(page.locator("#side #btwAnswer")).toContainText("Miso");
    const before = await page.locator(".msg").count();
    await page.keyboard.press("Space");
    await expect(page.locator("#side")).toHaveCount(0);
    expect(await page.locator(".msg").count()).toBe(before);
  });

  test("UC-btw-2: a failing side question shows the reason, Esc closes", async ({ page }) => {
    await start(page);
    await openTopic(page, "nier");
    await sendMessage(page, "/btw fail");
    await expect(page.locator("#side #btwError")).toContainText("no session yet");
    await page.keyboard.press("Escape");
    await expect(page.locator("#side")).toHaveCount(0);
  });
});
