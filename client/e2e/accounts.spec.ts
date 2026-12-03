import { expect, test } from "@playwright/test";
import { start } from "./helpers";

test.describe("account indicator", () => {
  test("UC-accounts-1: the usage meter lights a dot on the account serving the open conversation", async ({ page, isMobile }) => {
    test.skip(isMobile, "the usage meter is hidden on the phone");
    await page.route("**/api/accounts/threads", (route) =>
      route.fulfill({ json: Array.from({ length: 20 }, (_, i) => ({ thread_id: i + 1, account: "Rom Ciel", last_at: Date.now() })) }),
    );
    await start(page);
    const on = page.locator("#umeter .ua", { hasText: "Rom Ciel" });
    await expect(on).toHaveAttribute("data-active", "true");
    await expect(page.locator("#umeter .ua[data-active=true]")).toHaveCount(1);
    await expect(page.locator("#umeter .ua[data-active=false]").first()).toBeVisible();
  });

  test("UC-accounts-2: no account known lights no dot", async ({ page, isMobile }) => {
    test.skip(isMobile, "the usage meter is hidden on the phone");
    await page.route("**/api/accounts/threads", (route) => route.fulfill({ json: [] }));
    await start(page);
    await expect(page.locator("#umeter .ua[data-active=true]")).toHaveCount(0);
  });

  const rows = (extra: Record<string, unknown>) =>
    Array.from({ length: 20 }, (_, i) => ({ thread_id: i + 1, account: "Rom Ciel", last_at: Date.now(), ...extra }));

  test("UC-accounts-3: the account whose prompt cache is warm is framed, with how long is left", async ({ page, isMobile }) => {
    test.skip(isMobile, "the usage meter is hidden on the phone");
    await page.route("**/api/accounts/threads", (route) => route.fulfill({ json: rows({}) }));
    await start(page);
    const ciel = page.locator("#umeter .ua", { hasText: "Rom Ciel" });
    await expect(ciel).toHaveAttribute("data-warm", "true");
    await ciel.hover();
    await expect(page.locator("#utipNote")).toHaveText(/^cache warm on Rom Ciel, about \d min left$/);
    await expect(page.locator("#umeter .ua[data-warm=true]")).toHaveCount(1);
    await page.screenshot({ path: "test-results/header-warm.png", clip: { x: 0, y: 0, width: 1440, height: 64 } });
  });

  test("UC-accounts-4: a cold cache frames no account", async ({ page, isMobile }) => {
    test.skip(isMobile, "the usage meter is hidden on the phone");
    await page.route("**/api/accounts/threads", (route) => route.fulfill({ json: rows({}) }));
    await start(page);
    await expect(page.locator("#umeter .ua[data-warm=true]")).toHaveCount(1);
    for (let thread_id = 1; thread_id <= 20; thread_id++) await page.request.post("/dev/meta", { data: { thread_id, meta: { cache_warm: false } } });
    await expect(page.locator("#umeter .ua[data-warm=true]")).toHaveCount(0);
    await expect(page.locator("#umeter .ua[data-active=true]")).toHaveCount(1);
    await page.locator("#umeter .ua[data-active=true]").hover();
    await expect(page.locator("#utipNote")).toHaveText("cache cold");
    await page.screenshot({ path: "test-results/header-cold.png", clip: { x: 0, y: 0, width: 1440, height: 64 } });
  });

  test("UC-accounts-5: the next account is marked when the next message goes elsewhere, with the reason", async ({ page, isMobile }) => {
    test.skip(isMobile, "the usage meter is hidden on the phone");
    await page.route("**/api/accounts/threads", (route) => route.fulfill({ json: rows({ next: "Rom", reason: "current_limited" }) }));
    await start(page);
    const rom = page.locator("#umeter .ua", { hasText: "Rom" }).filter({ hasNotText: "Rom Ciel" });
    await expect(rom).toHaveAttribute("data-next", "true");
    await rom.hover();
    await expect(page.locator("#utipNote")).toHaveText("Rom Ciel is at its limit: next message goes to Rom, cache starts cold");
    await expect(page.locator("#umeter .ua[data-next=true]")).toHaveCount(1);
    await page.screenshot({ path: "test-results/header-next.png", clip: { x: 0, y: 0, width: 1440, height: 64 } });
  });

  test("UC-accounts-6: nothing extra is shown when the next account is the current one", async ({ page, isMobile }) => {
    test.skip(isMobile, "the usage meter is hidden on the phone");
    await page.route("**/api/accounts/threads", (route) => route.fulfill({ json: rows({ next: "Rom Ciel", reason: "sticky" }) }));
    await start(page);
    await expect(page.locator("#umeter .ua[data-active=true]")).toHaveCount(1);
    await expect(page.locator("#umeter .ua[data-next=true]")).toHaveCount(0);
  });
});
