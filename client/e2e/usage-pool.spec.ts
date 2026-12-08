import { expect, test } from "@playwright/test";
import { post, start } from "./helpers";

test.describe("pool usage (ccflare)", () => {
  test("UC-accounts-7: the header shows today, the week since Monday in percent and the pool dot, no account names", async ({ page, isMobile }) => {
    test.skip(isMobile, "the usage meter is hidden on the phone");
    await start(page);
    await post(page, "/dev/usage", { model: "pool" });
    await page.reload();
    const meter = page.locator("#upool");
    await expect(meter).toHaveText(/Today\s*38%.*Week\s*115\.0%.*pool/);
    await expect(meter).toHaveAttribute("data-family", "claude");
    await expect(meter).toHaveAttribute("data-status", "green");
    await expect(page.locator("#umeter .ua")).toHaveCount(1);
    await meter.hover();
    await expect(page.locator("#utip .ur")).toHaveText([
      /Today\s*38% of an account · 4\.10 € HT/,
      /This week \(since Monday\)\s*115\.0% of an account · 13\.03 € HT/,
      /Last 7 days\s*210\.0%/,
      /Pool\s*5 of 7 accounts serving · lasts until reset/,
      /Your caps\s*none/,
    ]);
  });

  test("UC-accounts-8: a red pool says why in the tooltip", async ({ page, isMobile }) => {
    test.skip(isMobile, "the usage meter is hidden on the phone");
    await start(page);
    await post(page, "/dev/usage", { model: "pool", claude: { status: "red", why: "your cap weekly is at 92%", caps: [{ name: "weekly", used_pct: 92, resets_at: null }] } });
    await page.reload();
    await expect(page.locator("#upool")).toHaveAttribute("data-status", "red");
    await page.locator("#upool").hover();
    await expect(page.locator("#utipNote")).toHaveText("your cap weekly is at 92%");
    await expect(page.locator("#utip .ur").last()).toHaveText(/Your caps\s*weekly 92% used/);
  });

  test("UC-accounts-9: on the phone the strip shows today and the dot, a tap opens the tooltip", async ({ page, isMobile }) => {
    test.skip(!isMobile, "phone only");
    await start(page);
    await post(page, "/dev/usage", { model: "pool" });
    await page.reload();
    const strip = page.locator("#ustrip.upool");
    await expect(strip).toContainText("38%");
    await expect(strip).toHaveAttribute("data-status", "green");
    await strip.click();
    await expect(page.locator("#utip .ur").first()).toHaveText(/Today\s*38% of an account/);
  });

  test("UC-stats-1: the Stats page shows the week by day, the pool and each topic's cost", async ({ page }) => {
    await start(page);
    await post(page, "/dev/usage", { model: "pool" });
    await page.reload();
    await page.locator("#statsBtn").click();
    await expect(page.locator("#weekCard")).toContainText("115.0%");
    await expect(page.locator("#weekCard")).toContainText("since Monday");
    await expect(page.locator("#dayTable .shead")).toContainText("Last 7 days");
    await expect(page.locator("#dayTable .srow:not(.shead)")).toHaveCount(7);
    await expect(page.locator("#poolCard")).toContainText("5 of 7 accounts serving · lasts until reset");
    await expect(page.locator("#topicTable .srow:not(.shead):not(.outside):not(.total)")).toHaveCount(5);
    await expect(page.locator("#outsideNier .eur")).toHaveText("15.38");
    await page.locator('#famSeg [data-family="codex"]').click();
    await expect(page.locator("#poolCard")).toHaveAttribute("data-status", "amber");
    await expect(page.locator("#poolCard")).toContainText("runs dry around");
  });
});
