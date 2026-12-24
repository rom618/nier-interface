import { expect, test } from "@playwright/test";
import { post, start } from "./helpers";

const ago = (min: number) => Date.now() - min * 60000;

async function twoInNier(page: import("@playwright/test").Page) {
  await post(page, "/dev/item", { topic_id: 5, item: { thread_id: 7, kind: "permission", text: "Allow the hook test", short: "hook test", created: ago(60) } });
  await post(page, "/dev/item", { topic_id: 5, item: { thread_id: 6, kind: "check", text: "Does test 4 pass on the laptop?", short: "test 4 passes", created: ago(5) } });
}

test.describe("what waits on you opens its conversation", () => {
  test("a slot that needs you opens the thread it waits in, with its form, then the next one", async ({ page }) => {
    await start(page);
    await twoInNier(page);
    const slot = page.locator('.slot[data-topic="nier"]');
    await expect(slot.locator(".dot")).toBeVisible();
    await slot.click();
    await expect(page.locator("#crumb")).toContainText("permission hook waits for an answer");
    await expect(page.locator("#prompt .ptab.on")).toHaveText("Permission");
    await expect(page.locator("#prompt")).toBeInViewport();
    await slot.click();
    await expect(page.locator("#crumb")).toContainText("stage 0 engine spike");
    await expect(page.locator("#prompt .ptab.on")).toHaveText("Check");
    await slot.click();
    await expect(page.locator("#crumb")).toContainText("permission hook waits for an answer");
  });

  test("a topic that needs you, picked in topic search, opens the thread it waits in", async ({ page }) => {
    await start(page);
    await twoInNier(page);
    await page.keyboard.press("Control+k");
    await page.locator('.swopen[data-open="nier"]').click();
    await expect(page.locator("#crumb")).toContainText("permission hook waits for an answer");
    await expect(page.locator("#prompt .ptab.on")).toHaveText("Permission");
  });

  test("a blocked row in Other topics opens its thread with that form; its chevron still answers in place", async ({ page, isMobile }) => {
    await start(page);
    await page.locator('.slot[data-topic="nier"]').click();
    await expect(page.locator("#crumb .area").first()).toHaveText("nier");
    await page.locator(isMobile ? "#needChip" : "#todoBtn").click();
    const row = page.locator('#rb .ri[data-id="1"]');
    await row.locator(".chevb").click();
    await expect(row).toHaveClass(/open/);
    await row.locator(".rtx").click();
    await expect(page.locator("#crumb")).toContainText("backup timer fails at night");
    await expect(page.locator("#prompt .ptab.on")).toHaveText("Script");
    if (isMobile) await expect(page.locator("#rail")).not.toBeInViewport();
  });

  test("a topic heading under Blocked on you opens the thread it waits in", async ({ page, isMobile }) => {
    await start(page);
    await twoInNier(page);
    await page.locator(isMobile ? "#needChip" : "#todoBtn").click();
    await page.locator('#rb .th[data-topic="nier"]').first().click();
    await expect(page.locator("#crumb")).toContainText("permission hook waits for an answer");
    await expect(page.locator("#prompt .ptab.on")).toHaveText("Permission");
  });

  test("the amber count on Other topics opens the oldest waiting conversation, then the next", async ({ page, isMobile }) => {
    test.skip(isMobile, "the Other topics chip is not shown on a phone");
    await start(page);
    await page.locator("#todoB").click();
    await expect(page.locator("#crumb .area").first()).toHaveText("jetson");
    await expect(page.locator("#crumb")).toContainText("NVMe mount needs a sudo script");
    await page.locator("#todoB").click();
    await expect(page.locator("#crumb .area").first()).toHaveText("ciel");
    await expect(page.locator("#prompt .ptab.on")).toHaveText("Permission");
  });
});

const LONG = `/home/someone/.local/share/nier/topics/91/pending/${"very-long-path-segment-".repeat(12)}check.sh: line 3: not found`;

async function failedScript(page: import("@playwright/test").Page, isMobile: boolean) {
  await start(page);
  const made = await post(page, "/dev/item", { topic_id: 5, item: { thread_id: 7, kind: "script", text: "", name: "clean-up.sh", what: "turns the old backup off", short: "clean-up.sh", sudo: false, choices: [] } });
  const id = ((await made.json()) as { id: number }).id;
  await post(page, "/dev/run-lines", { id, lines: ["checking", LONG, "stopped"], exit: 1 });
  await page.locator(isMobile ? "#needChip" : "#todoBtn").click();
  const row = page.locator(`#rb .ri[data-id="${id}"]`);
  await row.locator(".chevb").click();
  await row.locator('[data-act="run"]').click();
  await expect(row.locator(".tag")).toHaveText("failed (exit 1)");
  return { id, row };
}

test.describe("a script that failed", () => {
  test("UC-script-1: it runs again from its red row, which then shows the live log", async ({ page, isMobile }) => {
    const { id, row } = await failedScript(page, isMobile);
    await post(page, "/dev/run-lines", { id, lines: ["checking", "done"] });
    await expect(row).toContainText("clean-up.sh turns the old backup off");
    await row.getByRole("button", { name: "Run again" }).click();
    await expect(row.locator(".out")).toContainText("checking");
    await expect(row).toContainText("ran clean-up.sh");
  });

  test("UC-script-1: it runs again from the conversation, and from the Closed list", async ({ page, isMobile }) => {
    const { id, row } = await failedScript(page, isMobile);
    await row.getByRole("button", { name: "Open conversation" }).click();
    await expect(page.locator("#crumb .area").first()).toHaveText("nier");
    const block = page.locator(`#thread .fl[data-fid="${id}"]`).last();
    await expect(block.getByRole("button", { name: "Run again" })).toBeVisible();
    await expect(page.locator(`#thread [data-act="runagain"]`)).toHaveCount(1);
    await block.getByRole("button", { name: "Run again" }).click();
    await expect(page.locator(`#thread .fl[data-fid="${id}"]`).last()).toContainText("run again; exit 1");
    await expect(page.locator(`#thread [data-act="runagain"]`)).toHaveCount(1);
    await page.locator('.slot[data-topic="rabbit"]').click();
    if (isMobile) await page.locator("#needChip").click();
    await page.locator("#railClosed").click();
    const closed = page.locator(`#closedAll .ri[data-id="${id}"]`);
    await post(page, "/dev/run-lines", { id, lines: ["checking", "done"] });
    await closed.getByRole("button", { name: "Run again" }).click();
    await expect(closed.getByRole("button", { name: "Run again" })).toHaveCount(0);
    await expect(closed.locator(".okc")).toBeVisible();
  });

  test("UC-script-5: the red row goes once a later script of its conversation has run", async ({ page, isMobile }) => {
    const { id, row } = await failedScript(page, isMobile);
    const other = await post(page, "/dev/item", { topic_id: 9, item: { thread_id: 11, kind: "script", text: "", name: "other.sh", what: "another job", short: "other.sh", sudo: false, choices: [] } });
    const next = await post(page, "/dev/item", { topic_id: 5, item: { thread_id: 7, kind: "script", text: "", name: "clean-up-2.sh", what: "the corrected one", short: "clean-up-2.sh", sudo: false, choices: [] } });
    for (const [made, gone] of [[other, false], [next, true]] as const) {
      const nextId = ((await made.json()) as { id: number }).id;
      await post(page, "/dev/run-lines", { id: nextId, lines: ["done"] });
      const nextRow = page.locator(`#rb .ri[data-id="${nextId}"]`);
      await nextRow.locator(".chevb").click();
      await nextRow.locator('[data-act="run"]').click();
      await expect(nextRow.locator(".okc")).toBeVisible();
      await expect(page.locator(`#rb .ri[data-id="${id}"]`)).toHaveCount(gone ? 0 : 1);
    }
    await expect(row).toHaveCount(0);
  });

  test("UC-script-5: it also goes when the later script runs inside its conversation", async ({ page, isMobile }) => {
    const { row } = await failedScript(page, isMobile);
    await row.getByRole("button", { name: "Open conversation" }).click();
    await expect(page.locator("#crumb .area").first()).toHaveText("nier");
    const next = await post(page, "/dev/item", { topic_id: 5, item: { thread_id: 7, kind: "script", text: "", name: "clean-up-2.sh", what: "the corrected one", short: "clean-up-2.sh", sudo: false, choices: [] } });
    const id = ((await next.json()) as { id: number }).id;
    await post(page, "/dev/run-lines", { id, lines: ["done"] });
    await page.evaluate((i) => fetch(`/api/items/${i}/run`, { method: "POST" }), id);
    await expect(page.locator(`#thread .fl[data-fid="${id}"]`).last()).toContainText("ran clean-up-2.sh");
    await page.locator('.slot[data-topic="rabbit"]').click();
    if (isMobile) await page.locator("#needChip").click();
    await expect(row).toHaveCount(0);
  });

  test("UC-script-3: the red row wraps a long log line, and Remove takes it off the screen", async ({ page, isMobile }) => {
    const { row } = await failedScript(page, isMobile);
    const log = row.locator(".out.bad");
    await expect(log).toContainText("very-long-path-segment-");
    expect(await log.evaluate((el) => el.scrollWidth <= el.clientWidth)).toBe(true);
    await row.getByRole("button", { name: "Remove" }).click();
    await expect(row).toHaveCount(0);
  });
});

const jobs = [{ question: "Which jobs are finished?", header: "Jobs", options: [{ label: "keepers" }, { label: "vesscam" }] }];

async function formInNier(page: import("@playwright/test").Page) {
  const made = await post(page, "/dev/item", { topic_id: 5, item: { thread_id: 7, kind: "question", text: "Which of these jobs are finished?", short: "finished jobs", choices: [], allow_other: true, questions: jobs, created: ago(60) } });
  return ((await made.json()) as { id: number }).id;
}

async function openRail(page: import("@playwright/test").Page, isMobile: boolean) {
  await page.locator(isMobile ? "#needChip" : "#todoBtn").click();
}

test.describe("going through what waits", () => {
  test("UC-attention-6: the walk shows each conversation with its form and says where I am", async ({ page, isMobile }) => {
    await start(page);
    await formInNier(page);
    await openRail(page, isMobile);
    await page.getByRole("button", { name: "Go through them (3)" }).click();
    if (isMobile) await expect(page.locator("#rail")).not.toBeInViewport();
    const bar = page.locator("#walk");
    await expect(page.locator("#crumb .area").first()).toHaveText("nier");
    await expect(bar).toContainText("Waiting on you: 1 of 3");
    await expect(bar.getByRole("button", { name: "Previous" })).toHaveCount(0);
    await expect(page.locator("#prompt")).toContainText("Which jobs are finished?");
    await page.locator("#prompt .opt", { hasText: "vesscam" }).click();
    const send = page.locator('#prompt [data-pr="send"]');
    if (await send.isVisible()) await send.click();
    await expect(bar).toContainText("Answered");
    await expect(page.locator("#crumb .area").first()).toHaveText("nier");
    const next = bar.getByRole("button", { name: "Next: jetson" });
    await expect(next).toHaveClass(/primary/);
    await next.click();
    await expect(page.locator("#crumb .area").first()).toHaveText("jetson");
    await expect(bar).toContainText("Waiting on you: 2 of 3");
    await expect(page.locator("#prompt .ptab.on")).toHaveText("Script");
    await bar.getByRole("button", { name: "Previous" }).click();
    await expect(page.locator("#crumb .area").first()).toHaveText("nier");
    await expect(bar).toContainText("Answered");
    await bar.getByRole("button", { name: "Back to rabbit" }).click();
    await expect(page.locator("#crumb .area").first()).toHaveText("rabbit");
    await expect(bar).toHaveCount(0);
  });

  test("UC-attention-6: a single waiting conversation has neither Previous nor Next", async ({ page, isMobile }) => {
    await start(page);
    await post(page, "/api/items/19/answer", { choice: "deny" });
    await post(page, "/api/items/6/dismiss", {});
    await openRail(page, isMobile);
    await page.getByRole("button", { name: "Go through them (1)" }).click();
    const bar = page.locator("#walk");
    await expect(bar).toContainText("Waiting on you: 1 of 1");
    await expect(bar.getByRole("button")).toHaveText(["Back to rabbit"]);
    await page.locator('#prompt [data-act="dismiss"]').click();
    await expect(bar).toContainText("Answered");
    await expect(bar.getByRole("button", { name: "Back to rabbit" })).toHaveClass(/primary/);
  });

  test("UC-attention-6: opening another conversation ends the walk", async ({ page, isMobile }) => {
    await start(page);
    await openRail(page, isMobile);
    await page.getByRole("button", { name: "Go through them (2)" }).click();
    await expect(page.locator("#walk")).toBeVisible();
    await page.locator('.slot[data-topic="camera"]').click();
    await expect(page.locator("#crumb .area").first()).toHaveText("camera");
    await expect(page.locator("#walk")).toHaveCount(0);
  });

  test("UC-attention-6: t goes to the next one when no field has the keys", async ({ page, isMobile }) => {
    test.skip(isMobile, "a phone has no keys");
    await start(page);
    await openRail(page, isMobile);
    await page.getByRole("button", { name: "Go through them (2)" }).click();
    await expect(page.locator("#crumb .area").first()).toHaveText("jetson");
    await page.locator("#walk .walkc").click();
    await page.keyboard.press("t");
    await expect(page.locator("#crumb .area").first()).toHaveText("ciel");
  });

  test("UC-attention-7: a question without choices has no chevron and opens its conversation", async ({ page, isMobile }) => {
    await start(page);
    const id = await formInNier(page);
    await openRail(page, isMobile);
    const row = page.locator(`#rb .ri[data-id="${id}"]`);
    await expect(row.locator(".chevb, .chev")).toHaveCount(0);
    await row.getByRole("button", { name: "Open" }).click();
    await expect(page.locator("#crumb .area").first()).toHaveText("nier");
    await expect(page.locator("#prompt")).toContainText("Which jobs are finished?");
    if (isMobile) await expect(page.locator("#rail")).not.toBeInViewport();
  });
});
