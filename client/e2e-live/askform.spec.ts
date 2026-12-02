import { archive, expect, newTopic, openByName, say, shot, test, waitTranscript } from "./live";

const ASK =
  "Use the AskUserQuestion tool to ask me two questions, each with exactly these options. " +
  "Question 1 (header Color): options Red and Blue. Question 2 (header Shape): options Circle and Square. " +
  "After I answer, repeat my two answers in one sentence.";

async function run(page: any, uc: string) {
  const { topicId, name } = await newTopic("ask");
  try {
    await openByName(page, name);
    await say(page, ASK);
    await expect(page.locator("#prompt")).toBeVisible({ timeout: 120000 });
    const tabs = page.locator("#prompt .ptab");
    await expect(tabs).toHaveCount(3);
    await expect(tabs.nth(0)).toContainText("Color");
    await expect(tabs.nth(1)).toContainText("Shape");
    await expect(tabs.nth(2)).toContainText("Review");
    const opts = page.locator("#prompt .opt:not(.chat)");
    await expect(opts).toHaveCount(3);
    await expect(opts.nth(0)).toContainText("Red");
    await expect(opts.nth(1)).toContainText("Blue");
    await expect(opts.nth(2)).toContainText("Other");
    await expect(page.locator("#prompt .opt.chat")).toContainText("Chat about this");
    await shot(page, `${uc}-form`);
    await page.locator("#prompt .opt", { hasText: "Blue" }).click();
    await tabs.nth(1).click();
    await expect(page.locator("#prompt .opt:not(.chat)").nth(0)).toContainText("Circle");
    await page.locator("#prompt .opt", { hasText: "Square" }).click();
    await tabs.nth(2).click();
    await shot(page, `${uc}-review`);
    await page.locator('#prompt [data-pr="send"]').click();
    const lines = await waitTranscript(
      topicId,
      (ls) => JSON.stringify(ls.filter((l) => l.type === "user")).match(/tool_result/) !== null && hasBoth(ls),
      60000,
    );
    expect(hasBoth(lines)).toBe(true);
    const reply = page.locator(".msg.agent").filter({ hasText: "Blue" }).filter({ hasText: "Square" });
    await expect(reply.first()).toBeVisible({ timeout: 90000 });
    await shot(page, uc);
  } finally {
    await archive(topicId);
  }
}

function hasBoth(lines: any[]): boolean {
  return lines.some((l) => {
    if (l.type !== "user") return false;
    const s = JSON.stringify(l.message?.content ?? "");
    return s.includes("tool_result") && s.includes("Blue") && s.includes("Square");
  });
}

test("UC-ask-1: AskUserQuestion shows as a real form with tabs and options and the chosen answers reach Claude Code", async ({ page }) => {
  await run(page, "UC-ask-1");
});

test("UC-ask-1b @phone: AskUserQuestion form works at phone width", async ({ page }) => {
  await run(page, "UC-ask-1b");
});
