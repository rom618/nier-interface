import { archive, expect, newTopic, openByName, say, shot, test, tmuxCapture, waitTranscript, workerName } from "./live";

const PREFIX = "Command was manually backgrounded by user with ID: ";

const resultText = (l: any): string[] => {
  if (l.type !== "user" || !Array.isArray(l.message?.content)) return [];
  return l.message.content
    .filter((c: any) => c.type === "tool_result")
    .map((c: any) => (typeof c.content === "string" ? c.content : JSON.stringify(c.content)));
};

const hasBackgrounded = (ls: any[]) => ls.some((l) => resultText(l).some((t) => t.includes(PREFIX)));

test("UC-bg-1: Ctrl+B sends a running sleep to the background, the tool shows in background and the agent goes on", async ({ page }) => {
  const { topicId, threadId, name } = await newTopic("bg");
  try {
    await openByName(page, name);
    await say(page, "Say hi in one word.");
    await expect(page.locator(".msg.agent").first()).toBeVisible({ timeout: 120000 });
    await expect(page.locator('[data-act="interrupt"]')).toHaveCount(0, { timeout: 60000 });

    await page.locator("#msgbox").press("Control+b");
    await expect(page.locator("#toastT")).toContainText(/no command is running in the foreground/i, { timeout: 10000 });
    await shot(page, "UC-bg-1-nothing");

    await say(
      page,
      "Run exactly this in the foreground with the Bash tool, no run_in_background, timeout 120000: `echo start; for i in $(seq 1 60); do sleep 1; done; echo end` (a 60 second sleep loop; do not shorten or rewrite it). " +
        "When it returns, or if it was moved to the background, reply with the single word DONE.",
    );
    await waitTranscript(
      topicId,
      (ls) => ls.some((l) => l.type === "assistant" && JSON.stringify(l.message?.content ?? "").includes('"name":"Bash"')),
      120000,
    );
    await expect(page.locator(".tcl li .tnm", { hasText: "Bash" }).first()).toBeVisible({ timeout: 20000 });
    await expect(page.locator(".tcl li .tg .spin").first()).toBeVisible({ timeout: 20000 });
    await shot(page, "UC-bg-1-running");

    await expect.poll(() => tmuxCapture(workerName(threadId)), { timeout: 40000, intervals: [500] }).toMatch(/to run in background/);
    const t0 = Date.now();
    await page.locator("#msgbox").click();
    await page.keyboard.press("Control+b");
    const lines = await waitTranscript(topicId, hasBackgrounded, 10000);
    expect(Date.now() - t0).toBeLessThan(11000);
    expect(hasBackgrounded(lines)).toBe(true);

    await expect(page.locator(".tcl li .tres", { hasText: "in background" }).first()).toBeVisible({ timeout: 15000 });
    await shot(page, "UC-bg-1-backgrounded");

    await waitTranscript(
      topicId,
      (ls) => {
        const i = ls.findIndex((l) => resultText(l).some((t) => t.includes(PREFIX)));
        return (
          i >= 0 &&
          ls.slice(i + 1).some((l) => l.type === "assistant" && JSON.stringify(l.message?.content ?? "").includes('"type":"text"'))
        );
      },
      90000,
    );
    await expect(page.locator(".msg.agent").filter({ hasText: /DONE/i }).first()).toBeVisible({ timeout: 30000 });
    await shot(page, "UC-bg-1");
  } finally {
    await archive(topicId);
  }
});
