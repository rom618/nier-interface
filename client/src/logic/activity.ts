import type { Activity } from "../api/types";

export const CATCH_UP_TITLE = "Nier is reading what the agent did while it restarted";

export function catchUpText(a: Activity): string | null {
  const c = a.catch_up;
  if (!c) return null;
  const pct = c.total > 0 ? ` ${Math.min(100, Math.floor((c.done * 100) / c.total))}%` : "";
  return `${a.verb}\u2026${pct}`;
}
