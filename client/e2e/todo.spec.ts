import { expect, test } from "@playwright/test";
import { openTopic, post, start } from "./helpers";

const rows = (page: import("@playwright/test").Page) => page.locator("#swres .swopen[data-open]");

test.describe("topic list as the macro TODO list", () => {
  test("UC-todo-8: rows show the open item count, amber when something blocks you", async ({ page }) => {
    await start(page);
    await page.locator("#swBtn").dispatchEvent("click");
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
    await page.locator("#swBtn").dispatchEvent("click");
    const first = await rows(page).evaluateAll((els) => els.slice(0, 3).map((e) => e.getAttribute("data-open")));
    expect(first).toEqual(["ciel", "rabbit", "jetson"]);
  });

  test("UC-todo-8: the Needs you filter keeps only topics that wait for you", async ({ page }) => {
    await start(page);
    await page.locator("#swBtn").dispatchEvent("click");
    await page.locator("#swNeeds").click();
    await expect(page.locator("#swNeeds")).toHaveAttribute("aria-pressed", "true");
    const names = await rows(page).evaluateAll((els) => els.map((e) => e.getAttribute("data-open")));
    expect(names).toEqual(["ciel", "rabbit", "jetson"]);
    await page.locator("#swNeeds").click();
    expect(await rows(page).count()).toBeGreaterThan(3);
  });

  test("a topic archived or renamed elsewhere leaves the open topic list without a reload", async ({ page }) => {
    await start(page);
    await page.locator("#swBtn").dispatchEvent("click");
    await expect(page.locator('.swopen[data-open="jetson"]')).toHaveCount(1);
    await post(page, "/dev/topic", { id: 4, state: "archived" });
    await expect(page.locator('.swopen[data-open="jetson"]')).toHaveCount(0);
    await post(page, "/dev/topic", { id: 8, name: "music-box" });
    await expect(page.locator('.swopen[data-open="music-box"]')).toHaveCount(1);
  });

  test("UC-todo-8: a topic with no session yet is labelled not started", async ({ page }) => {
    await start(page);
    await page.locator("#swBtn").dispatchEvent("click");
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
    const painted = await page.locator("#rb .rg").evaluateAll((els) => els.map((e) => getComputedStyle(e)).map((c) => [c.backgroundColor, c.backdropFilter, c.position]));
    expect(painted).toEqual([["rgba(0, 0, 0, 0)", "none", "static"], ["rgba(0, 0, 0, 0)", "none", "static"]]);
  });

  test("UC-todo-9: an agent's own to-do stays out of Later and the counts, and shows with the topic's tasks", async ({ page, isMobile }) => {
    test.skip(isMobile, "the left column is a desktop surface");
    await start(page);
    await expect(page.locator("#laterN")).toHaveText("5");
    const later = { kind: "later", short: "U1: to test", choices: [{ id: "done", label: "Done" }], allow_other: false, blocking: false, owner: "agent" };
    const mine = (await (await post(page, "/dev/item", { topic_id: 1, item: { ...later, text: "La Poste U1: to test with a real message" } })).json()) as { id: number };
    const other = (await (await post(page, "/dev/item", { topic_id: 9, item: { ...later, text: "Rotate the agent's scratch key", thread_id: 11 } })).json()) as { id: number };
    const kept = page.locator("#tasks .tkkept");
    await expect(kept.locator("summary")).toHaveText(/^Kept by the agent \(1\)/);
    await expect(kept).not.toHaveAttribute("open", "");
    await kept.locator("summary").click();
    await expect(page.locator(`#agentTodos .ri[data-id="${mine.id}"]`)).toContainText("La Poste U1: to test with a real message");
    await page.locator("#tasksHead").click();
    await expect(page.locator("#tasksHead")).toHaveAttribute("aria-expanded", "false");
    await expect(kept).toHaveCount(0);
    await page.locator("#tasksHead").click();
    await expect(page.locator(`#agentTodos .ri[data-id="${other.id}"]`)).toHaveCount(0);
    await expect(page.locator("#laterN")).toHaveText("5");
    await page.locator("#laterChip").click();
    await expect(page.locator(`#laterList .ri[data-id="${mine.id}"]`)).toHaveCount(0);
    await page.locator("#laterChip").click();
    await expect(page.locator("#rb")).not.toContainText("scratch key");
    await page.locator("#swBtn").dispatchEvent("click");
    await expect(page.locator('.swopen[data-open="rabbit"] .swc')).toHaveText("9");
  });

  test("UC-todo-14: a to-do the agent kept says what it waits for, and when it is due", async ({ page, isMobile }) => {
    test.skip(isMobile, "the left column is a desktop surface");
    await start(page);
    const later = { kind: "later", short: "move", choices: [{ id: "done", label: "Done" }], allow_other: false, blocking: false, owner: "agent" };
    const add = async (text: string, wait: { due: boolean; text: string }) =>
      ((await (await post(page, "/dev/item", { topic_id: 1, item: { ...later, text, wait: { not_before: null, after_item: null, ...wait } } })).json()) as { id: number }).id;
    const waiting = await add("Move the backups", { due: false, text: "after #490" });
    const due = await add("Delete the old data", { due: true, text: "due" });
    await page.locator("#tasks .tkkept summary").click();
    const tag = (id: number) => page.locator(`#agentTodos .ri[data-id="${id}"] [data-wait]`);
    await expect(tag(waiting)).toHaveText("after #490");
    await expect(tag(waiting)).not.toHaveClass(/act/);
    await expect(tag(due)).toHaveText("due");
    await expect(tag(due)).toHaveClass(/act/);
  });

  test("UC-todo-11: Closed lists what closing each item did, who closed it and when, per topic and for all topics", async ({ page, isMobile }) => {
    test.skip(isMobile, "the for-later menu is a desktop surface");
    await start(page);
    await page.locator("#laterChip").click();
    await page.locator('#laterList .ri[data-id="4"] .rr').click();
    await page.locator('#laterList .ri[data-id="4"] [data-act="dismiss"]').click();
    await page.locator("#laterClosed").click();
    const rows = page.locator("#closedTopic .clr");
    await expect(rows).toHaveCount(4);
    expect(await rows.evaluateAll((els) => els.map((e) => e.getAttribute("data-id")))).toEqual(["4", "90", "91", "94"]);
    await expect(rows.nth(0).locator(".cll")).toHaveText("checked the dock's USB cable: dismissed · you");
    await expect(rows.nth(1).locator(".cll")).toHaveText("applied: set the kind of radis to area · you");
    await expect(rows.nth(2).locator(".cll")).toHaveText("done by the agent: tested with Ana's message · the agent");
    await page.locator("#closedTopic .clq").fill("agent ana");
    await expect(rows).toHaveCount(1);
    await expect(rows.nth(0)).toHaveAttribute("data-id", "91");
    await page.locator('#closedTopic [data-act="closed-back"]').click();
    await expect(page.locator("#laterList .tg2").first()).toBeVisible();
    await page.locator("#laterChip").click();

    await page.locator("#todoBtn").click();
    await page.locator("#railClosed").click();
    const all = page.locator("#closedAll .clr");
    await expect(all).toHaveCount(6);
    await expect(page.locator('#closedAll .clr[data-id="92"] .cll')).toHaveText("sent to fun · you · nier");
    await expect(page.locator('#closedAll .clr[data-id="93"] .cll')).toHaveText("replied · you · dotfiles");
    await page.locator("#closedAll .clq").fill("dotfiles");
    await expect(all).toHaveCount(1);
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

for (const scheme of ["light", "dark"] as const) {
  test.describe(`later list geometry, ${scheme}`, () => {
    test.use({ colorScheme: scheme });

    for (const width of [1600, 1920, 2560]) {
      test(`UC-todo-margin-1: the margin list never overlaps the conversation at ${width}px`, async ({ page }, info) => {
        test.skip(info.project.name !== "desktop", "the margin list is a wide desktop surface");
        await page.setViewportSize({ width, height: 900 });
        await start(page);
        const inner = page.locator("#thread .inner");
        await expect(inner).toBeVisible();
        await expect(page.locator("#v-chat")).toHaveAttribute("data-ag", "open");
        for (const wide of [false, true]) {
          const widened = await page.evaluate(() => document.documentElement.hasAttribute("data-wide-chat"));
          if (widened !== wide) await page.locator(".chatedge.left").click();
          if (wide || width < 1632) {
            await expect(page.locator("#mgR")).toBeHidden();
            await expect(page.locator("#laterChip")).toBeVisible();
          } else {
            await expect(page.locator("#mgR")).toBeVisible();
            await expect(page.locator("#laterWrap")).toBeHidden();
            const m = (await page.locator("#mgR").boundingBox())!;
            const i = (await inner.boundingBox())!;
            expect(m.x).toBeGreaterThanOrEqual(i.x + i.width + 8);
            expect(m.x + m.width).toBeLessThanOrEqual(width);
          }
        }
      });
    }

    test("UC-todo-log-1: a ran script shows four whole log lines and does not touch the next heading", async ({ page }, info) => {
      test.skip(info.project.name !== "desktop", "geometry checked on the desktop rail");
      await page.setViewportSize({ width: 1700, height: 900 });
      await start(page);
      const lines = Array.from({ length: 30 }, (_, n) => `line ${n + 1}: /home/dev/.cache/nier/topics/69/work/vertige-app/.claude/worktrees/some-long-name/file-${n + 1}.txt`);
      await post(page, "/dev/run-lines", { id: 20, lines });
      await openTopic(page, "camera");
      await page.locator("#todoBtn").click();
      const row = page.locator('#rb .ri[data-id="20"]');
      await row.locator(".rr").click();
      await row.getByRole("button", { name: "Run", exact: true }).click();
      const o = row.locator("pre.out");
      await expect(o).toContainText("line 5:");
      const r = await o.evaluate((el) => {
        const cs = getComputedStyle(el);
        const lh = parseFloat(cs.lineHeight);
        const span = el.firstElementChild!.getBoundingClientRect();
        const box = el.getBoundingClientRect();
        const pb = parseFloat(cs.paddingBottom);
        const next = el.closest(".ri")!.nextElementSibling;
        return { lines: (el.clientHeight - parseFloat(cs.paddingTop) - pb) / lh, gap: Math.abs(span.bottom - (box.bottom - pb)), bottom: box.bottom, next: next ? next.getBoundingClientRect().top : null };
      });
      expect(r.lines).toBeCloseTo(4, 1);
      expect(r.gap).toBeLessThan(1);
      if (r.next !== null) expect(r.bottom).toBeLessThanOrEqual(r.next);
    });
  });
}
