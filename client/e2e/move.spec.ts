import { expect, test } from "@playwright/test";
import { start } from "./helpers";

test.describe("move a thread", () => {
  test("UC-move-1: Move to topic shows a dry run, Apply moves the thread and Undo is in the Applied list", async ({ page, isMobile }) => {
    test.skip(isMobile, "the thread menu is a desktop surface");
    await start(page);
    await expect(page.locator("#crumb .area").first()).toHaveText("rabbit");
    await page.locator("#more").click();
    await page.locator("#moveThread").click();
    await expect(page.locator("#swPick")).toBeVisible();
    await expect(page.locator('.swopen[data-open="rabbit"]')).toHaveCount(0);
    await page.locator('.swopen[data-open="camera"]').click();
    const sheet = page.locator("#mvc");
    await expect(sheet).toContainText("from rabbit to camera");
    const before = (await (await page.request.get("/api/topics")).json()) as { name: string; threads: { id: number }[] }[];
    expect(before.find((t) => t.name === "camera")!.threads).toHaveLength(1);
    await page.locator("#mvApply").click();
    await expect(page.locator("#toastT")).toHaveText("Moved to camera");
    await expect(page.locator("#crumb .area").first()).toHaveText("camera");
    const after = (await (await page.request.get("/api/topics")).json()) as { name: string; threads: { id: number }[] }[];
    expect(after.find((t) => t.name === "camera")!.threads).toHaveLength(2);
    await page.locator("#toastGo").click();
    await expect(page.locator("#appliedList")).toContainText("from rabbit to camera");
  });

  test("UC-move-1: a thread that is the only one of its topic cannot be moved and says why", async ({ page, isMobile }) => {
    test.skip(isMobile, "the thread menu is a desktop surface");
    await start(page);
    await page.locator('.slot[data-topic="camera"]').click();
    await expect(page.locator("#crumb .area").first()).toHaveText("camera");
    await page.locator("#more").click();
    await page.locator("#moveThread").click();
    await page.locator('.swopen[data-open="music"]').click();
    await expect(page.locator("#toastT")).toContainText("move the topic instead");
  });

  test("UC-rename-thread-1: Rename thread renames the open thread, keeps the topic name and offers Undo", async ({ page, isMobile }) => {
    test.skip(isMobile, "the thread menu is a desktop surface");
    await start(page);
    await page.locator('.slot[data-topic="camera"]').click();
    await expect(page.locator("#crumb .area").first()).toHaveText("camera");
    await page.locator("#more").click();
    await page.locator("#renameThread").click();
    const input = page.locator("#rntTitle");
    await expect(input).toHaveValue("manga volume import");
    await input.fill("lens tests");
    await input.press("Enter");
    await expect(page.locator("#toastT")).toHaveText("Thread renamed to lens tests");
    await expect(page.locator("#crumb .tpick")).toHaveText("lens tests");
    await expect(page.locator("#crumb .area").first()).toHaveText("camera");
    await page.locator("#toastGo").click();
    await expect(page.locator("#appliedList")).toContainText("thread manga volume import renamed to lens tests");
  });

  test("UC-rename-thread-2: a thread title taken in the topic is refused in the sheet", async ({ page, isMobile }) => {
    test.skip(isMobile, "the thread menu is a desktop surface");
    await start(page);
    const topics = (await (await page.request.get("/api/topics")).json()) as { name: string; threads: { title: string }[] }[];
    const rabbit = topics.find((t) => t.name === "rabbit")!;
    expect(rabbit.threads.length).toBeGreaterThan(1);
    await page.locator("#more").click();
    await page.locator("#renameThread").click();
    const own = await page.locator("#rntTitle").inputValue();
    const other = rabbit.threads.map((t) => t.title).find((t) => t !== own)!;
    await page.locator("#rntTitle").fill(other);
    await page.locator("#rntSave").click();
    await expect(page.locator("#rnt .note.bad")).toContainText("already has a thread");
    await expect(page.locator("#rnt")).toBeVisible();
  });
});
