import { type Page, expect } from "@playwright/test";

export async function start(page: Page, opts: { clearStorage?: boolean; me?: { read_only?: boolean; mirror?: boolean; as_of?: number | null; host_label?: string | null } } = {}) {
  await page.request.post("/dev/reset");
  if (opts.me) await page.request.post("/dev/me", { data: opts.me });
  if (opts.clearStorage !== false) {
    await page.addInitScript(() => {
      if (!sessionStorage.getItem("seeded")) {
        localStorage.clear();
        sessionStorage.setItem("seeded", "1");
      }
    });
  }
  await page.goto("/");
  await expect(page.locator(".slot[data-topic]").first()).toBeVisible();
  await expect(page.locator("#crumb")).toContainText("rabbit");
  await expect.poll(async () => ((await (await page.request.get("/dev/clients")).json()) as { count: number }).count).toBeGreaterThan(0);
}

export async function openTopic(page: Page, name: string) {
  await page.locator(`.slot[data-topic="${name}"]`).click();
  await expect(page.locator("#crumb .area").first()).toHaveText(name);
}

export async function sendMessage(page: Page, text: string) {
  const box = page.locator("#msgbox");
  await box.click();
  await box.fill(text);
  await box.press("Enter");
}

export const post = (page: Page, path: string, data: unknown) => page.request.post(path, { data });

export function isPhone(page: Page): boolean {
  return (page.viewportSize()?.width ?? 1280) < 768;
}

export async function sideView(page: Page, tab: "agents" | "files") {
  if (isPhone(page)) await page.locator(tab === "files" ? "#filesChip" : "#agChip").click();
  else await page.locator(tab === "files" ? "#tabFiles" : "#tabAgents").click();
}
