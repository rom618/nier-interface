import { chmodSync, existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { testDir } from "../live";
import { FIXTURES, claudeVersion } from "./record";
import { Term } from "./tui";

const HOOK = `#!/bin/bash
dir="$(dirname "$0")"
echo x >> "$dir/invocations"
while [ ! -f "$dir/decision.json" ]; do sleep 0.05; done
cat "$dir/decision.json"
rm -f "$dir/decision.json"
touch "$dir/delivered"
`;

const PROMPT = "Use the Bash tool to run exactly this command: touch first.txt . If that is refused, use the Bash tool to run exactly this command: touch second.txt . Then reply with just: done";
const PASTE = "Stop. Do not run any command. Reply with just the word PINEAPPLE.";

const count = (dir: string): number => (existsSync(join(dir, "invocations")) ? readFileSync(join(dir, "invocations"), "utf8").split("\n").filter(Boolean).length : 0);

async function variant(name: string, interrupt: boolean): Promise<Record<string, unknown>> {
  const dir = join(testDir(), "forms-rec-int", name);
  rmSync(dir, { recursive: true, force: true });
  mkdirSync(join(dir, ".claude"), { recursive: true });
  const hook = join(dir, "hook.sh");
  writeFileSync(hook, HOOK);
  chmodSync(hook, 0o755);
  writeFileSync(join(dir, ".claude/settings.json"), JSON.stringify({ hooks: { PermissionRequest: [{ matcher: "*", hooks: [{ type: "command", command: hook, timeout: 600 }] }] } }));
  const t = new Term(join(testDir(), "forms-rec-int-tui", name), dir, "default");
  try {
    await t.start();
    await t.say(PROMPT);
    const until = Date.now() + 90000;
    while (count(dir) < 1 && Date.now() < until) await new Promise((r) => setTimeout(r, 300));
    if (count(dir) < 1) throw new Error(`${name}: the hook was never asked`);
    const decision: Record<string, unknown> = { behavior: "deny", message: "The person wrote a message instead of answering this form. Read it next, before anything else; ask again only if it still applies." };
    if (interrupt) decision.interrupt = true;
    writeFileSync(join(dir, "decision.json"), JSON.stringify({ hookSpecificOutput: { hookEventName: "PermissionRequest", decision } }));
    while (!existsSync(join(dir, "delivered"))) await new Promise((r) => setTimeout(r, 20));
    await t.say(PASTE);
    const end = Date.now() + 60000;
    let pane = "";
    while (Date.now() < end) {
      pane = t.pane();
      if (count(dir) >= 2 || /PINEAPPLE\s*$/m.test(pane.split(PASTE).join("")) && !/esc to interrupt/.test(pane)) break;
      await new Promise((r) => setTimeout(r, 500));
    }
    const askedAgain = count(dir);
    const replied = /PINEAPPLE/.test(pane.split(PASTE).join(""));
    return { deny_interrupt: interrupt, hook_invocations: askedAgain, acted_before_reading_the_paste: askedAgain >= 2, replied_pineapple: replied };
  } finally {
    t.stop();
  }
}

export async function recordInterrupt(outDir: string): Promise<Record<string, unknown>> {
  const result = { claude_version: claudeVersion(), prompt: PROMPT, paste: PASTE, plain_deny: await variant("plain", false), deny_with_interrupt: await variant("interrupt", true) };
  mkdirSync(outDir, { recursive: true });
  writeFileSync(join(outDir, "interrupt.json"), JSON.stringify(result, null, 2) + "\n");
  return result;
}

if (process.argv[1] && fileURLToPath(import.meta.url) === resolve(process.argv[1])) {
  const arg = process.argv.find((a) => a.startsWith("--out="))?.slice(6);
  recordInterrupt(arg ?? FIXTURES)
    .then((r) => console.log(JSON.stringify(r, null, 2)))
    .catch((e) => {
      console.error(e);
      process.exit(1);
    });
}

