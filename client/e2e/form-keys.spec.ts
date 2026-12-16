import { type Page, expect, test } from "@playwright/test";
import { readFileSync } from "node:fs";
import { openTopic, post, start } from "./helpers";

const DB = { question: "Which database?", header: "Database", options: [{ label: "SQLite" }, { label: "Postgres" }, { label: "MySQL" }] };
const EXTRAS = { question: "Which extras?", header: "Extras", multiSelect: true, options: [{ label: "Auth" }, { label: "Logs" }, { label: "Metrics" }] };
const form = (questions: unknown[]) => ({ kind: "question", text: "Questions", short: "questions", choices: [], allow_other: true, questions });

async function answersOf(page: Page) {
  const st = (await (await page.request.get("/dev/state")).json()) as { answers: { id: number; choice: string | null; note: string | null; has_answers: boolean }[] };
  return st.answers;
}

async function openForm(page: Page, questions: unknown[], before: Record<string, unknown>[] = []) {
  await start(page);
  await page.addInitScript(() => {
    document.addEventListener("keydown", (e) => {
      if (e.key === "Escape") (window as unknown as { docEsc: number }).docEsc = ((window as unknown as { docEsc?: number }).docEsc ?? 0) + 1;
    });
  });
  await page.reload();
  await openTopic(page, "nier");
  await page.evaluate(() => window.dispatchEvent(new CustomEvent("nier-fill-composer", { detail: "draft" })));
  await expect(page.locator("#msgbox")).toHaveValue("draft");
  for (const item of before) await post(page, "/dev/item", { topic_id: 5, item });
  await post(page, "/dev/item", { topic_id: 5, item: form(questions) });
  await expect(page.locator("#prompt .ptab", { hasText: (questions[0] as { header: string }).header })).toBeVisible();
  await page.locator("#prompt").focus();
}

const docEsc = (page: Page) => page.evaluate(() => (window as unknown as { docEsc?: number }).docEsc ?? 0);
const cur = (page: Page) => page.locator("#prompt .opt.cur");
const tab = (page: Page) => page.locator("#prompt .ptab.on");

test.describe("form keys", () => {
  test.skip(({ isMobile }) => !!isMobile, "keyboard flow");

  test("open: the first option is highlighted and the form has the focus", async ({ page }) => {
    await openForm(page, [DB, EXTRAS]);
    await expect(cur(page)).toHaveCount(1);
    await expect(cur(page)).toContainText("SQLite");
    await expect(page.locator("#prompt")).toBeFocused();
    await page.locator("#prompt").screenshot({ path: "test-results/form-open.png" });
  });

  test("arrows: Down goes to option 2, Up from option 1 stops on Chat about this, then wraps", async ({ page }) => {
    await openForm(page, [DB, EXTRAS]);
    await page.keyboard.press("ArrowDown");
    await expect(cur(page)).toContainText("Postgres");
    await page.keyboard.press("ArrowUp");
    await page.keyboard.press("ArrowUp");
    await expect(cur(page)).toContainText("Chat about this");
    await page.keyboard.press("ArrowUp");
    await expect(page.locator("#prompt .pfin.cur")).toBeVisible();
    await page.keyboard.press("ArrowDown");
    await page.keyboard.press("ArrowDown");
    await expect(cur(page)).toContainText("SQLite");
  });

  test("Enter on Chat about this activates it", async ({ page }) => {
    await openForm(page, [DB, EXTRAS]);
    await page.keyboard.press("ArrowUp");
    await page.keyboard.press("Enter");
    await expect.poll(async () => (await answersOf(page)).length).toBe(1);
    expect((await answersOf(page))[0]).toMatchObject({ note: "The user wants to talk about these questions in the chat first." });
  });

  test("Enter takes the highlighted option and goes to the next question", async ({ page }) => {
    await openForm(page, [DB, EXTRAS]);
    await page.keyboard.press("Enter");
    await expect(tab(page)).toContainText("Extras");
    await expect(page.locator("#prompt .ptab", { hasText: "Database" })).toContainText("✓");
    await page.keyboard.press("Shift+Tab");
    await expect(page.getByRole("radio", { name: "SQLite" })).toHaveAttribute("aria-checked", "true");
  });

  test("a click moves the cursor there, and Enter acts on the highlighted option", async ({ page }) => {
    await openForm(page, [DB, EXTRAS]);
    await page.getByRole("radio", { name: "Postgres" }).click();
    await expect(cur(page)).toContainText("Postgres");
    await page.keyboard.press("ArrowDown");
    await expect(cur(page)).toContainText("MySQL");
    await expect(cur(page)).toHaveCount(1);
    await page.keyboard.press("Enter");
    await expect(tab(page)).toContainText("Extras");
    await page.keyboard.press("ArrowLeft");
    await expect(page.getByRole("radio", { name: "MySQL" })).toHaveAttribute("aria-checked", "true");
  });

  test("keys still work after clicking a tab", async ({ page }) => {
    await openForm(page, [DB, EXTRAS]);
    await page.getByRole("tab", { name: "Extras" }).click();
    await page.getByRole("tab", { name: "Database" }).click();
    await page.keyboard.press("ArrowDown");
    await page.keyboard.press("Enter");
    await expect(tab(page)).toContainText("Extras");
    await page.getByRole("tab", { name: /Database/ }).click();
    await expect(page.getByRole("radio", { name: "Postgres" })).toHaveAttribute("aria-checked", "true");
  });

  test("digits pick on single-select and toggle on multi-select", async ({ page }) => {
    await openForm(page, [DB, EXTRAS]);
    await page.keyboard.press("2");
    await expect(tab(page)).toContainText("Extras");
    await page.keyboard.press("1");
    await page.keyboard.press("3");
    await expect(page.getByRole("checkbox", { name: "Auth" })).toHaveAttribute("aria-checked", "true");
    await expect(page.getByRole("checkbox", { name: "Metrics" })).toHaveAttribute("aria-checked", "true");
    await page.keyboard.press("1");
    await expect(page.getByRole("checkbox", { name: "Auth" })).toHaveAttribute("aria-checked", "false");
    await expect(tab(page)).toContainText("Extras");
  });

  test("Tab and Right go to the next question, Shift+Tab and Left go back", async ({ page }) => {
    await openForm(page, [DB, EXTRAS]);
    await page.keyboard.press("Tab");
    await expect(tab(page)).toContainText("Extras");
    await page.keyboard.press("Shift+Tab");
    await expect(tab(page)).toContainText("Database");
    await page.keyboard.press("ArrowRight");
    await page.keyboard.press("ArrowRight");
    await expect(tab(page)).toHaveText("Review");
    await page.keyboard.press("ArrowLeft");
    await expect(tab(page)).toContainText("Extras");
  });

  test("D2: Space and Enter toggle the highlighted entry; the Next row moves on", async ({ page }) => {
    await openForm(page, [DB, EXTRAS]);
    await page.keyboard.press("Tab");
    await page.keyboard.press("Space");
    await expect(page.getByRole("checkbox", { name: "Auth" })).toHaveAttribute("aria-checked", "true");
    await page.keyboard.press("Space");
    await expect(page.getByRole("checkbox", { name: "Auth" })).toHaveAttribute("aria-checked", "false");
    await page.keyboard.press("Space");
    await page.keyboard.press("ArrowDown");
    await page.keyboard.press("ArrowDown");
    await page.locator("#prompt").screenshot({ path: "test-results/form-multi.png" });
    await page.keyboard.press("Enter");
    await expect(page.getByRole("checkbox", { name: "Metrics" })).toHaveAttribute("aria-checked", "true");
    await expect(tab(page)).toContainText("Extras");
    await page.keyboard.press("ArrowDown");
    await page.keyboard.press("ArrowDown");
    await expect(cur(page)).toContainText("Next");
    await page.keyboard.press("Enter");
    await expect(tab(page)).toHaveText("Review");
    await expect(page.locator(".rvr", { hasText: "Which extras?" })).toContainText("Auth, Metrics");
    await page.keyboard.press("ArrowLeft");
    await expect(cur(page)).toContainText("Next");
    await page.keyboard.press("Enter");
    await expect(tab(page)).toHaveText("Review");
    await expect(page.locator(".rvr", { hasText: "Which extras?" })).toContainText("Auth, Metrics");
  });

  test("D1: a form with one single-select question sends on Enter, without the review", async ({ page }) => {
    await openForm(page, [DB]);
    await page.keyboard.press("ArrowDown");
    await page.keyboard.press("Enter");
    await expect.poll(async () => (await answersOf(page)).length).toBe(1);
    expect((await answersOf(page))[0]).toMatchObject({ has_answers: true, choice: null });
    await expect(page.locator("#prompt")).toHaveCount(0);
  });

  test("D1: a digit on a one-question form sends too; a one-question multi-select form keeps the review", async ({ page }) => {
    await openForm(page, [EXTRAS]);
    await page.keyboard.press("Enter");
    await expect(tab(page)).toContainText("Extras");
    await page.keyboard.press("Tab");
    await expect(tab(page)).toHaveText("Review");
    expect(await answersOf(page)).toHaveLength(0);
    await page.keyboard.press("Enter");
    await expect.poll(async () => (await answersOf(page)).length).toBe(1);
    await post(page, "/dev/item", { topic_id: 5, item: form([DB]) });
    await expect(page.locator("#prompt .ptab", { hasText: "Database" })).toBeVisible();
    await page.keyboard.press("3");
    await expect.poll(async () => (await answersOf(page)).length).toBe(2);
  });

  test("Other: Enter needs text, with a message; Up leaves the field from anywhere in a short answer", async ({ page }) => {
    await openForm(page, [DB, EXTRAS]);
    await page.keyboard.press("4");
    const input = page.getByRole("textbox", { name: "Your answer" });
    await expect(input).toBeFocused();
    await page.keyboard.press("Enter");
    await expect(page.locator("#prompt .prmsg")).toBeVisible();
    await expect(tab(page)).toContainText("Database");
    await page.keyboard.type("CockroachDB 2");
    await expect(page.locator("#prompt .prmsg")).toHaveCount(0);
    await page.keyboard.press("ArrowUp");
    await expect(input).not.toBeFocused();
    await expect(cur(page)).toContainText("MySQL");
    await page.keyboard.press("ArrowDown");
    await page.keyboard.press("Enter");
    await expect(tab(page)).toContainText("Extras");
    await page.keyboard.press("ArrowLeft");
    await expect(page.locator("#prompt textarea.pfin")).toHaveClass(/\bon\b/);
    await input.click();
    await page.keyboard.press("Enter");
    await expect(tab(page)).toContainText("Extras");
  });

  test("Other: Esc cancels the whole form, with the text typed or not", async ({ page }) => {
    await openForm(page, [DB, EXTRAS]);
    await page.keyboard.press("4");
    const input = page.getByRole("textbox", { name: "Your answer" });
    await page.keyboard.type("CockroachDB");
    await page.keyboard.press("Escape");
    await expect.poll(async () => (await answersOf(page)).length).toBe(1);
    expect((await answersOf(page))[0]).toMatchObject({ choice: null, note: null, has_answers: true });
    expect(await docEsc(page)).toBe(0);
    await expect(page.locator("#prompt")).toHaveCount(0);
    await expect(input).toHaveCount(0);
  });

  test("Other in multi-select: Enter checks it and opens the field, empty text is refused with a message", async ({ page }) => {
    await openForm(page, [DB, EXTRAS]);
    await page.keyboard.press("Tab");
    await page.keyboard.press("ArrowDown");
    await page.keyboard.press("ArrowDown");
    await page.keyboard.press("ArrowDown");
    await page.keyboard.press("Enter");
    const input = page.getByRole("textbox", { name: "Your answer" });
    await expect(input).toBeFocused();
    await page.keyboard.press("Enter");
    await expect(page.locator("#prompt .prmsg")).toBeVisible();
    await page.keyboard.type("Tracing");
    await page.keyboard.press("Enter");
    await expect(tab(page)).toHaveText("Review");
    await expect(page.locator(".rvr", { hasText: "Which extras?" })).toContainText("Tracing");
  });

  test("review: Enter on an incomplete form goes to the first unanswered question with a message, then sends", async ({ page }) => {
    await openForm(page, [DB, EXTRAS]);
    await page.keyboard.press("Enter");
    await page.keyboard.press("Tab");
    await expect(tab(page)).toHaveText("Review");
    const send = page.locator("[data-pr=send]");
    await expect(send).toBeDisabled();
    expect(Number(await send.evaluate((el) => getComputedStyle(el).opacity))).toBeLessThan(0.6);
    await page.locator("#prompt").screenshot({ path: "test-results/form-review-incomplete.png" });
    await page.keyboard.press("Enter");
    await expect(tab(page)).toContainText("Extras");
    await expect(page.locator("#prompt .prmsg")).toContainText("Answer this question first");
    await page.keyboard.press("Enter");
    await page.keyboard.press("Tab");
    await expect(tab(page)).toHaveText("Review");
    await page.locator("#prompt").screenshot({ path: "test-results/form-review.png" });
    await page.keyboard.press("Enter");
    await expect.poll(async () => (await answersOf(page)).length).toBe(1);
    expect((await answersOf(page))[0]).toMatchObject({ has_answers: true });
  });

  test("review: Up/Down choose a row and Enter goes there; a digit goes to that question", async ({ page }) => {
    await openForm(page, [DB, EXTRAS]);
    await page.keyboard.press("Tab");
    await page.keyboard.press("Tab");
    await page.keyboard.press("ArrowDown");
    await page.keyboard.press("ArrowDown");
    await expect(page.locator(".rvr.cur")).toContainText("Which extras?");
    await page.keyboard.press("Enter");
    await expect(tab(page)).toContainText("Extras");
    await page.keyboard.press("Tab");
    await page.keyboard.press("1");
    await expect(tab(page)).toContainText("Database");
  });

  test("Ctrl+Enter on an incomplete form goes to the first unanswered question", async ({ page }) => {
    await openForm(page, [DB, EXTRAS]);
    await page.keyboard.press("Enter");
    await page.keyboard.press("Shift+Tab");
    await page.keyboard.press("Control+Enter");
    await expect(tab(page)).toContainText("Extras");
    await expect(page.locator("#prompt .prmsg")).toBeVisible();
    expect(await answersOf(page)).toHaveLength(0);
  });

  test("D3: Esc declines the whole form, without interrupting the turn or reaching the composer", async ({ page }) => {
    await page.route("**/api/threads/*/activity", (route) => route.fulfill({ json: { thread_id: 9, running: true, verb: "Working", started: Date.now() - 5000, elapsed_ms: 5000, tokens: 10, queued: 0, tools: [] } }));
    const interrupts: string[] = [];
    page.on("request", (r) => {
      if (r.url().includes("/interrupt")) interrupts.push(r.url());
    });
    await openForm(page, [DB, EXTRAS]);
    await page.keyboard.press("Enter");
    await page.keyboard.press("Escape");
    await expect.poll(async () => (await answersOf(page)).length).toBe(1);
    expect((await answersOf(page))[0]).toMatchObject({ choice: null, note: null, has_answers: true });
    await expect(page.locator("#prompt")).toHaveCount(0);
    expect(await docEsc(page)).toBe(0);
    expect(interrupts).toEqual([]);
    await expect(page.locator("#msgbox")).toHaveValue("draft");
  });

  test("D4: a permission shares the tabs; Esc on it sends Deny at once, like Claude Code, without declining the form", async ({ page }) => {
    await openForm(page, [DB, EXTRAS], [{ text: "Run ls", short: "run ls", cmd: "ls -la" }]);
    await expect(page.locator("#prompt .ptab")).toHaveText(["Permission", "Database", "Extras", "Review"]);
    await page.keyboard.press("Escape");
    await expect.poll(async () => (await answersOf(page)).length).toBe(1);
    expect((await answersOf(page))[0]).toMatchObject({ choice: "deny" });
    await expect(page.locator("#prompt .ptab")).toHaveText(["Database", "Extras", "Review"]);
  });
});

const TABLE = JSON.parse(readFileSync(new URL("../../crates/nier/tests/fixtures/forms/keys.json", import.meta.url), "utf8")) as { contexts: Record<string, Record<string, { action: string }>> };

const actionOf = (context: string, key: string): string => TABLE.contexts[context][key].action;

test.describe("UC-forms-6: a sample of the recorded key table", () => {
  test("UC-forms-6 question.single: ArrowDown moves, a digit picks and sends", async ({ page }) => {
    expect(actionOf("question.single", "ArrowDown")).toBe("move:down");
    expect(actionOf("question.single", "2")).toBe("pick:2");
    await openForm(page, [DB]);
    await page.keyboard.press("ArrowDown");
    await expect(cur(page)).toContainText("Postgres");
    await page.keyboard.press("2");
    await expect.poll(async () => (await answersOf(page)).length).toBe(1);
    expect((await answersOf(page))[0]).toMatchObject({ has_answers: true });
  });

  test("UC-forms-6 question.tabs: ArrowRight is the next tab, Shift+Tab the previous", async ({ page }) => {
    expect(actionOf("question.tabs", "ArrowRight")).toBe("next_tab");
    expect(actionOf("question.tabs", "Shift+Tab")).toBe("prev_tab");
    await openForm(page, [DB, EXTRAS]);
    await page.keyboard.press("ArrowRight");
    await expect(tab(page)).toContainText("Extras");
    await page.keyboard.press("Shift+Tab");
    await expect(tab(page)).toContainText("Database");
  });

  test("UC-forms-6 question.multi: Space toggles the highlighted option", async ({ page }) => {
    expect(actionOf("question.multi", " ")).toBe("toggle");
    await openForm(page, [EXTRAS]);
    await page.keyboard.press(" ");
    await expect(page.getByRole("checkbox", { name: "Auth" })).toHaveAttribute("aria-checked", "true");
    await page.keyboard.press(" ");
    await expect(page.getByRole("checkbox", { name: "Auth" })).toHaveAttribute("aria-checked", "false");
  });

  test("UC-forms-6 question.single: Escape cancels the dialog", async ({ page }) => {
    expect(actionOf("question.single", "Escape")).toBe("cancel");
    await openForm(page, [DB]);
    await page.keyboard.press("Escape");
    await expect.poll(async () => (await answersOf(page)).length).toBe(1);
    await expect(page.locator("#prompt")).toHaveCount(0);
  });

  test("UC-forms-6 permission: 1 picks the first row and sends Allow", async ({ page }) => {
    expect(actionOf("permission", "1")).toBe("pick:1");
    await start(page);
    await post(page, "/dev/item", { topic_id: 5, item: { text: "Run ls", short: "run ls", cmd: "ls -la" } });
    await openTopic(page, "nier");
    await page.locator("#prompt").focus();
    await page.keyboard.press("1");
    await expect.poll(async () => (await answersOf(page)).length).toBe(1);
    expect((await answersOf(page))[0]).toMatchObject({ choice: "allow" });
  });
});

test.describe("review and permission rows of the key table", () => {
  test.skip(({ isMobile }) => !!isMobile, "keyboard flow");

  test("review: 1 submits the answers, 2 cancels the form", async ({ page }) => {
    await openForm(page, [DB, EXTRAS]);
    await page.keyboard.press("Enter");
    await page.keyboard.press("1");
    await page.keyboard.press("Tab");
    await expect(tab(page)).toHaveText("Review");
    await page.keyboard.press("2");
    await expect.poll(async () => (await answersOf(page)).length).toBe(1);
    expect((await answersOf(page))[0]).toMatchObject({ has_answers: true });
  });

  test("permission: 4 refuses, Tab opens the comment field", async ({ page }) => {
    await start(page);
    await post(page, "/dev/item", { topic_id: 5, item: { text: "Run ls", short: "run ls", cmd: "ls -la" } });
    await openTopic(page, "nier");
    await expect(page.locator("#prompt")).toBeVisible();
    await page.locator("#prompt").focus();
    await page.keyboard.press("Tab");
    await expect(page.getByLabel("Comment")).toBeFocused();
    await page.keyboard.type("not now");
    await page.keyboard.press("Tab");
    await expect(page.locator("#prompt")).toBeFocused();
    await page.keyboard.press("4");
    await expect.poll(async () => (await answersOf(page)).length).toBe(1);
    expect((await answersOf(page))[0]).toMatchObject({ choice: "deny" });
  });
});
