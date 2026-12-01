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
});
