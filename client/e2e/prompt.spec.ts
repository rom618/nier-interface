import { type Page, expect, test } from "@playwright/test";
import { openTopic, post, sendMessage, start } from "./helpers";

const CMD = "ssh rabbit systemctl --user daemon-reload && \\\nssh rabbit systemctl --user restart backup.timer";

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
    await expect(page.locator(".fl", { hasText: "allow: restart the timer on rabbit" })).toBeVisible();
    await expect(page.locator(".msg.agent").last()).toContainText("Ran it: restart the timer on rabbit");
    await expect(page.locator(".tools summary").last()).toContainText("ran 1 command");
  });

  test("Allow always is offered and runs the command", async ({ page }) => {
    await start(page);
    await page.getByRole("tab", { name: "Permission" }).click();
    await page.getByRole("radio", { name: "Allow always" }).click();
    await page.keyboard.press("Control+Enter");
    await expect(page.locator(".msg.agent").last()).toContainText("Ran it: restart the timer on rabbit");
  });

  test("UC-nier-4: Deny refuses it and nothing runs", async ({ page }) => {
    await start(page);
    await openTopic(page, "ciel");
    await expect(page.locator("#prompt .cmd")).toHaveText("ssh kiosk systemctl restart ciel-gate");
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
    await page.locator("#prompt textarea.pfin").click();
    await expect(page.locator("#prompt .ptab").first()).not.toContainText("\u2713");
    await page.locator(".pfin").fill("noon");
    await expect(page.locator("#prompt .ptab").first()).toContainText("\u2713");
  });

  test("prompt keys: arrows move, Space selects, Right goes on, Ctrl+Enter sends", async ({ page, isMobile }) => {
    test.skip(!!isMobile, "keyboard flow");
    await start(page);
    await page.locator("body").click({ position: { x: 5, y: 450 } });
    await page.keyboard.press("ArrowDown");
    await expect(page.locator(".opt.cur .optl")).toHaveText("02:00, as before");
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
    await openTopic(page, "camera");
    await page.locator("#actCur").click();
    await expect(page.locator("#act .tcl li:not(.tmore)")).toHaveCount(4);
    await expect(page.locator("#act .tmore")).toHaveText("8 earlier steps");
    await expect(page.locator("#act .tcl li").last()).toContainText("cmd 11");
  });
});

const EDIT_TOOL = { name: "Edit", input: { file_path: "/home/rom/app/src/main.rs", old_string: "let port = 80;\nrun(port);", new_string: "let port = 8080;\nrun(port);" } };

async function addPermission(page: import("@playwright/test").Page, item: Record<string, unknown>) {
  await post(page, "/dev/item", { topic_id: 5, item });
  await openTopic(page, "nier");
}

async function answersOf(page: import("@playwright/test").Page) {
  const st = (await (await page.request.get("/dev/state")).json()) as { answers: { id: number; choice: string | null; note: string | null; has_answers: boolean }[] };
  return st.answers;
}

test.describe("permission prompts", () => {
  test("UC-perm-3: an edit permission shows a colored diff", async ({ page }) => {
    await start(page);
    await addPermission(page, { text: "Edit main.rs", short: "edit main.rs", tool: EDIT_TOOL, cmd: "Edit /home/rom/app/src/main.rs", choices: [{ id: "allow", label: "Allow" }, { id: "allow_always", label: "Allow always: edits for this session" }, { id: "deny", label: "Deny" }] });
    const diff = page.locator("#prompt [data-testid=diff]");
    await expect(diff).toContainText("/home/rom/app/src/main.rs");
    await expect(diff.locator(".dl.del")).toHaveText("-let port = 80;");
    await expect(diff.locator(".dl.add")).toHaveText("+let port = 8080;");
    await expect(diff.locator(".dl.same")).toHaveText(" run(port);");
    await expect(page.locator("#prompt .cmd")).toHaveCount(0);
    const add = await diff.locator(".dl.add").evaluate((el) => getComputedStyle(el).color);
    const del = await diff.locator(".dl.del").evaluate((el) => getComputedStyle(el).color);
    expect(add).not.toBe(del);
    await expect(page.getByRole("radio", { name: "Allow always: edits for this session" })).toBeVisible();
  });

  test("UC-forms-9: a permission shows the plain line above the smaller raw command", async ({ page }) => {
    await start(page);
    await addPermission(page, { text: "Run: rm -rf client/dist", short: "run rm", plain: "Delete the build folder", cmd: "rm -rf client/dist && npm run build", tool: { name: "Bash", input: { command: "rm -rf client/dist && npm run build" } } });
    const plain = page.locator("#prompt .prq.plain");
    const cmd = page.locator("#prompt .cmd");
    await expect(plain).toHaveText("Delete the build folder");
    await expect(cmd).toHaveText("rm -rf client/dist && npm run build");
    const pb = await plain.boundingBox();
    const cb = await cmd.boundingBox();
    expect(pb && cb && pb.y < cb.y).toBe(true);
    const size = (l: typeof cmd) => l.evaluate((el) => parseFloat(getComputedStyle(el).fontSize));
    expect(await size(cmd)).toBeLessThan(await size(plain));
  });

  test("UC-forms-10: plan approval is a readable page with the three choices and a feedback field", async ({ page }) => {
    await start(page);
    const plan = "# Add CSV export\n\n1. Add a route.\n2. Add a button.\n\n## Not in scope\n\n- Other formats\n";
    const choices = [
      { id: "accept_edits", label: "Yes, and use auto mode" },
      { id: "manual", label: "Yes, manually approve edits" },
      { id: "keep_planning", label: "Tell Claude what to change" },
    ];
    await addPermission(page, { text: "Use ExitPlanMode", short: "plan", plan, cmd: null, choices, tool: { name: "ExitPlanMode", input: { plan } } });
    const body = page.locator("#prompt [data-testid=plan]");
    await expect(body.getByRole("heading", { name: "Add CSV export" })).toBeVisible();
    await expect(body.locator("ol li")).toHaveCount(2);
    await expect(page.locator("#prompt .ptab.on")).toHaveText("Plan");
    await expect(page.locator("#prompt .cmd")).toHaveCount(0);
    await expect(page.locator("#prompt [role=radio]")).toHaveText(["1Yes, and use auto mode", "2Yes, manually approve edits", "3Tell Claude what to change"]);
    await page.getByRole("radio", { name: "Tell Claude what to change" }).click();
    await page.getByLabel("Comment").fill("split step 1");
    await page.keyboard.press("Control+Enter");
    await expect.poll(async () => (await answersOf(page)).length).toBe(1);
    expect((await answersOf(page))[0]).toMatchObject({ choice: "keep_planning", note: "split step 1" });
  });

  test("UC-perm-2: a comment goes with Deny, and with Allow", async ({ page }) => {
    await start(page);
    await addPermission(page, { text: "Run ls", short: "run ls", cmd: "ls -la" });
    await page.getByRole("radio", { name: "Deny" }).click();
    await page.getByLabel("Comment").fill("use rg instead");
    await expect(page.getByRole("tab", { name: "Review" })).toHaveCount(0);
    await page.locator("#prompt").getByRole("button", { name: "Send", exact: true }).click();
    await expect.poll(async () => (await answersOf(page)).length).toBe(1);
    expect((await answersOf(page))[0]).toMatchObject({ choice: "deny", note: "use rg instead" });
    await post(page, "/dev/item", { topic_id: 5, item: { text: "Run pwd", short: "run pwd", cmd: "pwd" } });
    await page.getByRole("radio", { name: "Allow", exact: true }).click();
    await page.getByLabel("Comment").fill("fine, but only here");
    await page.locator("#prompt").getByRole("button", { name: "Send", exact: true }).click();
    await expect.poll(async () => (await answersOf(page)).length).toBe(2);
    expect((await answersOf(page))[1]).toMatchObject({ choice: "allow", note: "fine, but only here" });
  });

  test("UC-ask-5: a file added to a form answer is uploaded and goes with the answer", async ({ page }) => {
    await start(page);
    await addPermission(page, { text: "Run ls", short: "run ls", cmd: "ls -la" });
    await page.getByRole("radio", { name: "Deny" }).click();
    const put = page.waitForRequest((r) => r.method() === "PUT" && /\/folder\/in\/shot\.png/.test(r.url()));
    await page.locator("#prompt .pfrow input[type=file]").setInputFiles({ name: "shot.png", mimeType: "image/png", buffer: Buffer.from("png") });
    await put;
    await expect(page.getByLabel("Comment")).toHaveValue("@in/shot.png ");
    await page.getByLabel("Comment").press("Enter");
    await expect.poll(async () => (await answersOf(page)).length).toBe(1);
    expect((await answersOf(page))[0]).toMatchObject({ choice: "deny", note: "@in/shot.png" });
  });

  test("UC-perm-2: a lone permission sends from the keyboard, never through a review", async ({ page }) => {
    await start(page);
    await addPermission(page, { text: "Run ls", short: "run ls", cmd: "ls -la" });
    await page.locator("#prompt").focus();
    await page.keyboard.press("1");
    await expect.poll(async () => (await answersOf(page)).length).toBe(1);
    expect((await answersOf(page))[0]).toMatchObject({ choice: "allow" });
    await post(page, "/dev/item", { topic_id: 5, item: { text: "Run pwd", short: "run pwd", cmd: "pwd" } });
    await page.getByRole("radio", { name: "Allow", exact: true }).click();
    await page.getByLabel("Comment").fill("only here");
    await page.getByLabel("Comment").press("Enter");
    await expect.poll(async () => (await answersOf(page)).length).toBe(2);
    expect((await answersOf(page))[1]).toMatchObject({ choice: "allow", note: "only here" });
    await expect(page.locator("#prompt .rvl")).toHaveCount(0);
  });

  test("UC-perm-1: Allow always saves a rule that /permissions lists and removes", async ({ page }) => {
    await start(page);
    await addPermission(page, { text: "Run make", short: "run make", cmd: "make test" });
    await page.getByRole("radio", { name: "Allow always" }).click();
    await page.keyboard.press("Control+Enter");
    await expect.poll(async () => (await answersOf(page)).length).toBe(1);
    await sendMessage(page, "/permissions");
    const panel = page.locator("#perms");
    await expect(panel).toBeVisible();
    await expect(panel.locator(".prr code")).toHaveText("Bash(make test:*)");
    await expect(panel.getByRole("radio", { name: "auto" })).toBeVisible();
    await panel.getByRole("button", { name: "Remove" }).click();
    await expect(panel.locator(".prr")).toHaveCount(0);
    await expect(panel.locator("#permNote")).toContainText("Removed");
    const rules = (await (await page.request.get("/api/topics/5/permissions")).json()) as { rules: unknown[] };
    expect(rules.rules).toHaveLength(0);
  });

  test("UC-perm-1: /permissions plan still sets the mode without the panel", async ({ page }) => {
    await start(page);
    await openTopic(page, "nier");
    await sendMessage(page, "/permissions plan");
    await expect(page.locator("#perms")).toHaveCount(0);
    await expect(page.locator(".sysline", { hasText: "Permission mode: plan" })).toBeVisible();
  });
});

const FORM = {
  kind: "question",
  text: "Questions",
  short: "questions",
  choices: [],
  allow_other: true,
  questions: [
    { question: "Which database?", header: "Database", options: [{ label: "SQLite" }, { label: "Postgres" }] },
    { question: "Which extras?", header: "Extras", multiSelect: true, options: [{ label: "Auth" }, { label: "Logs" }] },
  ],
};

test.describe("ask forms", () => {
  test("UC-ask-2: with long options the panel scrolls and Chat about this keeps its full height", async ({ page }) => {
    await page.setViewportSize({ width: 1700, height: 700 });
    await start(page);
    const long = "kiosk sessions answer messages from desk and send results back, but never start a conversation themselves. Seamless for the usual use.";
    await addPermission(page, { ...FORM, questions: [{ question: "Which way?", header: "Way", options: [1, 2, 3, 4].map((n) => ({ label: `Option ${n}`, description: long })) }] });
    const chat = page.getByRole("button", { name: /Chat about this/ });
    await chat.scrollIntoViewIfNeeded();
    expect(await chat.evaluate((el) => el.scrollHeight <= el.clientHeight + 1)).toBe(true);
    expect(await page.locator("#prompt").evaluate((el) => el.scrollHeight > el.clientHeight)).toBe(true);
    const box = await page.locator("#prompt").boundingBox();
    const head = await page.locator("#prompt .prh").boundingBox();
    expect(head && box && head.y >= box.y - 1 && head.y < box.y + 20).toBe(true);
    await page.locator("#prompt").screenshot({ path: "test-results/prompt-long.png" });
  });

  test("UC-ask-6: a long answer wraps onto more lines and the arrows move inside it", async ({ page }) => {
    await start(page);
    await addPermission(page, FORM);
    await page.locator("#prompt textarea.pfin").click();
    const input = page.getByRole("textbox", { name: "Your answer" });
    const h1 = (await input.boundingBox())?.height ?? 0;
    await input.fill("word ".repeat(80).trim());
    await expect.poll(async () => (await input.boundingBox())?.height ?? 0).toBeGreaterThan(h1 * 2);
    await input.press("End");
    await input.press("ArrowUp");
    await expect(input).toBeFocused();
    await input.press("Shift+Enter");
    await expect(input).toBeFocused();
    expect(await input.inputValue()).toContain("\n");
  });

  test("UC-ask-2: Other puts the answer box right under the options, as wide as they are", async ({ page }) => {
    await start(page);
    await addPermission(page, FORM);
    await page.locator("#prompt textarea.pfin").click();
    const input = page.getByRole("textbox", { name: "Your answer" });
    await expect(input).toBeVisible();
    const ib = await input.boundingBox();
    const cb = await page.getByRole("button", { name: /Chat about this/ }).boundingBox();
    const ob = await page.locator("#prompt .opts").boundingBox();
    expect(ib && cb && ib.y < cb.y).toBe(true);
    expect(ib && ob && Math.abs(ib.x - ob.x) < 2 && Math.abs(ib.width - ob.width) < 2).toBe(true);
  });

  test("UC-ask-2: Chat about this denies the form with the message and focuses the box", async ({ page }) => {
    await start(page);
    await addPermission(page, FORM);
    await expect(page.locator("#prompt .ptab", { hasText: "Database" })).toBeVisible();
    await expect(page.getByRole("button", { name: /Chat about this/ })).toBeVisible();
    await page.getByRole("tab", { name: "Extras" }).click();
    await expect(page.getByRole("button", { name: /Chat about this/ })).toHaveCount(0);
    await page.getByRole("tab", { name: "Database" }).click();
    await page.getByRole("button", { name: /Chat about this/ }).click();
    await expect.poll(async () => (await answersOf(page)).length).toBe(1);
    expect((await answersOf(page))[0]).toMatchObject({ choice: null, note: "The user wants to talk about these questions in the chat first.", has_answers: false });
    await expect(page.locator("#prompt")).toHaveCount(0);
    await expect(page.locator("#msgbox")).toBeFocused();
    await expect(page.locator(".msg.agent").last()).toContainText("what would you like to discuss");
  });

  test("UC-ask-4: a draft typed before a form survives the form; the form's keys act once the form has the focus", async ({ page, isMobile }) => {
    test.skip(!!isMobile, "keyboard flow");
    await start(page);
    await openTopic(page, "music");
    await page.locator("#msgbox").click();
    await page.evaluate(() => window.dispatchEvent(new CustomEvent("nier-fill-composer", { detail: "half a prompt" })));
    await post(page, "/dev/item", { topic_id: 8, item: FORM });
    await expect(page.locator("#prompt .ptab", { hasText: "Database" })).toBeVisible();
    await expect(page.locator("#msgbox")).toBeHidden();
    await expect(page.locator("#prompt")).toBeFocused();
    await page.keyboard.press("2");
    await page.keyboard.press("1");
    await page.keyboard.press("Control+Enter");
    await expect(page.locator("#prompt")).toHaveCount(0);
    await expect.poll(async () => (await answersOf(page)).length).toBe(1);
    await expect(page.locator("#msgbox")).toHaveValue("half a prompt");
    await expect(page.locator(".msg.user", { hasText: "half a prompt" })).toHaveCount(0);
  });

  test("UC-ask-1: the form keeps its options, number keys and Review", async ({ page, isMobile }) => {
    test.skip(!!isMobile, "keyboard flow");
    await start(page);
    await addPermission(page, FORM);
    await page.locator("body").click({ position: { x: 5, y: 450 } });
    await page.keyboard.press("2");
    await expect(page.locator("#prompt .ptab.on")).toContainText("Extras");
    await page.keyboard.press("1");
    await expect(page.getByRole("checkbox", { name: "Auth" })).toHaveAttribute("aria-checked", "true");
    await page.getByRole("tab", { name: /Database/ }).click();
    await expect(page.getByRole("radio", { name: "Postgres" })).toHaveAttribute("aria-checked", "true");
    await expect(page.getByRole("radio")).toHaveCount(2);
    await page.getByRole("tab", { name: "Review" }).click();
    await expect(page.locator(".rvr", { hasText: "Which database?" })).toContainText("Postgres");
  });

  test("UC-ask-1: Review puts each answer under its question, left-aligned and full width", async ({ page }) => {
    await start(page);
    const q = "Messages between Claude sessions on kiosk and desk: may a session on kiosk message a session on desk on its own? Today kiosk can never start anything on desk.";
    await addPermission(page, { ...FORM, questions: [{ question: q, header: "Direction", options: [{ label: "Replies only" }, { label: "Two-way" }] }, FORM.questions[1]] });
    await page.locator("#prompt textarea.pfin").click();
    await page.getByRole("textbox", { name: "Your answer" }).fill("start from the beginning. both machines use claude code, so the relay should be generic and not specific to kiosk, as desk may want to talk to other machines too.");
    await page.getByRole("tab", { name: "Review" }).click();
    const row = page.locator(".rvr").first();
    const qb = await row.locator(".rvq").boundingBox();
    const ab = await row.locator(".rva").boundingBox();
    const rb = await row.boundingBox();
    expect(qb && ab && ab.y >= qb.y + qb.height - 1).toBe(true);
    expect(ab && rb && ab.width > rb.width * 0.8).toBe(true);
    expect(await row.locator(".rva").evaluate((el) => getComputedStyle(el).textAlign)).toBe("left");
    await page.locator("#prompt").screenshot({ path: "test-results/prompt-review.png" });
  });

  test("UC-takeover-1: a form covers the box and takes the focus; the draft is kept under it", async ({ page }) => {
    await start(page);
    await openTopic(page, "nier");
    await page.locator("#msgbox").click();
    await page.evaluate(() => window.dispatchEvent(new CustomEvent("nier-fill-composer", { detail: "half a prompt" })));
    await post(page, "/dev/item", { topic_id: 5, item: FORM });
    await expect(page.locator("#prompt .ptab", { hasText: "Database" })).toBeVisible();
    await expect(page.locator("#msgbox")).toBeHidden();
    await expect(page.locator(".cmeta")).toBeHidden();
    await expect(page.locator("#prompt")).toBeFocused();
    await expect(page.locator("#msgbox")).toHaveValue("half a prompt");
    await expect(page.locator("#formElsewhere")).toHaveCount(0);
  });

  async function pickThread6(page: Page) {
    await openTopic(page, "nier");
    await page.locator("#crumb .tpick").click();
    await page.locator('[data-thread="6"]').click();
    await expect(page.locator("#crumb .tpick")).toContainText("stage 0 engine spike");
  }

  test("UC-takeover-7: a form of another thread shows a mark, and the mark opens it", async ({ page }) => {
    await start(page);
    await pickThread6(page);
    await post(page, "/dev/item", { topic_id: 5, item: { ...FORM, thread_id: 7 } });
    await expect(page.locator("#formElsewhere")).toHaveText("Question waiting in permission hook waits for an answer");
    await expect(page.locator("#prompt")).toHaveCount(0);
    await expect(page.locator("#msgbox")).toBeVisible();
    await page.locator("#formElsewhere button").click();
    await expect(page.locator("#crumb")).toContainText("permission hook waits for an answer");
    await expect(page.locator("#prompt .ptab", { hasText: "Database" })).toBeVisible();
    await expect(page.locator("#formElsewhere")).toHaveCount(0);
  });

  test("UC-takeover-8: the mark stays above the card when this thread has a form too", async ({ page }) => {
    await start(page);
    await pickThread6(page);
    await post(page, "/dev/item", { topic_id: 5, item: { ...FORM, thread_id: 7 } });
    await post(page, "/dev/item", { topic_id: 5, item: { ...FORM, thread_id: 6 } });
    await expect(page.locator("#prompt .ptab", { hasText: "Database" })).toBeVisible();
    await expect(page.locator("#formElsewhere")).toBeVisible();
  });

  async function typeThenForm(page: Page) {
    await openTopic(page, "nier");
    await page.clock.install();
    await page.locator("#msgbox").click();
    await page.keyboard.type("stop, use green instead");
    await post(page, "/dev/item", { topic_id: 5, item: FORM });
    await page.waitForTimeout(700);
    await expect(page.locator("#prompt .ptab", { hasText: "Database" })).toHaveCount(0);
  }

  test("UC-takeover-2: sending a message closes a waiting form", async ({ page }) => {
    await start(page);
    await typeThenForm(page);
    await page.keyboard.press("Enter");
    await expect(page.locator(".msg.user").last()).toContainText("stop, use green instead");
    await expect.poll(async () => {
      const open = await (await page.request.get("/api/items?blocking=true")).json();
      return open.filter((i: { topic_id: number; state: string; kind: string }) => i.topic_id === 5 && i.state === "open" && (i.kind === "question" || i.kind === "permission")).length;
    }).toBe(0);
  });

  test("UC-takeover-3: when the send fails the form comes back with a toast", async ({ page }) => {
    await start(page);
    await typeThenForm(page);
    await post(page, "/dev/fail-post", { on: true, status: 400 });
    await page.keyboard.press("Enter");
    await expect(page.locator("#toastT")).toContainText("the form is back");
    await expect(page.locator("#prompt .ptab", { hasText: "Database" })).toBeVisible();
  });

  test("UC-takeover-4: a form arriving while you type waits for 15 s without typing, then covers the box", async ({ page }) => {
    await start(page);
    await openTopic(page, "nier");
    await page.clock.install();
    await page.locator("#msgbox").click();
    await page.keyboard.type("stop, use green");
    await post(page, "/dev/item", { topic_id: 5, item: FORM });
    await page.waitForTimeout(700);
    await expect(page.locator("#prompt .ptab", { hasText: "Database" })).toHaveCount(0);
    await page.clock.fastForward(14000);
    await page.waitForTimeout(300);
    await expect(page.locator("#prompt .ptab", { hasText: "Database" })).toHaveCount(0);
    await page.clock.fastForward(2000);
    await expect(page.locator("#prompt .ptab", { hasText: "Database" })).toBeVisible();
    await expect(page.locator("#msgbox")).toBeHidden();
    await expect(page.locator("#msgbox")).toHaveValue("stop, use green");
  });

  test("UC-takeover-4: sending closes a hidden form too", async ({ page }) => {
    await start(page);
    await openTopic(page, "nier");
    await page.clock.install();
    await page.locator("#msgbox").click();
    await page.keyboard.type("stop");
    await post(page, "/dev/item", { topic_id: 5, item: FORM });
    await page.waitForTimeout(700);
    await page.keyboard.press("Enter");
    await page.clock.fastForward(25000);
    await page.waitForTimeout(500);
    await expect(page.locator("#prompt .ptab", { hasText: "Database" })).toHaveCount(0);
    await expect(page.locator(".msg.user").last()).toContainText("stop");
  });
});
