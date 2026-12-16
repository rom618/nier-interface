import { spawnSync } from "node:child_process";
import { existsSync } from "node:fs";
import { homedir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const HEALTH = `http://127.0.0.1:${process.env.NIER_TEST_PORT ?? "7349"}/api/health`;

async function healthy(): Promise<boolean> {
  try {
    const r = await fetch(HEALTH, { signal: AbortSignal.timeout(2000) });
    return r.ok;
  } catch {
    return false;
  }
}

export default async function globalSetup() {
  const root = resolve(dirname(fileURLToPath(import.meta.url)), "../..");
  const dir = process.env.NIER_TEST_DIR ?? join(homedir(), ".cache/nier-test");
  const bin = process.env.NIER_BIN ?? join(root, "target/release/nier");
  if (!existsSync(bin)) {
    throw new Error(`live e2e needs a release build: run "cargo build --release -p nier" in ${root} (missing ${bin})`);
  }
  if (!existsSync(join(dir, "state/test-token"))) {
    throw new Error(`no test token in ${dir}/state: run "deploy/test-instance.sh trust" once`);
  }
  if (await healthy()) return;
  const r = spawnSync(join(root, "deploy/test-instance.sh"), ["start"], { cwd: root, stdio: "inherit" });
  if (r.status !== 0) throw new Error("deploy/test-instance.sh start failed");
  const until = Date.now() + 20000;
  while (Date.now() < until) {
    if (await healthy()) return;
    await new Promise((res) => setTimeout(res, 500));
  }
  throw new Error(`the test instance did not answer ${HEALTH} within 20 s`);
}
