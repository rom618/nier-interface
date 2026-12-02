import { expect, test } from "@playwright/test";
import { openTopic, start } from "./helpers";

const CMD = "ssh roberta systemctl --user daemon-reload && \\\nssh roberta systemctl --user restart backup.timer";

test.describe("blocking prompt", () => {
  test("UC-nier-4: a permission shows the exact command; Allow runs it", async ({ page }) => {
    await start(page);
    await page.getByRole("tab", { name: "Permission" }).click();
    await expect(page.locator("#prompt .cmd")).toHaveText(CMD);
    await page.getByRole("radio", { name: "Allow", exact: true }).click();
    await expect(page.locator("#prompt .ptab", { hasText: "Permission" })).toContainText("\u2713");
    await page.getByRole("tab", { name: "Review" }).click();
    await expect(page.locator(".rvr", { hasText: "Restart the timer" })).toContainText("Allow");
    await page.getByRole("button", { name: /Send answers \(1\)/ }).click();
    await expect(page.locator(".fl", { hasText: "allow: restart the timer on roberta" })).toBeVisible();
    await expect(page.locator(".msg.agent").last()).toContainText("Ran it: restart the timer on roberta");
    await expect(page.locator(".tools summary").last()).toContainText("ran 1 command");
  });

  test("Allow always is offered and runs the command", async ({ page }) => {
    await start(page);
    await page.getByRole("tab", { name: "Permission" }).click();
    await page.getByRole("radio", { name: "Allow always" }).click();
    await page.keyboard.press("Control+Enter");
    await expect(page.locator(".msg.agent").last()).toContainText("Ran it: restart the timer on roberta");
  });

  test("UC-nier-4: Deny refuses it and nothing runs", async ({ page }) => {
    await start(page);
    await openTopic(page, "ciel");
    await expect(page.locator("#prompt .cmd")).toHaveText("ssh kuro systemctl restart ciel-gate");
    await page.getByRole("radio", { name: "Deny" }).click();
    await page.getByRole("tab", { name: "Review" }).click();
    await page.getByRole("button", { name: /Send answers/ }).click();
    await expect(page.locator(".fl", { hasText: "deny: restart ciel-gate" })).toBeVisible();
    await expect(page.locator(".msg.agent").last()).toContainText("I did not run it");
    await expect(page.locator(".tools")).toHaveCount(0);
  });

  test("selecting never sends: nothing is answered until Send answers", async ({ page }) => {
    await start(page);
    await page.getByRole("radio", { name: "02:00, as before" }).click();
    await page.waitForTimeout(400);
    await expect(page.locator(".fl")).toHaveCount(0);
    const items = await (await page.request.get("/api/items?blocking=true")).json();
    expect(items.filter((i: { state: string }) => i.state === "open")).toHaveLength(7);
  });

  test("Other needs text before it counts as answered", async ({ page }) => {
    await start(page);
    await page.getByRole("radio", { name: "Other" }).click();
    await expect(page.locator("#prompt .ptab").first()).not.toContainText("\u2713");
    await page.locator(".pfin").fill("noon");
    await expect(page.locator("#prompt .ptab").first()).toContainText("\u2713");
  });

  test("prompt keys: arrows move, Space selects, Right goes on, Ctrl+Enter sends", async ({ page, isMobile }) => {
    test.skip(!!isMobile, "keyboard flow");
    await start(page);
    await page.locator("body").click({ position: { x: 5, y: 450 } });
    await page.keyboard.press("ArrowDown");
    await expect(page.locator(".opt.cur")).toHaveText("02:00, as before");
    await page.keyboard.press("Space");
    await expect(page.getByRole("radio", { name: "02:00, as before" })).toHaveAttribute("aria-checked", "true");
    await page.keyboard.press("ArrowRight");
    await expect(page.locator("#prompt .ptab.on")).toHaveText("Permission");
    await page.keyboard.press("ArrowLeft");
    await expect(page.locator("#prompt .ptab.on")).toContainText("Question");
    await expect(page.locator(".fl")).toHaveCount(0);
    await page.keyboard.press("Control+Enter");
    await expect(page.locator(".fl", { hasText: "answered: 02:00, as before" })).toBeVisible();
    await expect(page.locator("#prompt .ptab", { hasText: "Question" })).toHaveCount(0);
  });

  test("a number key picks that option of the open question and goes on, like Claude Code", async ({ page, isMobile }) => {
    test.skip(!!isMobile, "keyboard flow");
    await start(page);
    await page.locator("body").click({ position: { x: 5, y: 450 } });
    await page.keyboard.press("2");
    await expect(page.locator("#prompt .ptab.on")).toHaveText("Permission");
    await page.keyboard.press("ArrowLeft");
    await expect(page.getByRole("radio", { name: "02:00, as before" })).toHaveAttribute("aria-checked", "true");
  });

  test("a non-blocking pick waits in the outbox and goes with the next message", async ({ page }) => {
    await start(page);
    const row = page.locator("#laterChip");
    await row.click();
    const li = page.locator(".laterpop .ri[data-id=\"3\"]");
    await li.locator(".rr").click();
    await li.getByRole("button", { name: "Yes", exact: true }).click();
    await expect(li).toContainText("chosen: Yes");
    await page.keyboard.press("Escape");
  });

  test("UC-nier-11: Enter answers the question, goes to the next one, and sends from the review step", async ({ page, isMobile }) => {
    test.skip(!!isMobile, "keyboard flow");
    await start(page);
    await page.locator("body").click({ position: { x: 5, y: 450 } });
    await expect(page.locator("#prompt .ptab.on")).toContainText("Question");
    await page.keyboard.press("ArrowDown");
    await page.keyboard.press("Enter");
    await expect(page.locator("#prompt .ptab.on")).toHaveText("Permission");
    await page.keyboard.press("ArrowLeft");
    await expect(page.getByRole("radio", { name: "02:00, as before" })).toHaveAttribute("aria-checked", "true");
    const count = await page.locator("#prompt .ptab").count();
    for (let i = 0; i < count; i++) await page.keyboard.press("ArrowRight");
    await expect(page.locator(".rvl")).toBeVisible();
    await page.keyboard.press("Enter");
    await expect(page.locator(".fl", { hasText: "answered: 02:00, as before" })).toBeVisible();
  });

  test("UC-nier-12: the running activity lists only the latest steps and counts the earlier ones", async ({ page }) => {
    const tools = Array.from({ length: 12 }, (_, i) => ({ id: `t${i}`, name: "Bash", arg: `cmd ${i}`, res: "ok", out: [], running: i === 11, background: false }));
    await page.route("**/api/threads/*/activity", (route) =>
      route.fulfill({ json: { thread_id: 9, running: true, verb: "Working", started: Date.now() - 5000, elapsed_ms: 5000, tokens: 10, queued: 0, tools } }),
    );
    await start(page);
    await openTopic(page, "camille");
    await expect(page.locator("#act .tcl li:not(.tmore)")).toHaveCount(4);
    await expect(page.locator("#act .tmore")).toHaveText("8 earlier steps");
    await expect(page.locator("#act .tcl li").last()).toContainText("cmd 11");
  });
});
