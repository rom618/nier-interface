import { expect, test } from "@playwright/test";
import { openTopic, post, start } from "./helpers";

const SHOTS = "test-results/shots";

test.describe("new topic and new thread entries", () => {
  test.skip(({ isMobile }) => isMobile, "desktop surface");

  test("UC-new-topic-1: typing a name offers New topic first; Enter creates it and opens it", async ({ page }) => {
    await start(page);
    await page.keyboard.press("Control+k");
    await expect(page.locator("#swq")).toBeFocused();
    await expect(page.locator("#swNew")).toHaveText("New topic…");
    await page.locator("#swq").fill("fresh idea");
    const first = page.locator("#swres .swr").first();
    await expect(first.locator("#swNew")).toHaveText("New topic “fresh idea”");
    await expect(first).toHaveClass(/sel/);
    await page.screenshot({ path: `${SHOTS}/switcher-typed-${test.info().project.name}.png` });
    await page.keyboard.press("Enter");
    await expect(page.locator("#newTopicStep")).toBeVisible();
    await expect(page.locator('#enginePick [data-engine="claude-code"]')).toHaveAttribute("aria-checked", "true");
    await page.screenshot({ path: `${SHOTS}/switcher-engine-${test.info().project.name}.png` });
    await page.keyboard.press("Enter");
    await expect(page.locator("#crumb .area").first()).toHaveText("fresh idea");
    await expect(page.locator("#sw")).toHaveCount(0);
  });

  test("UC-new-topic-2: with an exact match the entry goes last", async ({ page }) => {
    await start(page);
    await page.keyboard.press("Control+k");
    await page.locator("#swq").fill("rabbit");
    const rows = page.locator("#swres .swr");
    await expect(rows.last().locator("#swNew")).toBeVisible();
    await expect(rows.first().locator("#swNew")).toHaveCount(0);
    await page.screenshot({ path: `${SHOTS}/switcher-exact-${test.info().project.name}.png` });
  });

  test("UC-new-topic-3: the empty field offers a plain New topic… that asks for the name", async ({ page }) => {
    await start(page);
    await page.keyboard.press("Control+k");
    await page.locator("#swNew").click();
    await expect(page.locator("#swq")).toHaveAttribute("placeholder", "Name the new topic");
    await expect(page.locator("#swq")).toBeFocused();
    await page.keyboard.type("from the empty field");
    await page.keyboard.press("ArrowUp");
    await page.keyboard.press("Enter");
    await page.keyboard.press("Enter");
    await expect(page.locator("#crumb .area").first()).toHaveText("from the empty field");
  });

  test("UC-new-thread-1: New thread is the first entry of the thread menu; Enter creates and opens it, Esc cancels", async ({ page }) => {
    await start(page);
    await openTopic(page, "nier");
    await page.locator(".tpick").click();
    const menu = page.locator(".menu.tlist");
    await expect(menu.locator("button").first()).toHaveText("New thread");
    await page.screenshot({ path: `${SHOTS}/thread-menu-${test.info().project.name}.png` });
    await menu.locator("#newThread").click();
    await expect(page.locator("#newThreadName")).toBeFocused();
    await page.keyboard.press("Escape");
    await expect(page.locator("#newThreadName")).toHaveCount(0);
    await expect(menu.locator("#newThread")).toBeVisible();
    const before = await menu.locator("button[data-thread]").count();
    await menu.locator("#newThread").click();
    await page.keyboard.type("brand new thread");
    await page.screenshot({ path: `${SHOTS}/thread-naming-${test.info().project.name}.png` });
    await page.keyboard.press("Enter");
    await expect(page.locator("#newThreadStep")).toBeVisible();
    await page.keyboard.press("Enter");
    await expect(page.locator(".tpick")).toContainText("brand new thread");
    await page.locator(".tpick").click();
    await expect(page.locator(".menu.tlist button[data-thread]")).toHaveCount(before + 1);
  });

  test("UC-new-thread-2: an area with a single thread still has the menu, so a thread can be added", async ({ page }) => {
    await start(page);
    await openTopic(page, "ciel");
    await page.locator(".tpick").click();
    await expect(page.locator(".menu.tlist button").first()).toHaveText("New thread");
  });

  test("UC-new-thread-3: a task topic has the menu; New thread asks to make it an area, Cancel changes nothing, Confirm then the name creates the thread", async ({ page }) => {
    await start(page);
    await openTopic(page, "kiosk");
    const kind = async () => ((await (await page.request.get("/api/topics")).json()) as { name: string; kind: string }[]).find((t) => t.name === "kiosk")!.kind;
    await page.locator(".tpick").click();
    const menu = page.locator(".menu.tlist");
    await menu.locator("#newThread").click();
    await expect(menu.locator("#newThreadArea")).toContainText("This makes kiosk an area that holds several threads");
    await menu.locator("#newThreadAreaNo").click();
    await expect(menu.locator("#newThread")).toBeVisible();
    expect(await kind()).toBe("task");
    await menu.locator("#newThread").click();
    await menu.locator("#newThreadAreaOk").click();
    await page.keyboard.type("second line");
    await page.keyboard.press("Enter");
    await page.keyboard.press("Enter");
    await expect(page.locator(".tpick")).toContainText("second line");
    await expect.poll(kind).toBe("area");
    await page.locator(".tpick").click();
    await expect(page.locator(".menu.tlist button[data-thread]")).toHaveCount(2);
    await page.keyboard.press("Escape");
    await page.locator(".tpick").click();
    await page.locator("#newThread").click();
    await expect(page.locator("#newThreadArea")).toHaveCount(0);
    await expect(page.locator("#newThreadName")).toBeFocused();
  });

  test("UC-new-topic-4: picking Antigravity tags the new topic and its first thread", async ({ page }) => {
    await start(page);
    await page.keyboard.press("Control+k");
    await page.locator("#swq").fill("gemini work");
    await page.keyboard.press("Enter");
    await page.keyboard.press("ArrowRight");
    await page.keyboard.press("ArrowRight");
    await page.keyboard.press("ArrowRight");
    await expect(page.locator('#enginePick [data-engine="agy"]')).toHaveAttribute("aria-checked", "true");
    await page.keyboard.press("Enter");
    await expect(page.locator("#crumb .area").first()).toHaveText("gemini work");
    await expect(page.locator(".tpick, #crumb").first()).toBeVisible();
    await expect.poll(async () => {
      const topics = (await (await page.request.get("/api/topics")).json()) as { name: string; default_engine: string; threads: { engine: string }[] }[];
      const t = topics.find((x) => x.name === "gemini work");
      return t ? [t.default_engine, t.threads[0].engine] : null;
    }).toEqual(["agy", "agy"]);
    await page.locator("#msgbox").blur();
    await page.keyboard.press("Control+k");
    await page.locator("#swq").fill("gemini");
    await expect(page.locator('#swres [data-open="gemini work"] .tag.eng[data-engine="agy"]')).toBeVisible();
  });

  test("UC-new-topic-4: a digit or a click picks the engine; Back returns to the name", async ({ page }) => {
    await start(page);
    await page.keyboard.press("Control+k");
    await page.locator("#swq").fill("digit pick");
    await page.keyboard.press("Enter");
    await page.keyboard.press("2");
    await expect(page.locator('#enginePick [data-engine="pi"]')).toHaveAttribute("aria-checked", "true");
    await page.locator('#enginePick [data-engine="agy"]').click();
    await expect(page.locator('#enginePick [data-engine="agy"]')).toHaveAttribute("aria-checked", "true");
    await page.locator("#newTopicBack").click();
    await expect(page.locator("#swq")).toHaveValue("digit pick");
  });

  test("UC-new-thread-4: the new thread starts on the topic default; the pick overrides it", async ({ page }) => {
    await start(page);
    await openTopic(page, "nier");
    await page.locator(".tpick").click();
    await page.locator("#newThread").click();
    await page.keyboard.type("on default");
    await page.keyboard.press("Enter");
    await expect(page.locator('#enginePick [data-engine="claude-code"]')).toHaveAttribute("aria-checked", "true");
    await page.keyboard.press("Enter");
    await expect(page.locator(".tpick")).toContainText("on default");
    await page.locator(".tpick").click();
    await page.locator("#newThread").click();
    await page.keyboard.type("on pi");
    await page.keyboard.press("Enter");
    await page.keyboard.press("2");
    await page.screenshot({ path: `${SHOTS}/thread-engine-${test.info().project.name}.png` });
    await page.keyboard.press("Enter");
    await expect(page.locator(".tpick")).toContainText("on pi");
    await expect.poll(async () => {
      const topics = (await (await page.request.get("/api/topics")).json()) as { name: string; threads: { title: string; engine: string }[] }[];
      const t = topics.find((x) => x.name === "nier")!;
      return ["on default", "on pi"].map((n) => t.threads.find((x) => x.title === n)?.engine);
    }).toEqual(["claude-code", "pi"]);
  });

  test("UC-new-topic-5: with a 2 s server delay the topic opens and takes typing at once; the message goes once it exists", async ({ page }) => {
    await start(page);
    await post(page, "/dev/delay", { ms: 2000 });
    await page.keyboard.press("Control+k");
    await page.locator("#swq").fill("slow birth");
    await page.keyboard.press("Enter");
    await page.keyboard.press("Enter");
    const t0 = Date.now();
    await expect(page.locator("#crumb .area").first()).toHaveText("slow birth");
    await expect(page.locator("#sw")).toHaveCount(0);
    const box = page.locator("#msgbox");
    await expect(box).toBeFocused();
    await box.fill("hello early");
    await box.press("Enter");
    expect(Date.now() - t0).toBeLessThan(1500);
    await expect(page.locator(".msg.user .bubble").last()).toHaveText("hello early");
    await expect(page.locator(".msg.user .stamp.sending")).toBeVisible();
    await expect.poll(async () => {
      const topics = (await (await page.request.get("/api/topics")).json()) as { name: string; threads: { id: number }[] }[];
      const t = topics.find((x) => x.name === "slow birth");
      if (!t) return null;
      const ev = (await (await page.request.get(`/api/threads/${t.threads[0].id}/events`)).json()) as { body: { text?: string } }[];
      return ev.some((e) => e.body.text === "hello early");
    }, { timeout: 15000 }).toBe(true);
    await expect(page.locator("#crumb .area").first()).toHaveText("slow birth");
    await post(page, "/dev/delay", { ms: 0 });
  });

  test("UC-new-topic-6: a refused creation removes the placeholder, says why and gives the name back", async ({ page }) => {
    await start(page);
    await page.keyboard.press("Control+k");
    await page.locator("#swq").fill("rabbit");
    await page.locator("#swNew").click();
    await page.keyboard.press("Enter");
    await expect(page.locator("#toastT")).toContainText("Not created");
    await expect(page.locator("#toastT")).toContainText("exists");
    await expect(page.locator("#crumb")).toContainText("rabbit");
    await page.locator("body").click({ position: { x: 5, y: 450 } });
    await page.keyboard.press("Control+k");
    await expect(page.locator("#swq")).toHaveValue("rabbit");
    await expect(page.locator("#swres .swr.pending")).toHaveCount(0);
  });

  test("UC-engine-default-1: changing the topic default leaves existing threads and preselects the next new thread", async ({ page }) => {
    await start(page);
    await openTopic(page, "nier");
    const before = await page.locator(".tpick").innerText();
    await page.locator("#more").click();
    await page.locator('[data-topic-engine="pi"]').click();
    await expect(page.locator('[data-topic-engine="pi"]')).toHaveAttribute("aria-checked", "true");
    await expect(page.locator('[data-engine="claude-code"][role="menuitemradio"]')).toHaveAttribute("aria-checked", "true");
    await page.keyboard.press("Escape");
    await expect(page.locator(".tpick")).toContainText(before.trim());
    await page.locator(".tpick").click();
    await page.locator("#newThread").click();
    await page.keyboard.type("after default");
    await page.keyboard.press("Enter");
    await expect(page.locator('#enginePick [data-engine="pi"]')).toHaveAttribute("aria-checked", "true");
    await page.keyboard.press("Enter");
    await expect(page.locator(".tpick")).toContainText("after default");
    await expect(page.locator('.tag.eng[data-engine="pi"]').first()).toBeVisible();
  });
});
