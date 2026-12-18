import { execFileSync } from "node:child_process";
import { cpSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { homedir, tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { recordInterrupt } from "./interrupt";
import { FIXTURES, claudeVersion, recordAll } from "./record";
import { recordKeys } from "./record-keys";
import { changedForms, itemText, keyTableDiff, shouldCheck, type FormFixture, type KeyTable } from "./shape";

const stateFile = (): string => join(process.env.XDG_STATE_HOME ?? join(homedir(), ".local/state"), "nier-forms-check", "checked-version");

function readChecked(): string | null {
  try {
    return readFileSync(stateFile(), "utf8").trim() || null;
  } catch {
    return null;
  }
}

function committedFixtures(): FormFixture[] {
  return readdirSync(FIXTURES)
    .filter((f) => f.endsWith(".json") && f !== "keys.json" && f !== "interrupt.json")
    .map((f) => JSON.parse(readFileSync(join(FIXTURES, f), "utf8")) as FormFixture);
}

function agentKey(): string {
  if (process.env.NIER_AGENT_KEY) return process.env.NIER_AGENT_KEY.trim();
  return readFileSync(join(homedir(), ".config/nier/agent-key"), "utf8").trim();
}

async function openItem(text: string): Promise<void> {
  const base = process.env.NIER_URL ?? "http://127.0.0.1:7340";
  const res = await fetch(`${base}/api/agent/items`, {
    method: "POST",
    headers: { authorization: `Bearer ${agentKey()}`, "content-type": "application/json" },
    body: JSON.stringify({ kind: "check", owner: "agent", topic: process.env.NIER_FORMS_CHECK_TOPIC ?? "nier", text, dry_run: false }),
  });
  if (!res.ok) throw new Error(`the agent route refused the item: ${res.status} ${await res.text()}`);
}

function git(args: string[]): string {
  return execFileSync("git", ["-C", FIXTURES, ...args], { encoding: "utf8" });
}

async function stamp(tmp: string, version: string): Promise<void> {
  if (git(["status", "--porcelain", "--", "."]).trim()) {
    console.log("forms-check: the fixtures have uncommitted changes, not stamping");
    return;
  }
  await recordInterrupt(tmp);
  for (const f of readdirSync(tmp).filter((f) => f.endsWith(".json"))) cpSync(join(tmp, f), join(FIXTURES, f));
  cpSync(join(tmp, "keys", "keys.json"), join(FIXTURES, "keys.json"));
  cpSync(join(tmp, "keys", "tui"), join(FIXTURES, "tui"), { recursive: true });
  if (!git(["status", "--porcelain", "--", "."]).trim()) return;
  git(["add", "--", "."]);
  git(["commit", "-m", `Forms: re-recorded on ${version}, every shape unchanged`, "-m", "Recorded by the daily forms check so the release says which Claude Code version it was checked with.", "-m", "Docs: none (re-recorded fixtures)"]);
  try {
    git(["push", "origin", "HEAD:main"]);
  } catch {
    git(["pull", "--rebase", "origin", "main"]);
    git(["push", "origin", "HEAD:main"]);
  }
  console.log(`forms-check: fixtures stamped with ${version} and pushed`);
}

export async function runCheck(flags: { ifChanged: boolean; openItem: boolean; skipKeys: boolean; stamp: boolean }): Promise<number> {
  const version = claudeVersion();
  const committed = committedFixtures();
  const keysPath = join(FIXTURES, "keys.json");
  const committedKeys = JSON.parse(readFileSync(keysPath, "utf8")) as KeyTable;
  if (flags.ifChanged && !shouldCheck(committedKeys.claude_version, version, readChecked())) {
    console.log(`forms-check: ${version} was already checked or matches the fixtures`);
    return 0;
  }
  const tmp = mkdtempSync(join(tmpdir(), "forms-check-"));
  try {
    const fresh = await recordAll(null, tmp);
    const formChanges = changedForms(committed, fresh);
    let keyChanges: string[] = [];
    if (!flags.skipKeys) {
      const keysTmp = join(tmp, "keys");
      mkdirSync(keysTmp, { recursive: true });
      keyChanges = keyTableDiff(committedKeys, await recordKeys(null, keysTmp));
    }
    for (const c of formChanges) console.log(`CHANGED ${c.name}: ${c.changes.join("; ")}`);
    for (const c of keyChanges) console.log(`CHANGED key ${c}`);
    mkdirSync(join(stateFile(), ".."), { recursive: true });
    writeFileSync(stateFile(), `${version}\n`);
    if (!formChanges.length && !keyChanges.length) {
      console.log(`forms-check: every form and key keeps its shape on ${version}`);
      if (flags.stamp && !flags.skipKeys) await stamp(tmp, version);
      return 0;
    }
    if (flags.openItem) await openItem(itemText(version, formChanges.map((c) => c.name), keyChanges));
    return 1;
  } finally {
    rmSync(tmp, { recursive: true, force: true });
  }
}

if (process.argv[1] && fileURLToPath(import.meta.url) === resolve(process.argv[1])) {
  const has = (f: string) => process.argv.includes(`--${f}`);
  runCheck({ ifChanged: has("if-changed"), openItem: has("open-item"), skipKeys: has("skip-keys"), stamp: has("stamp") })
    .then((code) => process.exit(code))
    .catch((e) => {
      console.error(e);
      process.exit(2);
    });
}

