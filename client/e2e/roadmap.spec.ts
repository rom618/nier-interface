import { type Page, expect, test } from "@playwright/test";
import { isPhone, openTopic, post, sendMessage, start } from "./helpers";

const node = (page: Page, id: string) => page.locator(`#v-roadmap .roadch [data-node="${id}"]`).first();
const detail = (page: Page) => page.locator("#v-roadmap .roaddet");

async function openMap(page: Page) {
  await page.locator("#roadmapBtn").click();
  await expect(page.locator("#v-roadmap .rn").first()).toBeVisible();
}

const task = (id: string, text: string, state: string, after: string[] = []) => ({ id, item_id: 1, kind: "task", text, state, sub: null, at: null, after, topic_id: 1, thread_id: 1, event_id: null });

test.describe("road map", () => {
  test("UC-roadmap-4: the header button opens the map of the current topic, with a tab per chapter and all topics", async ({ page }) => {
    await start(page);
    await openMap(page);
    await expect(page.locator('#v-roadmap .roadcaps [aria-pressed="true"]')).toContainText("rabbit");
    await expect(page.locator("#v-roadmap .roadch")).toHaveCount(1);
    await expect(page.locator("#v-roadmap .roadct")).toContainText("3 of 8 done");
    await expect(node(page, "gate:206")).toHaveAccessibleName(/, Date, 09:00$/);
    await expect(node(page, "opt:203:2")).toHaveAccessibleName("02:00 as before or 06:00, Not chosen");
    await expect(page.locator('#v-roadmap path[data-edge="opt:203:1>task:204"]')).toHaveClass("lit");
    const drawing = (await page.locator("#v-roadmap .roadmap > svg").boundingBox())!;
    const map = (await page.locator("#v-roadmap .roadmap").boundingBox())!;
    expect(drawing.width).toBeCloseTo(map.width, 0);
    expect(drawing.height).toBeCloseTo(map.height, 0);
    await page.locator('#v-roadmap .roadcaps [data-chapter="all"]').click();
    await expect(page.locator("#v-roadmap .roadch")).toHaveCount(3);
    await expect(page.locator('#v-roadmap .roadch[data-chapter="4"] [data-node="task:206"]')).toHaveAccessibleName("Check two nights of backups, Locked \u00b7 rabbit");
    await page.locator("#roadmapBtn").click();
    await expect(page.locator("#v-chat")).toBeVisible();
  });

  test("UC-roadmap-4: the chain flows left to right on the desktop and top to bottom on the phone, with 44 px targets", async ({ page }) => {
    await start(page);
    await openMap(page);
    const a = (await node(page, "task:201").boundingBox())!;
    const b = (await node(page, "task:202").boundingBox())!;
    if (isPhone(page)) {
      expect(b.y).toBeGreaterThan(a.y + a.height);
      expect(b.x).toBeCloseTo(a.x, 0);
      for (const el of await page.locator("#v-roadmap .roadcaps button, #v-roadmap .rn, #v-roadmap .roaddet button").all()) {
        if (await el.isVisible()) expect((await el.boundingBox())!.height).toBeGreaterThanOrEqual(44);
      }
    } else {
      expect(b.x).toBeGreaterThan(a.x + a.width);
      expect(b.y).toBeCloseTo(a.y, 0);
    }
  });

  test("UC-roadmap-4: the tasks with no order are folded under the map", async ({ page }) => {
    await start(page);
    await openMap(page);
    const loose = page.locator("#v-roadmap .roadloose");
    await expect(loose.locator("summary")).toHaveText("No order given (1)");
    await expect(loose.locator(".rn")).toBeHidden();
    await loose.locator("summary").click();
    await loose.locator(".rn").click();
    await expect(detail(page)).toContainText("Prune the old snapshots");
  });

  test("UC-roadmap-4: a topic with nothing planned says so", async ({ page }) => {
    await start(page);
    await post(page, "/dev/roadmap", { chapters: [] });
    await page.locator("#roadmapBtn").click();
    await expect(page.locator("#v-roadmap .roadempty")).toHaveText("Nothing is planned yet: the tasks of your topics show here with their order.");
  });

  test("UC-roadmap-4: the map follows the items and keeps the last drawing while it loads", async ({ page }) => {
    await start(page);
    await openMap(page);
    let held: (() => void) | null = null;
    await page.route("**/api/roadmap*", async (route) => {
      await new Promise<void>((resolve) => (held = resolve));
      await route.continue();
    });
    await post(page, "/dev/roadmap", { chapters: [{ topic_id: 1, name: "rabbit", done: 0, total: 1, nodes: [task("task:900", "A new task", "ready")], loose: [] }] });
    await expect.poll(() => held !== null).toBe(true);
    await expect(node(page, "task:201")).toBeVisible();
    held!();
    await expect(node(page, "task:900")).toBeVisible();
    await expect(node(page, "task:201")).toHaveCount(0);
  });

  test("UC-roadmap-5: a click shows what a step comes after and unlocks, and opens its conversation", async ({ page }) => {
    await start(page);
    await openTopic(page, "camera");
    await page.locator("#roadmapBtn").click();
    await page.locator('#v-roadmap .roadcaps [data-chapter="1"]').click();
    await expect(node(page, "q:12")).toHaveAttribute("aria-pressed", "true");
    await node(page, "task:204").click();
    await expect(node(page, "task:204")).toHaveAttribute("aria-pressed", "true");
    await expect(detail(page)).toContainText("Running now");
    await expect(detail(page).locator('[data-rel="Comes after"]')).toContainText("04:30, after updates");
    await detail(page).locator('[data-rel="Unlocks"] button').click();
    await expect(node(page, "q:12")).toHaveAttribute("aria-pressed", "true");
    await node(page, "task:201").click();
    await expect(detail(page).locator('[data-rel="Comes after"]')).toContainText("Nothing");
    await detail(page).locator('[data-act="road-open"]').click();
    await expect(page.locator("#v-chat")).toBeVisible();
    await expect(page.locator("#crumb")).toContainText("rabbit");
    await expect(page.locator("#thread")).toContainText("The backup timer failed again last night");
  });

  test("UC-roadmap-5: a date gate says when it opens and has no conversation to open", async ({ page }) => {
    await start(page);
    await openMap(page);
    await node(page, "gate:206").click();
    await expect(detail(page)).toContainText("Opens at 09:00");
    await expect(detail(page).locator('[data-act="road-open"]')).toHaveCount(0);
  });

  test("UC-roadmap-5: /roadmap opens the view from the message box", async ({ page }) => {
    await start(page);
    await openTopic(page, "camera");
    await sendMessage(page, "/roadmap");
    await expect(page.locator("#v-roadmap")).toBeVisible();
  });

  test("UC-roadmap-9: a read-only device reads the map and writes nothing", async ({ page }) => {
    const writes: string[] = [];
    page.on("request", (r) => {
      if (r.url().includes("/api/") && !["GET", "HEAD"].includes(r.method())) writes.push(r.url());
    });
    await start(page, { me: { read_only: true } });
    await openMap(page);
    await node(page, "task:201").click();
    await detail(page).locator('[data-act="road-open"]').click();
    await expect(page.locator("#v-chat")).toBeVisible();
    expect(writes).toEqual([]);
  });
});

const mine = { kind: "later", short: "t", choices: [{ id: "done", label: "Done" }], allow_other: false, blocking: false, owner: "agent", task_state: "todo" };

async function addTask(page: Page, text: string, more: Record<string, unknown> = {}) {
  const res = await post(page, "/dev/item", { topic_id: 1, item: { ...mine, text, ...more } });
  return ((await res.json()) as { id: number }).id;
}

async function openColumn(page: Page) {
  if (isPhone(page)) await page.locator("#tasksChip").click();
}

test.describe("road map tasks column", () => {
  test("UC-roadmap-8: the list shows only what this conversation can move now, in short rows, and counts the rest for the road map", async ({ page }) => {
    await start(page);
    const long = "Move the timer to 04:30 and check that the two backups never overlap with the nightly clean-up of the old copies on the same disk";
    const run = await addTask(page, long, { thread_id: 1, task_state: "run", progress: 2, task_note: "Timer written, not installed" });
    const locked = await addTask(page, "Check two nights", { thread_id: 1, wait: { due: false, text: "after #12", not_before: null, after_item: null } });
    await addTask(page, "Add the deploy user to sudoers", { thread_id: 2 });
    await addTask(page, "An old parked idea", { thread_id: 1, task_state: null });
    await openColumn(page);
    await expect(page.locator("#tasksHead .tkc")).toHaveText("1");
    const row = page.locator(`#tasklist .ri[data-id="${run}"]`);
    await expect(row.locator(".tkp i.on")).toHaveCount(2);
    await expect(row.locator(".age")).toBeHidden();
    expect((await row.boundingBox())!.height).toBeLessThan(54);
    await expect(page.locator(`#tasklist .ri[data-id="${locked}"]`)).toHaveCount(0);
    await expect(page.locator("#tasks")).not.toContainText("Kept by the agent");
    await row.locator(".rtx").click();
    await expect(row.locator(".tknote")).toHaveText("Timer written, not installed");
    const more = page.locator('#tasks [data-act="roadmap-more"]');
    await expect(more).toHaveText("3 more on the road map");
    await more.click();
    await expect(page.locator("#v-roadmap .rn").first()).toBeVisible();
  });

  test("UC-roadmap-8: a task keeps its actions in the list", async ({ page }) => {
    await start(page);
    const id = await addTask(page, "Delete the old backup file", { thread_id: 1 });
    await openColumn(page);
    const row = page.locator(`#tasks .ri[data-id="${id}"]`);
    await row.locator(".rtx").click();
    await expect(row.locator('[data-act="pick"]')).toHaveText("Done");
    await row.locator('[data-act="dismiss"]').click();
    await expect(page.locator(`#tasks .ri[data-id="${id}"]`)).toHaveCount(0);
  });

  test("UC-roadmap-8: an open task can be dismissed from the map", async ({ page }) => {
    await start(page);
    await openMap(page);
    const sent = page.waitForRequest((r) => r.url().endsWith("/dismiss") && r.method() === "POST");
    await node(page, "task:206").click();
    await detail(page).locator('[data-act="road-dismiss"]').click();
    await sent;
  });

  test("UC-roadmap-8: the Road map link of the tasks opens the view", async ({ page }) => {
    await start(page);
    await addTask(page, "Move the timer to 04:30", { thread_id: 1 });
    await openColumn(page);
    await page.locator('#tasks [data-act="roadmap"]').click();
    await expect(page.locator("#v-roadmap .rn").first()).toBeVisible();
  });
});
