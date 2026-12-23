import type { SubAgent } from "../api/types";
import { fmtS } from "./format";

export function elapsedOf(a: SubAgent, now: number): number {
  return ((a.ended ?? now) - a.started) / 1000;
}

export function activeOf(a: SubAgent, now: number): number {
  const open = a.state === "running" && a.active_until != null ? Math.max(0, now - a.active_until) : 0;
  return (a.active_ms + open) / 1000;
}

export function agentTimeTitle(a: SubAgent, now: number): string {
  const turns = `${a.turns} turn${a.turns === 1 ? "" : "s"}`;
  return [
    `Started ${fmtS((now - a.started) / 1000)} ago`,
    `Active ${fmtS(activeOf(a, now))} over ${turns}, elapsed ${fmtS(elapsedOf(a, now))}`,
    ...(a.last_active ? [`Last activity ${fmtS((now - a.last_active) / 1000)} ago`] : []),
  ].join("\n");
}
