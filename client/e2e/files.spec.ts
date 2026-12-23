import { type Page, expect, test } from "@playwright/test";
import { sideView, start } from "./helpers";

async function openFiles(page: Page) {
  await sideView(page, "files");
  await expect(page.locator("#filesPanel")).toBeVisible();
}

async function drop(page: Page, name: string, text: string) {
  const dt = await page.evaluateHandle(
    ([n, t]) => {
      const d = new DataTransfer();
      d.items.add(new File([t], n, { type: "text/plain" }));
      return d;
    },
    [name, text],
  );
  await page.locator("#fileDrop").dispatchEvent("drop", { dataTransfer: dt });
}

const names = (page: Page, dir: string) => page.locator(`#filesPanel [data-dir="${dir}"] .fr .frn`);

test.describe("topic files", () => {
  test("UC-files-9: the Files tab lists outputs newest first and in/ with a drop zone", async ({ page }) => {
    await start(page);
    await openFiles(page);
    await expect(names(page, "outputs")).toHaveText(["dump.log", "notes.md", "report.html", "chart.png", "data.bin"]);
    await expect(page.locator('#filesPanel [data-path="scratch-out/dump.log"] .nbk')).toHaveText("not backed up");
    const cut = await names(page, "outputs").first().evaluate((el) => el.scrollWidth > el.clientWidth);
    expect(cut, "the name next to \"not backed up\" is shown in full").toBe(false);
    await expect(page.locator('#filesPanel [data-path="out/notes.md"] .nbk')).toHaveCount(0);
    await expect(names(page, "in")).toHaveText(["brief.txt"]);
    await expect(page.locator("#fileDrop")).toContainText("Drop files here");
    await expect(page.locator('#filesPanel [data-dir="work"]')).toHaveCount(0);
  });

  test("UC-files-9: dropping a file on the panel puts it in in/", async ({ page }) => {
    await start(page);
    await openFiles(page);
    await drop(page, "dropped.txt", "hello");
    await expect(names(page, "in")).toContainText(["dropped.txt"]);
    const list = await (await page.request.get("/api/topics/1/folder?dir=in")).json();
    expect(list.map((f: { path: string }) => f.path)).toContain("in/dropped.txt");
    const raw = await page.request.get("/api/topics/1/folder/raw?path=in/dropped.txt");
    expect(await raw.text()).toBe("hello");
  });

  test("UC-files-9: the file picker uploads, and a name that exists asks before replacing", async ({ page }) => {
    await start(page);
    await openFiles(page);
    await page.locator("#filePick").setInputFiles({ name: "brief.txt", mimeType: "text/plain", buffer: Buffer.from("new text") });
    await expect(page.locator(".fconf")).toContainText("brief.txt exists");
    expect(await (await page.request.get("/api/topics/1/folder/raw?path=in/brief.txt")).text()).toBe("keep the backup nightly");
    await page.locator('.fconf [data-act="replace"]').click();
    await expect(page.locator(".fconf")).toHaveCount(0);
    expect(await (await page.request.get("/api/topics/1/folder/raw?path=in/brief.txt")).text()).toBe("new text");
  });

  test("UC-files-9: an out/ html file opens in a sandboxed preview that runs its script without reaching Nier", async ({ page }) => {
    await start(page);
    await openFiles(page);
    await page.locator('#filesPanel [data-path="out/report.html"] .frn').click();
    const frame = page.locator("#filePreview iframe");
    await expect(frame).toHaveAttribute("sandbox", "allow-scripts");
    await expect(frame).toHaveAttribute("src", /^\/preview\/[0-9a-f]{64}$/);
    await expect(page.frameLocator("#filePreview iframe").locator("h1")).toHaveText("Backup report");
    await expect(page.frameLocator("#filePreview iframe").locator("body")).toContainText("Last night's run succeeded");
    await expect(page.frameLocator("#filePreview iframe").locator("#drawn")).toHaveText("Drawn by its script");
    expect(await page.frameLocator("#filePreview iframe").locator("body").evaluate(() => { try { return String(window.parent.document); } catch { return "blocked"; } })).toBe("blocked");
    await page.locator('[data-act="close-preview"]').click();
    await expect(page.locator("#fprev")).toHaveCount(0);
  });

  test("UC-files-9: an in-page link scrolls the preview and the frame never loads Nier", async ({ page, baseURL }) => {
    await start(page);
    await openFiles(page);
    const loaded: string[] = [];
    page.on("framenavigated", (f) => {
      if (f !== page.mainFrame()) loaded.push(f.url());
    });
    await page.locator('#filesPanel [data-path="out/report.html"] .frn').click();
    const src = await page.locator("#filePreview iframe").getAttribute("src");
    const inner = page.frameLocator("#filePreview iframe");
    await expect(inner.locator("#drawn")).toHaveText("Drawn by its script");
    const frame = page.frames().find((f) => f !== page.mainFrame())!;
    expect(frame.url()).toBe(`${baseURL}${src}`);
    expect(await frame.evaluate(() => window.scrollY)).toBe(0);
    await inner.locator("#jump").click();
    await expect.poll(() => frame.url()).toBe(`${baseURL}${src}#far`);
    await expect.poll(() => frame.evaluate(() => window.scrollY)).toBeGreaterThan(1000);
    await expect(inner.locator("#far")).toHaveText("Far section");
    await expect(inner.locator("#root")).toHaveCount(0);
    expect(loaded.every((u) => u.startsWith(`${baseURL}/preview/`))).toBe(true);
    expect(loaded.length).toBeGreaterThan(0);
    expect((await page.request.get(src!)).status()).toBe(404);
  });

  test("UC-files-9: Ctrl+click on an external link in the preview still opens it in a new tab", async ({ page, context }) => {
    await context.route("https://example.com/**", (r) => r.fulfill({ contentType: "text/html", body: "<title>Example</title>" }));
    await start(page);
    await openFiles(page);
    await page.locator('#filesPanel [data-path="out/report.html"] .frn').click();
    const inner = page.frameLocator("#filePreview iframe");
    await expect(inner.locator("#drawn")).toHaveText("Drawn by its script");
    const opened = context.waitForEvent("page");
    await inner.locator("#ext").click({ modifiers: ["Control"] });
    const tab = await opened;
    await expect.poll(() => tab.url()).toBe("https://example.com/");
    expect(page.frames().find((f) => f !== page.mainFrame())!.url()).toMatch(/\/preview\/[0-9a-f]{64}$/);
  });

  test("UC-files-9: markdown and images preview, Open on desktop reports a missing display", async ({ page }) => {
    await start(page);
    await openFiles(page);
    await page.locator('#filesPanel [data-path="out/notes.md"] .frn').click();
    await expect(page.locator("#filePreview h2")).toHaveText("Findings");
    await expect(page.locator("#filePreview li").first()).toContainText("timer fires at 02:00");
    await page.locator('[data-act="close-preview"]').click();
    await page.locator('#filesPanel [data-path="out/chart.png"] .frn').click();
    await expect(page.locator("#filePreview img")).toBeVisible();
    await expect.poll(() => page.locator("#filePreview img").evaluate((i: HTMLImageElement) => i.naturalWidth)).toBeGreaterThan(0);
    await page.locator('[data-act="open-desktop"]').click();
    await expect(page.locator("#toast")).not.toContainText("No display");
    await page.locator('[data-act="close-preview"]').click();
    await page.locator('#filesPanel [data-path="out/data.bin"] .frn').click();
    await expect(page.locator("#toastT")).toHaveText("No display on the Nier machine");
  });

  test("UC-files-9: work/ stays folded until opened", async ({ page }) => {
    await start(page);
    await openFiles(page);
    await expect(page.locator(".fwork")).not.toHaveAttribute("open", "");
    await page.locator(".fwork summary").click();
    await expect(names(page, "work")).toHaveText(["scratch.txt"]);
  });

  test("UC-files-9: Topic info saves goal, docs page and notes, and rejects a bad docs page", async ({ page }) => {
    await start(page);
    await page.locator("#more").click();
    await page.locator("#topicInfo").click();
    await page.locator("#infoGoal").fill("Keep backups running every night");
    await page.locator("#infoDoc").fill("not-a-page");
    await page.locator("#infoNotes").fill("# Notes\n\n- one");
    await page.locator("#infoSave").click();
    await expect(page.locator("#info")).toContainText("doc_page");
    await page.locator("#infoDoc").fill("infra/topics/rabbit.md");
    await page.locator("#infoPreview").click();
    await expect(page.locator("#info .md h2")).toHaveText("Notes");
    await page.locator("#infoSave").click();
    await expect(page.locator("#info")).toHaveCount(0);
    const topics = await (await page.request.get("/api/topics")).json();
    const t = topics.find((x: { id: number }) => x.id === 1);
    expect(t.goal).toBe("Keep backups running every night");
    expect(t.doc_page).toBe("infra/topics/rabbit.md");
    expect(t.notes).toContain("- one");
    await page.locator("#more").click();
    await page.locator("#topicInfo").click();
    await expect(page.locator("#infoGoal")).toHaveValue("Keep backups running every night");
  });
});
