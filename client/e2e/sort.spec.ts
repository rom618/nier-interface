import { type Page, expect, test } from "@playwright/test";
import { openTopic, post, start } from "./helpers";

test.describe("sort, engine and usage", () => {
  test("Sort lists proposals by action with the reason; accept, edit, refuse, accept all", async ({ page }) => {
    await start(page);
    await page.locator("#swBtn").dispatchEvent("click");
    await page.locator("#swSort").click();
    await expect(page.locator("#v-sort h2")).toHaveText("Sort");
    await expect(page.locator('[data-group="area"]')).toContainText("Recurring machine, many sessions over weeks");
    await expect(page.locator('[data-group="merge_into"] .tag')).toHaveText("ciel");
    await page.locator('[data-group="archive"] [data-act="accept"]').click();
    await expect(page.locator('[data-group="archive"]')).toHaveCount(0);
    await page.locator('[data-group="rename"]').getByRole("button", { name: "Edit" }).click();
    await page.getByLabel("Target").fill("audit-october-2026");
    await page.locator('[data-group="rename"] [data-act="accept"]').click();
    await expect(page.locator('[data-group="rename"]')).toHaveCount(0);
    await page.locator('[data-group="merge_into"] [data-act="refuse"]').click();
    await expect(page.locator('[data-group="merge_into"]')).toHaveCount(0);
    await page.locator('[data-group="area"] [data-act="accept-all"]').click();
    await expect(page.locator('[data-group="area"]')).toHaveCount(0);
    await expect(page.locator('[data-group="sessions"]')).toBeVisible();
    await page.locator("#sortBack").click();
    await expect(page.locator("#v-chat")).toBeVisible();
  });

  test("Sort is also reachable from the shortcuts", async ({ page }) => {
    await start(page);
    await page.locator("#gear").click();
    await page.locator("#helpBtn").click();
    await page.locator("#helpSort").click();
    await expect(page.locator("#v-sort")).toBeVisible();
  });

  test("a pi topic says it has no permission prompts; the engine picker switches it", async ({ page }) => {
    await start(page);
    await openTopic(page, "kiosk");
    await expect(page.locator("#engineNote")).toBeVisible();
    await expect(page.locator(".chead .tag.eng")).toHaveText("pi");
    await expect(page.locator(".chead .tag.eng")).toHaveAttribute("title", /^pi/);
    await expect(page.locator("#engineNote")).toHaveText("pi \u00b7 Auto, no permission check");
    await page.locator("#more").click();
    await expect(page.locator('button[data-engine="pi"]')).toHaveAttribute("aria-checked", "true");
    await page.locator('button[data-engine="claude-code"]').click();
    await expect(page.locator("#engineNote")).toBeHidden();
    await expect(page.locator(".chead .tag.eng")).toHaveCount(0);
    await expect(page.locator('.marker[data-kind="engine"]').last()).toContainText("Engine changed: pi \u2192 Claude Code");
    await expect(page.locator('[data-act="resume-full"]')).toHaveCount(0);
    const topics = await (await page.request.get("/api/topics")).json();
    expect(topics.find((t: { name: string }) => t.name === "kiosk").threads[0].engine).toBe("claude-code");
  });

  test("the engine menu lists the four engines with the Auto warning and choosing Codex shows its badge and note", async ({ page }) => {
    await start(page);
    await openTopic(page, "camera");
    await expect(page.locator(".chead .tag.eng")).toHaveCount(0);
    await page.locator("#more").click();
    await expect(page.locator("button[role=menuitemradio][data-engine]")).toHaveText(["Claude Code", "piAuto", "CodexAuto", "AntigravityAuto"]);
    await expect(page.locator('button[data-engine="codex"]')).toHaveAttribute("title", /Switching writes a summary, stops this agent and resumes on Codex\. Codex runs in Auto/);
    await expect(page.locator('button[data-engine="claude-code"]')).not.toHaveAttribute("title", /Auto/);
    await page.locator('button[data-engine="codex"]').click();
    await expect(page.locator(".chead .tag.eng")).toHaveText("Codex");
    await expect(page.locator("#engineNote")).toHaveText("Codex \u00b7 Auto, no permission check");
    await expect(page.locator("#engineNote")).toHaveAttribute("title", /Codex runs in Auto/);
    await expect(page.locator('.marker[data-kind="engine"]').last()).toContainText("Engine changed: Claude Code \u2192 Codex");
  });

  test("the model menu of a pi thread lists the pi models and efforts", async ({ page }) => {
    await start(page);
    await openTopic(page, "kiosk");
    await page.locator("#metaChip").click();
    await expect(page.locator("#meta h3").first()).toHaveText("Model (pi)");
    await expect(page.locator("#meta [data-model]")).toContainText(["Default", "GPT Astra (gpt-6.2-astra)", "gpt-6.2-astra"]);
    await expect(page.locator("#meta [data-effort]")).toHaveText(["off", "minimal", "low", "medium", "high", "xhigh", "max"]);
  });

  test("a refused engine change while the agent works shows the reason in a toast", async ({ page }) => {
    await start(page);
    await post(page, "/dev/start-turn", {});
    await openTopic(page, "nier");
    await expect(page.locator("#act .av")).toBeVisible();
    await page.locator("#more").click();
    await page.locator('button[data-engine="pi"]').click();
    await expect(page.locator("#toastT")).toContainText("Not changed: the agent is working; change the engine when it is idle");
    await expect(page.locator(".chead .tag.eng")).toHaveCount(0);
  });

  test("usage bars show 5h and 7d per account, month in the tooltip", async ({ page, isMobile }) => {
    await start(page);
    if (isMobile) {
      await expect(page.locator("#ustrip .ub")).toHaveCount(4);
      await page.locator("#ustrip").click();
    } else {
      await expect(page.locator(".ua").first().locator(".ubr")).toHaveCount(2);
      await page.locator(".ua").first().hover();
    }
    await expect(page.locator("#utip")).toContainText("7d41% used");
    await expect(page.locator("#utip")).toContainText("billing month102% of plan used");
    await expect(page.locator("#utip")).toContainText("renews in 4d 13h");
  });
});

const openSort = async (page: Page) => {
  await page.locator("#gear").click();
  await page.locator("#helpBtn").click();
  await page.locator("#helpSort").click();
  await expect(page.locator("#v-sort h2")).toHaveText("Sort");
};

const pending = async (page: Page) => (await (await page.request.get("/api/sort/proposals?state=pending")).json()) as { id: number }[];

test.describe("session sort and applied changes", () => {
  test("UC-sort-9: session group proposals show group, session count, action and target", async ({ page }) => {
    await start(page);
    await openSort(page);
    const sessions = page.locator('[data-group="sessions"]');
    const nier = sessions.locator('.sortr[data-id="6"]');
    await expect(nier).toContainText("~/code/nier-interface");
    await expect(nier).toContainText("3 sessions");
    await expect(nier).toContainText("Attach to a topic");
    await expect(nier.locator(".tag").last()).toHaveText("nier");
    await expect(sessions.locator('.sortr[data-id="7"]')).toContainText("all sessions of the group");
    await expect(sessions.locator('.sortr[data-id="7"]')).toContainText("Cull");
    await expect(page.locator('[data-group="area"]')).not.toContainText("~/code");
  });

  test("UC-sort-9: editing a session proposal, a bad target fails with the reason, a good one applies", async ({ page }) => {
    await start(page);
    await openSort(page);
    const row = page.locator('.sortr[data-id="6"]');
    await row.getByRole("button", { name: "Edit" }).click();
    await expect(row.getByLabel("Action").locator("option")).toHaveText(["Attach to a topic", "New topic", "Cull"]);
    await row.getByLabel("Target").fill("nope");
    await row.locator('[data-act="accept"]').click();
    await expect(page.locator("#v-sort .note").first()).toContainText("no topic nope");
    await expect(row).toBeVisible();
    await row.getByLabel("Target").fill("nier");
    await row.locator('[data-act="accept"]').click();
    await expect(page.locator('.sortr[data-id="6"]')).toHaveCount(0);
    await page.locator("#tabApplied").click();
    await expect(page.locator("#appliedList")).toContainText("attach_session ~/code/nier-interface -> nier");
  });

  test("UC-sort-9: refusing a session proposal removes it", async ({ page }) => {
    await start(page);
    await openSort(page);
    await page.locator('.sortr[data-id="7"] [data-act="refuse"]').click();
    await expect(page.locator('.sortr[data-id="7"]')).toHaveCount(0);
    expect((await pending(page)).map((p) => p.id)).not.toContain(7);
  });

  test("UC-sort-9: Accept all shows the dry-run list first and changes nothing until applied", async ({ page }) => {
    await start(page);
    await openSort(page);
    const before = (await pending(page)).length;
    await page.locator("#acceptAllRun").click();
    const preview = page.locator("#acceptPreview");
    await expect(preview).toContainText("9 proposals");
    await expect(preview.locator('[data-proposal="6"]')).toContainText("would apply");
    await expect(preview.locator('[data-proposal="9"]')).toContainText("failed: no topic newapp");
    await expect(preview).toContainText("earlier new topic line creates");
    expect((await pending(page)).length).toBe(before);
    await preview.locator('[data-act="accept-all-cancel"]').click();
    await expect(preview).toHaveCount(0);
    expect((await pending(page)).length).toBe(before);
    await page.locator("#acceptAllRun").click();
    await page.locator('[data-act="accept-all-apply"]').click();
    await expect(page.locator("#v-sort")).toContainText("Applied 9 of 9");
    await expect(page.locator("#v-sort")).toContainText("Nothing to sort");
    expect((await pending(page)).length).toBe(0);
    const topics = (await (await page.request.get("/api/topics")).json()) as { name: string }[];
    expect(topics.map((t) => t.name)).toContain("newapp");
    await page.locator("#tabApplied").click();
    await expect(page.locator("#appliedList .sortr")).toHaveCount(11);
  });

  test("UC-sort-9: the Applied tab undoes a change after a dry-run preview", async ({ page }) => {
    await start(page);
    await openSort(page);
    await page.locator("#tabApplied").click();
    const row = page.locator('.sortr[data-applied="1"]');
    await expect(row).toContainText("renamed ciel-jobs-old to ciel-jobs");
    await expect(row).toContainText("auto-sort");
    await expect(page.locator('.sortr[data-applied="2"]')).toContainText("undone");
    await expect(page.locator('.sortr[data-applied="2"] [data-act="undo"]')).toHaveCount(0);
    await row.locator('[data-act="undo"]').click();
    await expect(row.locator(".uplan")).toContainText("undo: renamed ciel-jobs-old to ciel-jobs");
    let topics = (await (await page.request.get("/api/topics")).json()) as { id: number; name: string }[];
    expect(topics.find((t) => t.id === 14)!.name).toBe("ciel-jobs");
    await row.locator('[data-act="undo-confirm"]').click();
    await expect(row).toContainText("undone");
    topics = (await (await page.request.get("/api/topics")).json()) as { id: number; name: string }[];
    expect(topics.find((t) => t.id === 14)!.name).toBe("ciel-jobs-old");
  });

  test("UC-sort-9: undo of a change already undone shows the server's reason", async ({ page }) => {
    await start(page);
    await openSort(page);
    await page.locator("#tabApplied").click();
    const row = page.locator('.sortr[data-applied="1"]');
    await row.locator('[data-act="undo"]').click();
    await page.request.post("/api/sort/applied/1/undo", { data: { dry_run: false } });
    await row.locator('[data-act="undo-confirm"]').click();
    await expect(row.locator(".note.bad")).toContainText("already undone");
  });

  test("UC-sort-9: Propose sessions says so when nothing is left to sort", async ({ page }) => {
    await start(page);
    await openSort(page);
    await page.locator('[data-act="propose-sessions"]').click();
    await expect(page.locator("#v-sort .note").first()).toContainText("Looking at unsorted sessions");
    await page.locator("#acceptAllRun").click();
    await page.locator('[data-act="accept-all-apply"]').click();
    await expect(page.locator("#v-sort")).toContainText("Nothing to sort");
    await page.locator('[data-act="propose-sessions"]').click();
    await expect(page.locator("#v-sort .note").first()).toContainText("No unsorted sessions");
  });
});
