import { expect, test } from "@playwright/test";
import { post, start } from "./helpers";

test.describe("pool usage (ccflare)", () => {
  test("UC-accounts-7: the header shows today, the week since Monday in percent and the pool dot, no account names", async ({ page, isMobile }) => {
    test.skip(isMobile, "the usage meter is hidden on the phone");
    await start(page);
    await post(page, "/dev/usage", { model: "pool" });
    await page.reload();
    const meter = page.locator("#upool");
    await expect(meter).toHaveText(/Today\s*38\.0%.*Week\s*115\.0%.*pool/);
    await expect(meter.locator(".ub i")).toHaveCount(1);
    await expect(meter).toHaveAttribute("data-family", "claude");
    await expect(meter).toHaveAttribute("data-status", "green");
    await expect(page.locator("#umeter .ua")).toHaveCount(1);
    await meter.hover();
    await expect(page.locator("#utip .ur")).toHaveText([
      /Today\s*38\.0% of an account · 4\.10 € HT/,
      /This week \(since Monday\)\s*115\.0% of an account · 13\.03 € HT/,
      /Last 7 days\s*210\.0%/,
      /Pool\s*5 of 7 accounts serving · lasts until reset/,
      /Your caps\s*none/,
    ]);
  });

  test("UC-accounts-8: a red pool says why in the tooltip", async ({ page, isMobile }) => {
    test.skip(isMobile, "the usage meter is hidden on the phone");
    await start(page);
    await post(page, "/dev/usage", { model: "pool", claude: { status: "red", why: "your cap weekly is at 92.0%", caps: [{ name: "weekly", used_pct: 92, resets_at: null }] } });
    await page.reload();
    await expect(page.locator("#upool")).toHaveAttribute("data-status", "red");
    await page.locator("#upool").hover();
    await expect(page.locator("#utipNote")).toHaveText("your cap weekly is at 92.0%");
    await expect(page.locator("#utip .ur").last()).toHaveText(/Your caps\s*weekly 92\.0% used/);
  });

  test("UC-accounts-9: on the phone the strip shows today and the dot, a tap opens the tooltip", async ({ page, isMobile }) => {
    test.skip(!isMobile, "phone only");
    await start(page);
    await post(page, "/dev/usage", { model: "pool" });
    await page.reload();
    const strip = page.locator("#ustrip.upool");
    await expect(strip).toContainText("38.0%");
    await expect(strip).toHaveAttribute("data-status", "green");
    await strip.click();
    await expect(page.locator("#utip .ur").first()).toHaveText(/Today\s*38\.0% of an account/);
  });

  test("UC-stats-1: the Stats page follows the family tab: its days split by topic, the pool, its topics with model bars", async ({ page }) => {
    await start(page);
    await post(page, "/dev/usage", { model: "pool" });
    await page.reload();
    await page.locator("#statsBtn").click();
    await expect(page.locator("#weekCard")).toContainText("115.0%");
    await expect(page.locator("#weekCard")).toContainText("since Monday");
    await expect(page.locator("#weekCard")).toContainText("Today 38.0%");
    await expect(page.locator("#dayTable .shead")).toContainText("Last 7 days");
    await expect(page.locator("#dayTable .dday")).toHaveCount(7);
    await expect(page.locator("#dayTable .dday").last().locator(".dtopics")).toContainText(/roberta 11\.4%.*Outside Nier/);
    await expect(page.locator("#dayTable .dday").nth(3).locator(".dtopics")).toHaveCount(0);
    await expect(page.locator("#poolCard")).toContainText("5 of 7 accounts serving · lasts until reset");
    await expect(page.locator("#topicNote")).toHaveText("Claude, since Monday, 11 conversations");
    const rows = page.locator("#topicTable .srow:not(.shead):not(.outside):not(.total)");
    await expect(rows).toHaveCount(5);
    await expect(rows.first().locator(".split i")).toHaveCount(3);
    await expect(page.locator("#modelLegend")).toHaveText(/Opus.*Sonnet.*Haiku/);
    await expect(page.locator("#outsideNier .num")).toHaveText("86.4");
    await expect(page.locator("#outsideNier .eur")).toHaveText("1.13");
    await expect(page.locator("#topicTable .total .num")).toHaveText("115.0");
    await expect(page.locator("#topicTable .total .eur").first()).toHaveText("13.03");
    await page.locator('#famSeg [data-family="codex"]').click();
    await expect(page.locator("#poolCard")).toHaveAttribute("data-status", "amber");
    await expect(page.locator("#poolCard")).toContainText("runs dry around");
    await expect(rows).toHaveCount(2);
    await expect(page.locator("#topicNote")).toHaveText("Codex, since Monday, 3 conversations");
    await expect(page.locator("#modelLegend")).toHaveText(/gpt-6\.2-astra.*gpt-6\.2-sol/);
    await expect(page.locator("#outsideNier .num")).toHaveText("8.0");
    await expect(page.locator("#outsideNier .eur")).toHaveText("3.55");
    await expect(page.locator("#topicTable .total .num")).toHaveText("34.6");
  });

  test("UC-stats-1: topic rows show plain bars first, then the model split fills in", async ({ page }) => {
    await start(page);
    await post(page, "/dev/usage", { model: "pool", pending: 2 });
    await page.locator("#statsBtn").click();
    const first = page.locator("#topicTable .srow:not(.shead):not(.outside):not(.total)").first();
    await expect(first.locator(".split i")).toHaveCount(1);
    await expect(page.locator("#modelLegend")).toHaveCount(0);
    await expect(first.locator(".split i")).toHaveCount(3, { timeout: 8000 });
    await expect(page.locator("#modelLegend")).toHaveText(/Opus.*Sonnet.*Haiku/);
  });
});
