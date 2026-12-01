import { expect, test } from "@playwright/test";
import { start } from "./helpers";

test.describe("account indicator", () => {
  test("UC-accounts-1: a conversation shows the account it is tied to, matching the usage chips", async ({ page, isMobile }) => {
    await page.route("**/api/accounts/threads", (route) =>
      route.fulfill({ json: Array.from({ length: 20 }, (_, i) => ({ thread_id: i + 1, account: "Rom Ciel", last_at: Date.now() })) }),
    );
    await start(page);
    const mark = page.locator("#crumb .acct");
    await expect(mark).toHaveText("RC");
    await expect(mark).toHaveAttribute("title", "Served by Rom Ciel");
    await expect(mark).toHaveAttribute("data-acct", "1");
    if (!isMobile) await expect(page.locator("#umeter .acct", { hasText: "RC" })).toHaveAttribute("data-acct", "1");
    await page.keyboard.press("Control+k");
    await expect(page.locator("#swres .swr .acct").first()).toHaveText("RC");
  });

  test("UC-accounts-2: no account known shows no indicator", async ({ page }) => {
    await page.route("**/api/accounts/threads", (route) => route.fulfill({ json: [] }));
    await start(page);
    await expect(page.locator("#crumb .acct")).toHaveCount(0);
  });
});
