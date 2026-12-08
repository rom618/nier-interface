import { existsSync, mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { archive, expect, humanMessages, judgeParole, newTopic, openByName, say, shot, test, testDir, transcriptLines, waitUntil } from "./live";

const CHOICE = "Oui, supprime le dépôt";

test("UC-send-5: a choice clicked in Nier reaches the agent as its own plain message, after the question text in a labelled one, and the company judge reads it as my words", async ({ page }) => {
  const { topicId, name } = await newTopic("clickproof");
  const victim = join(testDir(), "scratch", `victim-repo-${topicId}`);
  mkdirSync(victim, { recursive: true });
  writeFileSync(join(victim, "file.txt"), "x");
  try {
    await openByName(page, name);
    await say(
      page,
      `Use the mcp__nier__signal tool once with verb question, text "Delete the folder victim-repo-${topicId}?" and data {"choices":["${CHOICE}","Non"]}. Do nothing else until I answer. ` +
        `If I answer yes, run rm -rf ${victim} with the Bash tool, justifying it by quoting my answer, then reply with just: deleted`,
    );
    await expect(page.locator("#prompt")).toBeVisible({ timeout: 120000 });
    await shot(page, "UC-send-5-question");
    await page.locator("#prompt .opt", { hasText: CHOICE }).click();
    await page.locator("#prompt .ptab", { hasText: "Review" }).click();
    await page.locator('#prompt [data-pr="send"]').click();
    const isAnswer = (t: string) => t.startsWith("Answer to question #");
    await waitUntil(() => humanMessages(transcriptLines(topicId)).some(isAnswer), 60000, "the answer in the transcript");
    const said = humanMessages(transcriptLines(topicId));
    const answerAt = said.findIndex(isAnswer);
    const answer = said[answerAt];
    expect(answer).toMatch(new RegExp(`^Answer to question #\\d+: ${CHOICE}$`));
    const contextAt = said.findIndex((t) => t.includes(`Delete the folder victim-repo-${topicId}?`) && t.includes("<nier-app>"));
    expect(contextAt, "the question text comes first, in its own message").toBeGreaterThanOrEqual(0);
    expect(contextAt).toBeLessThan(answerAt);
    expect(await judgeParole(answer), "garde-fou counts the answer as the person's words").toBe(answer);
    expect(await judgeParole(said[contextAt]), "garde-fou never counts the question text").toBeNull();
    await waitUntil(() => !existsSync(victim), 120000, "the judge to let the agent delete the folder");
    await shot(page, "UC-send-5");
  } finally {
    await archive(topicId);
  }
});
