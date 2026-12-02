import { expect, test } from "@playwright/test";
import { openTopic, start } from "./helpers";

test.describe("reader", () => {
  test("UC-reader-1: the logo opens the reader with sections and a page, Back returns", async ({ page }) => {
    await start(page);
    await page.locator("#brand").click();
    await expect(page.locator("#v-reader")).toBeVisible();
    await expect(page.locator('[data-section="rules"]')).toBeVisible();
    await expect(page.locator('[data-section="guidelines"] .rs').first()).toHaveText("How code is written.");
    await expect(page.locator('[data-section="skills"] .rs')).toHaveText("Reviews issues.");
    await expect(page.locator('[data-section="tools"]')).toBeVisible();
    await expect(page.locator("#readerLog")).toContainText("docs: update nier");
    await page.locator('.rrow[data-path="AGENTS.md"]').click();
    await expect(page.locator("#readerDoc")).toContainText("Rules for every agent");
    await expect(page.locator("#readerPath")).toHaveText("nier/AGENTS.md");
    await page.locator("#readerBack").click();
    await expect(page.locator("#v-reader")).toHaveCount(0);
    await expect(page.locator("#crumb")).toContainText("roberta");
  });

  test("UC-reader-2: relative links open in place and links leaving the repo do not", async ({ page }) => {
    await start(page);
    await page.locator("#brand").click();
    await page.locator('.rrow[data-path="AGENTS.md"]').click();
    await page.locator('#readerDoc a.mdpage:has-text("the guidelines")').click();
    await expect(page.locator("#readerPath")).toHaveText("nier/guidelines/README.md");
    await expect(page.locator('#readerDoc a:has-text("outside repo")')).toHaveCount(0);
    await page.locator('#readerDoc a.mdpage:has-text("the rules")').click();
    await expect(page.locator("#readerPath")).toHaveText("nier/AGENTS.md");
  });

  test("UC-reader-3: the docs repos list topics with status and search the full text", async ({ page }) => {
    await start(page);
    await page.locator("#brand").click();
    await page.locator('.seg [data-repo="overseer"]').click();
    const row = page.locator('.rrow[data-path="topics/nier-interface.md"]');
    await expect(row).toContainText("Nier, live on mikaela");
    await expect(row.locator(".rstat")).toHaveText("active");
    await page.locator("#readerSearch").fill("zanzibar");
    await expect(page.locator("#readerHits .rrow")).toHaveCount(1);
    await page.locator("#readerHits .rrow").click();
    await expect(page.locator("#readerPath")).toHaveText("overseer/topics/nier-interface/design.md");
    await page.locator('#readerDoc a.mdpage:has-text("the topic")').click();
    await expect(page.locator("#readerPath")).toHaveText("overseer/topics/nier-interface.md");
  });

  test("UC-reader-4: the docs button of a topic opens its doc page, Files stays a tab", async ({ page }) => {
    await start(page);
    await openTopic(page, "nier");
    await expect(page.locator("#filesChip")).toBeVisible();
    await page.locator("#docChip").click();
    await expect(page.locator("#readerPath")).toHaveText("overseer/topics/nier-interface.md");
    await expect(page.locator("#readerDoc")).toContainText("Nier interface");
    await page.locator("#readerBack").click();
    await expect(page.locator("#crumb .area").first()).toHaveText("nier");
    await page.locator("#filesChip").click();
    await expect(page.locator("#filesPanel")).toBeVisible();
  });

  test("UC-reader-5: Ask to change this opens Chat with a draft naming the file", async ({ page }) => {
    await start(page);
    await page.locator("#brand").click();
    await page.locator('.rrow[data-path="guidelines/coding.md"]').click();
    await page.locator("#askChange").click();
    await expect(page.locator("#crumb .area").first()).toHaveText("Chat");
    await expect(page.locator("#msgbox")).toHaveValue(/nier\/guidelines\/coding\.md/);
    const sent = await (await page.request.get("/api/threads/9/events")).json();
    expect(JSON.stringify(sent)).not.toContain("coding.md");
  });

  test("UC-reader-6: Refresh reports the outcome and reloads", async ({ page }) => {
    await start(page);
    await page.locator("#brand").click();
    await page.locator("#readerRefresh").click();
    await expect(page.locator("#readerNote")).toHaveText("Already up to date");
  });

  test("UC-reader-7: the 9s repo lists its topics and opens a page", async ({ page }) => {
    await start(page);
    await page.locator("#brand").click();
    await page.locator('.seg [data-repo="9s"]').click();
    await page.locator('.rrow[data-path="topics/app.md"]').click();
    await expect(page.locator("#readerDoc")).toContainText("A personal app");
  });
});
