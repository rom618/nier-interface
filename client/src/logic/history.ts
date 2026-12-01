import type { ConversationEvent, HistoryEntry } from "../api/types";

export const HISTORY_PAGE = 200;

export function rangeLabel(e: Pick<HistoryEntry, "started" | "ended">): string {
  const day = (ms: number) => new Date(ms).toLocaleDateString(undefined, { month: "short", day: "numeric" });
  const a = day(e.started);
  if (!e.ended) return a;
  const b = day(e.ended);
  return a === b ? a : `${a} to ${b}`;
}

export function entryTitle(e: Pick<HistoryEntry, "title" | "session_id">): string {
  const t = (e.title ?? "").trim();
  return t || `Session ${e.session_id.slice(0, 8)}`;
}

export function msgCount(n: number): string {
  return `${n} message${n === 1 ? "" : "s"}`;
}

export function lastId(events: { id: number }[]): number | undefined {
  return events.length ? events[events.length - 1].id : undefined;
}

export function mergePage(have: ConversationEvent[], page: ConversationEvent[]): ConversationEvent[] {
  const seen = new Set(have.map((e) => e.id));
  return have.concat(page.filter((e) => !seen.has(e.id)));
}

export function pagePath(transcript: number, after: number | undefined, limit = HISTORY_PAGE): string {
  const q = new URLSearchParams({ limit: String(limit) });
  if (after !== undefined) q.set("after", String(after));
  return `/api/transcripts/${transcript}/events?${q}`;
}
