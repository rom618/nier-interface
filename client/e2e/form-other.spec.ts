import { type Page, expect, test } from "@playwright/test";
import { openTopic, post, start } from "./helpers";

const Q = { question: "Which database?", header: "Database", options: [{ label: "SQLite" }, { label: "Postgres" }] };
const Q2 = { question: "Which extras?", header: "Extras", options: [{ label: "Auth" }, { label: "Logs" }] };

async function open(page: Page) {
  await start(page);
  await openTopic(page, "nier");
  await post(page, "/dev/item", { topic_id: 5, item: { kind: "question", text: "Questions", short: "questions", choices: [], allow_other: true, questions: [Q, Q2] } });
  await expect(page.locator("#prompt .ptab", { hasText: "Database" })).toBeVisible();
}

const field = (page: Page) => page.locator("#prompt textarea.pfin");

test.describe("Other field", () => {
  test("click on Other, then type straight away", async ({ page }) => {
    await open(page);
    await page.locator("#prompt .opt", { hasText: "Other" }).click();
    await expect(field(page)).toBeFocused();
    await page.keyboard.type("MariaDB");
    await expect(field(page)).toHaveValue("MariaDB");
  });

  test.describe("keyboard", () => {
    test.skip(({ isMobile }) => !!isMobile, "keyboard flow");

    test("arrow onto Other, then type straight away", async ({ page }) => {
      await open(page);
      await page.keyboard.press("ArrowDown");
      await page.keyboard.press("ArrowDown");
      await expect(page.locator("#prompt .opt.cur")).toContainText("Other");
      await expect(field(page)).toBeFocused();
      await page.keyboard.type("Oracle");
      await expect(field(page)).toHaveValue("Oracle");
      await page.keyboard.press("Enter");
      await expect(page.locator("#prompt .ptab.on")).toContainText("Extras");
    });

    test("typing from an option jumps to Other with that character", async ({ page }) => {
      await open(page);
      await page.keyboard.type("Redis");
      await expect(page.locator("#prompt .opt.cur")).toContainText("Other");
      await expect(field(page)).toHaveValue("Redis");
      await expect(field(page)).toBeFocused();
    });

    test("Enter on empty Other does not advance; Escape keeps the text", async ({ page }) => {
      await open(page);
      await page.keyboard.press("ArrowUp");
      await page.keyboard.press("ArrowUp");
      await expect(field(page)).toBeFocused();
      await page.keyboard.press("Enter");
      await expect(page.locator("#prompt .ptab.on")).toContainText("Database");
      await page.keyboard.type("abc");
      await page.keyboard.press("Escape");
      await expect(page.locator("#prompt")).toBeFocused();
      await expect(field(page)).toHaveValue("abc");
    });

    test("arrow past Other without typing leaves the question unanswered", async ({ page }) => {
      await open(page);
      await page.keyboard.press("ArrowDown");
      await page.keyboard.press("ArrowDown");
      await page.keyboard.press("ArrowDown");
      await expect(page.locator("#prompt .ptab .okc")).toHaveCount(0);
    });
  });
});

test.describe("a question with no options", () => {
  test("shows only the answer field, and typing counts as answered", async ({ page }) => {
    await start(page);
    await openTopic(page, "nier");
    await post(page, "/dev/item", { topic_id: 5, item: { kind: "question", text: "Which name should it have?", short: "name", choices: [], allow_other: true } });
    const tab = page.locator("#prompt .ptab", { hasText: "Question" });
    await expect(tab).toBeVisible();
    await tab.click();
    await expect(page.locator("#prompt .opt", { hasText: "Other" })).toHaveCount(0);
    await expect(page.locator("#prompt [role=radio]")).toHaveCount(0);
    await expect(field(page)).toBeVisible();
    await field(page).fill("Nina");
    await expect(tab).toContainText("\u2713");
  });
});
