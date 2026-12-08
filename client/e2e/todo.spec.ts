import { expect, test } from "@playwright/test";
import { post, start } from "./helpers";

const rows = (page: import("@playwright/test").Page) => page.locator("#swres .swopen[data-open]");

test.describe("topic list as the macro TODO list", () => {
  test("UC-todo-8: rows show the open item count, amber when something blocks you", async ({ page }) => {
    await start(page);
    await page.locator("#swBtn").click();
    const rabbit = page.locator('.swopen[data-open="rabbit"] .swc');
    await expect(rabbit).toHaveText("9");
    await expect(rabbit).toHaveClass(/amb/);
    const camera = page.locator('.swopen[data-open="camera"] .swc');
    await expect(camera).toHaveText("1");
    await expect(camera).not.toHaveClass(/amb/);
    await expect(page.locator('.swopen[data-open="music"] .swc')).toHaveText("1");
    await expect(page.locator('.swopen[data-open="kiosk"] .swc')).toHaveCount(0);
  });

  test("UC-todo-8: needs you comes first, then last activity", async ({ page }) => {
    await start(page);
    await page.locator("#swBtn").click();
    const first = await rows(page).evaluateAll((els) => els.slice(0, 3).map((e) => e.getAttribute("data-open")));
    expect(first).toEqual(["ciel", "rabbit", "jetson"]);
  });

  test("UC-todo-8: the Needs you filter keeps only topics that wait for you", async ({ page }) => {
    await start(page);
    await page.locator("#swBtn").click();
    await page.locator("#swNeeds").click();
    await expect(page.locator("#swNeeds")).toHaveAttribute("aria-pressed", "true");
    const names = await rows(page).evaluateAll((els) => els.map((e) => e.getAttribute("data-open")));
    expect(names).toEqual(["ciel", "rabbit", "jetson"]);
    await page.locator("#swNeeds").click();
    expect(await rows(page).count()).toBeGreaterThan(3);
  });

  test("a topic archived or renamed elsewhere leaves the open topic list without a reload", async ({ page }) => {
    await start(page);
    await page.locator("#swBtn").click();
    await expect(page.locator('.swopen[data-open="jetson"]')).toHaveCount(1);
    await post(page, "/dev/topic", { id: 4, state: "archived" });
    await expect(page.locator('.swopen[data-open="jetson"]')).toHaveCount(0);
    await post(page, "/dev/topic", { id: 8, name: "music-box" });
    await expect(page.locator('.swopen[data-open="music-box"]')).toHaveCount(1);
  });

  test("UC-todo-8: a topic with no session yet is labelled not started", async ({ page }) => {
    await start(page);
    await page.locator("#swBtn").click();
    await expect(page.locator('.swopen[data-open="apartment"]')).toContainText("not started");
    await expect(page.locator('.swopen[data-open="rabbit"]')).not.toContainText("not started");
  });

  test("UC-todo-8: the per-topic list groups Later and Checks, shows the source page, and dismisses", async ({ page }) => {
    await start(page);
    await page.locator("#laterChip").click();
    const pop = page.locator(".laterpop");
    await expect(pop.locator('[data-group="Later"]')).toBeVisible();
    await expect(pop.locator('[data-group="Checks"]')).toContainText("Open the Backups page on the phone");
    const li = pop.locator('.ri[data-id="4"]');
    await li.locator(".rr").click();
    await expect(li.locator(".from")).toHaveText("from rabbit");
    await li.locator('[data-act="dismiss"]').click();
    await expect(pop.locator('.ri[data-id="4"]')).toHaveCount(0);
  });

  test("a script with no name or what shows its text, and still offers its command and Run as root", async ({ page }) => {
    await start(page);
    const res = await post(page, "/dev/item", {
      topic_id: 1,
      item: { kind: "script", text: "Give 32 folders back to dev", short: "give back", name: null, what: null, cmd: "/home/rom/pending/give-back.sh", sudo: true, blocking: false, choices: [] },
    });
    const { id } = (await res.json()) as { id: number };
    await page.locator("#laterChip").click();
    const row = page.locator(`#laterList .ri[data-id="${id}"]`);
    await expect(row.locator(".rtx")).toHaveText("Give 32 folders back to dev");
    await row.locator(".rr").click();
    await expect(row.locator('[data-act="run"]')).toHaveText("Run, asks your password");
    await row.getByText("view script").click();
    await expect(row.locator(".fst")).toContainText("/home/rom/pending/give-back.sh");
  });

  test("UC-todo-8: the later list has one heading per group, named Later like the rail", async ({ page }) => {
    await start(page);
    await expect(page.locator("#laterChip")).toHaveText(/^later \d+$/);
    expect(await page.locator("#mgR .mgh").allTextContents()).toEqual(["Later", "Checks"]);
    expect(await page.locator("#rb .rg").allTextContents()).toEqual(["Blocked on you", "Later"]);
  });

  test("UC-split-2: a proposal card shows what Accept will do, and Accept says what was created with Open", async ({ page, isMobile }) => {
    test.skip(isMobile, "the for-later menu is a desktop surface");
    await start(page);
    await page.locator("#laterChip").click();
    const row = page.locator('#laterList .ri[data-id="14"]');
    await row.locator(".rr").click();
    await expect(row.locator('[data-preview="14"]')).toContainText('creates the thread "iPhone backup" in rabbit');
    await row.locator('[data-act="pick"]', { hasText: "Accept" }).click();
    await expect(page.locator("#toastT")).toHaveText("Created iPhone backup");
    await expect(page.locator("#toastGo")).toHaveText("Open");
    await page.locator("#toastGo").click();
    await expect(page.locator("#crumb")).toContainText("iPhone backup");
  });
});
