import type { ConversationEvent, HistoryEntry } from "../api/types";
import { ageStr, minutesSince } from "./format";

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

export function importNotice(e: Pick<HistoryEntry, "import_state" | "last_change">, now: number): string | null {
  if (e.import_state === "merged") return "Its messages are shown under the session that continued it.";
  if (e.import_state !== "settling" && e.import_state !== "queued") return null;
  const when = e.last_change ? ` Last changed ${ageStr(minutesSince(e.last_change, now))} ago.` : "";
  if (e.import_state === "settling") return `Running in a terminal, shown here once it has been quiet for 10 minutes.${when}`;
  return `Not imported yet: it is read on the next scan, every 10 minutes.${when}`;
}
