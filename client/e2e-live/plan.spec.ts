import { existsSync } from "node:fs";
import { join } from "node:path";
import { api, archive, expect, newTopic, openByName, say, shot, test, testDir, tmuxCapture, transcriptLines, waitUntil, workerName } from "./live";

const PLAN = "Plan in two short steps how to create a file plan.txt containing hi, then present the plan for my approval.";

function toolResultsOf(lines: any[], toolUseIds: Set<string>): string[] {
  return lines.flatMap((l) => (l.type === "user" && Array.isArray(l.message?.content) ? l.message.content : [])).filter((c: any) => c?.type === "tool_result" && toolUseIds.has(c.tool_use_id)).map((c: any) => (typeof c.content === "string" ? c.content : JSON.stringify(c.content)));
}

function exitPlanIds(lines: any[]): Set<string> {
  const ids = new Set<string>();
  for (const l of lines) {
    if (l.type !== "assistant" || !Array.isArray(l.message?.content)) continue;
    for (const c of l.message.content) if (c?.type === "tool_use" && c.name === "ExitPlanMode") ids.add(c.id);
  }
  return ids;
}

test("UC-forms-plan: approving a plan in Nier closes Claude Code's own dialog and the agent goes on working", async ({ page }) => {
  const { topicId, threadId, name } = await newTopic("plan");
  try {
    const mode = await api("POST", `/api/threads/${threadId}/mode`, { mode: "plan" });
    expect(mode.status).toBe(200);
    await openByName(page, name);
    await say(page, PLAN);
    await expect(page.locator("#prompt")).toBeVisible({ timeout: 180000 });
    const choices = page.locator("#prompt .opt:not(.chat)");
    await expect(choices.filter({ hasText: "Yes, and use auto mode" })).toHaveCount(1);
    await expect(choices.filter({ hasText: "Yes, manually approve edits" })).toHaveCount(1);
    await expect(choices.filter({ hasText: "Tell Claude what to change" })).toHaveCount(1);
    await shot(page, "UC-forms-plan-card");
    const session = workerName();
    await waitUntil(() => tmuxCapture(session).includes("Would you like to proceed?"), 30000, "Claude Code's own plan dialog on the pane");
    await page.locator("#prompt .opt", { hasText: "Yes, and use auto mode" }).click();
    const send = page.locator('#prompt [data-pr="send"]');
    if (await send.isVisible().catch(() => false)) await send.click();
    await waitUntil(() => !tmuxCapture(session).includes("Would you like to proceed?"), 30000, "the plan dialog to close without a key typed in the pane");
    await waitUntil(() => existsSync(join(testDir(), "topics", String(topicId), "plan.txt")) || existsSync(join(testDir(), "topics", String(topicId), "out", "plan.txt")), 120000, "plan.txt written by the agent after the approval");
    const lines = transcriptLines(topicId);
    const results = toolResultsOf(lines, exitPlanIds(lines)).join("\n");
    expect(results).toContain("User has approved your plan");
    await shot(page, "UC-forms-plan");
  } finally {
    await archive(topicId);
  }
});
