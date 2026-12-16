import { execFileSync } from "node:child_process";
import { mkdirSync } from "node:fs";
import { homedir } from "node:os";
import { join } from "node:path";

export const TMUX_KEYS: Record<string, string> = {
  ArrowDown: "Down",
  ArrowUp: "Up",
  ArrowLeft: "Left",
  ArrowRight: "Right",
  Enter: "Enter",
  Escape: "Escape",
  Tab: "Tab",
  "Shift+Tab": "BTab",
  " ": "Space",
};

export interface Parsed {
  open: boolean;
  cursor: number | null;
  checked: number[];
  tabs: string | null;
  body: string;
  lines: string[];
}

export function parsePane(pane: string): Parsed {
  const lines = pane.split("\n").map((l) => l.trimEnd());
  const start = Math.max(0, lines.map((l, i) => (/^─{20,}$/.test(l.trim()) ? i : -1)).filter((i) => i >= 0).slice(-1)[0] ?? 0);
  const dialog = lines.slice(start);
  const cursorLine = dialog.find((l) => /^\s*❯\s+\d+\./.test(l));
  const checked = dialog.flatMap((l) => {
    const m = l.match(/^\s*(?:❯\s+)?(\d+)\.\s+\[✔\]/);
    return m ? [Number(m[1])] : [];
  });
  const tabs = dialog.find((l) => /^\s*Ask\s{2}/.test(l)) ?? null;
  return {
    open: dialog.some((l) => /esc to cancel/.test(l)),
    cursor: cursorLine ? Number(cursorLine.match(/❯\s+(\d+)\./)![1]) : null,
    checked,
    tabs,
    body: dialog.filter((l) => l.trim() && !/^[─╌▔]+$/.test(l.trim())).join("\n"),
    lines: dialog,
  };
}

export class Term {
  readonly dir: string;
  constructor(
    readonly root: string,
    readonly cwd: string,
    readonly mode: "default" | "plan",
  ) {
    this.dir = join(root, "tmux");
    mkdirSync(this.dir, { recursive: true, mode: 0o700 });
    mkdirSync(cwd, { recursive: true });
  }

  private tmux(args: string[]): string {
    return execFileSync("tmux", ["-L", "forms-rec", ...args], { env: { ...process.env, TMUX_TMPDIR: this.dir }, encoding: "utf8", stdio: ["ignore", "pipe", "ignore"] });
  }

  async start(): Promise<void> {
    try {
      this.tmux(["kill-server"]);
    } catch {
      /* none running */
    }
    const bin = join(homedir(), ".local/bin");
    this.tmux([
      "new-session", "-d", "-x", "120", "-y", "45", "-c", this.cwd,
      `env -i HOME=${homedir()} PATH=${bin}:/usr/local/bin:/usr/bin TERM=xterm-256color claude --model haiku --permission-mode ${this.mode} --setting-sources project`,
    ]);
    await this.until((p) => /trust this folder|esc to interrupt|\? for shortcuts|shift\+tab/.test(p), 40000, "claude start");
    if (/trust this folder/.test(this.pane())) {
      this.tmux(["send-keys", "-t", "0", "Up", "Enter"]);
      await this.until((p) => !/trust this folder/.test(p) && /\? for shortcuts|shift\+tab|manual mode|plan mode/.test(p), 30000, "after trust");
    }
  }

  pane(): string {
    return this.tmux(["capture-pane", "-p", "-t", "0"]);
  }

  async until(pred: (pane: string) => boolean, ms: number, what: string): Promise<string> {
    const end = Date.now() + ms;
    let p = "";
    while (Date.now() < end) {
      p = this.pane();
      if (pred(p)) return p;
      await new Promise((r) => setTimeout(r, 400));
    }
    throw new Error(`timed out waiting for ${what}; last pane:\n${p}`);
  }

  async say(text: string): Promise<void> {
    this.tmux(["send-keys", "-t", "0", "C-u"]);
    this.tmux(["send-keys", "-t", "0", "-l", text]);
    await new Promise((r) => setTimeout(r, 400));
    this.tmux(["send-keys", "-t", "0", "Enter"]);
  }

  async press(key: string): Promise<string> {
    const k = TMUX_KEYS[key];
    if (k) this.tmux(["send-keys", "-t", "0", k]);
    else this.tmux(["send-keys", "-t", "0", "-l", key]);
    await new Promise((r) => setTimeout(r, 700));
    let last = this.pane();
    for (let i = 0; i < 12; i++) {
      await new Promise((r) => setTimeout(r, 350));
      const now = this.pane();
      if (now === last) return now;
      last = now;
    }
    return last;
  }

  async idle(): Promise<void> {
    await new Promise((r) => setTimeout(r, 2500));
    await this.until((p) => !/esc to interrupt/.test(p) && !parsePane(p).open, 90000, "idle");
  }

  stop(): void {
    try {
      this.tmux(["kill-server"]);
    } catch {
      /* already gone */
    }
  }
}
