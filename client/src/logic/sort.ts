import type { AcceptAllLine, AppliedView, ProposalView, WriteRow } from "../api/types";

export const SORT_ACTIONS = ["area", "thread_of", "task", "archive", "merge_into", "rename"] as const;
export const SESSION_ACTIONS = ["attach_session", "new_topic", "cull"] as const;

export const TITLES: Record<string, string> = {
  area: "Areas",
  thread_of: "Threads of an area",
  task: "Tasks",
  archive: "Archive",
  merge_into: "Merge into",
  rename: "Rename",
  attach_session: "Attach to a topic",
  new_topic: "New topic",
  cull: "Cull",
};

export const NEEDS_TARGET = ["thread_of", "merge_into", "rename", "attach_session", "new_topic"];

export const isSession = (p: ProposalView): boolean => p.subject === "session_group" || (SESSION_ACTIONS as readonly string[]).includes(p.action);

export function groupProposals(list: ProposalView[]): { action: string; items: ProposalView[] }[] {
  const topics = list.filter((p) => !isSession(p));
  return SORT_ACTIONS.map((action) => ({ action, items: topics.filter((p) => p.action === action) })).filter((g) => g.items.length);
}

export function sessionProposals(list: ProposalView[]): ProposalView[] {
  return list.filter(isSession).sort((a, b) => (a.group_key ?? "").localeCompare(b.group_key ?? "") || a.id - b.id);
}

export function sessionCount(p: ProposalView): number | null {
  if (!p.transcript_ids) return null;
  try {
    const v: unknown = JSON.parse(p.transcript_ids);
    return Array.isArray(v) ? v.length : null;
  } catch {
    return null;
  }
}

export function sessionLabel(p: ProposalView): string {
  const n = sessionCount(p);
  return n === null ? "all sessions of the group" : `${n} session${n === 1 ? "" : "s"}`;
}

export function canAccept(action: string, target: string): boolean {
  return !NEEDS_TARGET.includes(action) || target.trim().length > 0;
}

export function actionsFor(p: ProposalView): readonly string[] {
  return isSession(p) ? SESSION_ACTIONS : SORT_ACTIONS;
}

export type Preview = { ok: AcceptAllLine[]; failed: AcceptAllLine[]; later: AcceptAllLine[] };

export function previewLines(lines: AcceptAllLine[]): Preview {
  const created = new Set(lines.filter((l) => l.action === "new_topic" && l.target).map((l) => l.target));
  const failed = lines.filter((l) => l.result.startsWith("failed"));
  const later = failed.filter((l) => l.action === "attach_session" && l.target && created.has(l.target));
  return { ok: lines.filter((l) => !l.result.startsWith("failed")), failed: failed.filter((l) => !later.includes(l)), later };
}

export function canUndo(a: Pick<AppliedView, "undone">): boolean {
  return !a.undone;
}

export function writeUndoId(w: Pick<WriteRow, "applied_id">, undone: ReadonlySet<number> = new Set()): number | null {
  return w.applied_id != null && !undone.has(w.applied_id) ? w.applied_id : null;
}

export function undoneIds(applied: Pick<AppliedView, "id" | "undone">[]): Set<number> {
  return new Set(applied.filter((a) => !canUndo(a)).map((a) => a.id));
}

export function writeFailed(w: Pick<WriteRow, "status">): boolean {
  return w.status >= 400;
}

export function whenLabel(ts: number, now: number): string {
  const d = new Date(ts);
  const time = d.toLocaleTimeString(undefined, { hour: "2-digit", minute: "2-digit" });
  if (d.toDateString() === new Date(now).toDateString()) return time;
  return `${d.toLocaleDateString(undefined, { month: "short", day: "numeric" })} ${time}`;
}
