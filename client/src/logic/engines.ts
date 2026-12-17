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

export const DEFAULT_ENGINE = "claude-code";

export function engineLabel(engines: Record<string, EngineView>, engine: string): string {
  return engines[engine]?.label ?? engine;
}

export function isAuto(engines: Record<string, EngineView>, engine: string): boolean {
  const view = engines[engine];
  return !!view && !view.capabilities.includes("permission_hold");
}

export function autoNotice(label: string): string {
  return `${label} runs in Auto: nothing checks its commands, neither Nier nor the permission judge.`;
}

export function engineBadge(engines: Record<string, EngineView>, thread: { engine: string; model_effective?: string | null; effort_effective?: string | null }): { label: string; title: string } | null {
  if (thread.engine === DEFAULT_ENGINE) return null;
  const label = engineLabel(engines, thread.engine);
  return { label, title: [label, thread.model_effective, thread.effort_effective].filter((x) => !!x).join(" \u00b7 ") };
}

export function engineTags(topic: { threads: { engine: string }[] }, engines: Record<string, EngineView>): { name: string; label: string }[] {
  const names = [...new Set(topic.threads.map((x) => x.engine))].filter((n) => n !== DEFAULT_ENGINE);
  return names.map((name) => ({ name, label: engineLabel(engines, name) }));
}

export function capsOf(engines: Record<string, EngineView>, engine: string | undefined): Caps {
  const view = engine === undefined ? undefined : engines[engine];
  return view ? new Set(view.capabilities) : NO_CAPS;
}

const COMMAND_CAPS: Record<string, string[]> = {
  btw: ["fork"],
  tasks: ["tasks"],
  agents: ["background"],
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
    if (blocks[i].kind === "engine" || blocks[i].kind === "resume" || blocks[i].kind === "moved") return null;
    if (blocks[i].kind === "swap") return blocks[i].key;
  }
  return null;
}

export interface Pickable {
  name: string;
  label: string;
  auto: boolean;
  disabled: boolean;
  reason: string;
}

export function pickable(engines: Record<string, EngineView>): Pickable[] {
  return Object.values(engines).map((e) => {
    const disabled = !!e.models_error && e.models.length === 0;
    return { name: e.name, label: e.label, auto: isAuto(engines, e.name), disabled, reason: disabled ? (e.models_error ?? "") : "" };
  });
}

export function initialEngine(list: Pickable[], preferred: string | null | undefined): string {
  const ok = (name: string | null | undefined) => list.some((p) => p.name === name && !p.disabled);
  if (ok(preferred)) return preferred as string;
  if (ok(DEFAULT_ENGINE)) return DEFAULT_ENGINE;
  return list.find((p) => !p.disabled)?.name ?? DEFAULT_ENGINE;
}

export function stepEngine(list: Pickable[], current: string, delta: 1 | -1): string {
  const usable = list.filter((p) => !p.disabled || p.name === current);
  const at = usable.findIndex((p) => p.name === current);
  if (!usable.length) return current;
  const next = usable[(Math.max(at, 0) + delta + usable.length) % usable.length];
  return next.disabled ? current : next.name;
}

export function engineAtDigit(list: Pickable[], digit: string): string | null {
  const p = list[Number(digit) - 1];
  return p && !p.disabled ? p.name : null;
}
