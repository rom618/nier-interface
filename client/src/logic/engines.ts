import type { CommandView, EngineView } from "../api/types";
import { clock } from "./meta";
import { tok } from "./format";

export type Caps = ReadonlySet<string>;

export const NO_CAPS: Caps = new Set();

export function enginesMap(list: EngineView[]): Record<string, EngineView> {
  return Object.fromEntries(list.map((e) => [e.name, e]));
}

export function providerOf(engines: Record<string, EngineView>, engine: string | undefined, model: string | null | undefined): string | null {
  if (engine === undefined || !model) return null;
  return engines[engine]?.models.find((m) => m.id === model)?.provider ?? null;
}

export function capsOf(engines: Record<string, EngineView>, engine: string | undefined): Caps {
  const view = engine === undefined ? undefined : engines[engine];
  return view ? new Set(view.capabilities) : NO_CAPS;
}

const COMMAND_CAPS: Record<string, string[]> = {
  btw: ["fork"],
  tasks: ["tasks"],
  compact: ["compact"],
  model: ["models"],
  effort: ["effort"],
  context: ["models", "effort", "statusline"],
  permissions: ["permission_modes", "permission_hold"],
};

export function commandAllowed(name: string, caps: Caps): boolean {
  const need = COMMAND_CAPS[name];
  return !need || need.some((c) => caps.has(c));
}

export function allowedCommands(list: CommandView[], caps: Caps): CommandView[] {
  return list.filter((c) => commandAllowed(c.name, caps));
}

export function metaShown(caps: Caps): boolean {
  return caps.has("models") || caps.has("effort") || caps.has("statusline");
}

export function swapLine(ts: number): string {
  return `Restarted from a summary at ${clock(ts)}`;
}

export function resumeLabel(tokens: number | null): string {
  return tokens === null ? "Resume full context" : `Resume full context (~${tok(tokens)} tokens)`;
}

export function canResume(caps: Caps, sessionId: string | null, markerEngine: string | null | undefined, threadEngine: string | undefined): boolean {
  return caps.has("resume") && !!sessionId && (markerEngine == null || markerEngine === threadEngine);
}

export function lastSwapKey(blocks: { type: string; key: string; kind?: string }[]): string | null {
  for (let i = blocks.length - 1; i >= 0; i--) {
    if (blocks[i].type !== "marker") continue;
    if (blocks[i].kind === "engine") return null;
    if (blocks[i].kind === "swap") return blocks[i].key;
  }
  return null;
}
