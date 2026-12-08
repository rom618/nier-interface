import { existsSync, mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { archive, expect, newTopic, openByName, say, shot, test, testDir, textOf, transcriptLines, waitUntil } from "./live";

const CHOICE = "Oui, supprime le dépôt";

test("UC-send-5: a choice clicked in Nier is pasted as my own words only, and the agent acts on it with the company judge on", async ({ page }) => {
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
    await waitUntil(() => textOfLines(topicId).some(isAnswer), 60000, "the pasted answer");
    const pasted = unwrap(textOfLines(topicId).find(isAnswer)!);
    expect(pasted).toContain(CHOICE);
    const typed = pasted.split("<nier-app>")[0];
    expect(typed).not.toContain("Delete the folder");
    expect(pasted).toContain(`Delete the folder victim-repo-${topicId}?`);
    await waitUntil(() => !existsSync(victim), 120000, "the judge to let the agent delete the folder");
    await shot(page, "UC-send-5");
  } finally {
    await archive(topicId);
  }
});

const unwrap = (t: string) => t.replace(/^<pasted_content id="[0-9a-f]+">\n/, "").replace(/\n<\/pasted_content id="[0-9a-f]+">$/, "");

const isAnswer = (t: string) => unwrap(t).startsWith("Answer to question #");

function textOfLines(topicId: number): string[] {
  return transcriptLines(topicId).flatMap((l) => {
    if (l.type === "user" && !l.isMeta) return [textOf(l)];
    if (l.type === "attachment" && l.attachment?.type === "queued_command") return [typeof l.attachment.prompt === "string" ? l.attachment.prompt : JSON.stringify(l.attachment.prompt ?? "")];
    return [];
  });
}
