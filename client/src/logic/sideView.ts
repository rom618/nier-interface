export type SideTab = "agents" | "files";

export const SIDE_DEFAULT: SideTab = "agents";

export function parseSideViews(raw: string | null): Record<number, SideTab> {
  try {
    const v = JSON.parse(raw ?? "{}") as Record<string, unknown>;
    const out: Record<number, SideTab> = {};
    for (const [k, t] of Object.entries(v)) if (t === "files") out[Number(k)] = t;
    return out;
  } catch {
    return {};
  }
}

export function sideViewOf(views: Record<number, SideTab>, thread: number | null): SideTab {
  return thread === null ? SIDE_DEFAULT : (views[thread] ?? SIDE_DEFAULT);
}

export function withSideView(views: Record<number, SideTab>, thread: number, tab: SideTab): Record<number, SideTab> {
  const next = { ...views };
  if (tab === SIDE_DEFAULT) delete next[thread];
  else next[thread] = tab;
  return next;
}
