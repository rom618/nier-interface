import type { Item } from "../api/types";
import type { Picks } from "./outbox";

export interface TriageState {
  queue: number[];
  i: number;
  review: boolean;
}

export function triageItems(items: Item[], currentTopic: number | null): Item[] {
  return items
    .filter((t) => !t.closed && t.blocking && !t.laposte && t.topic_id !== currentTopic && !t.run)
    .sort((a, b) => a.created - b.created);
}

export function startTriage(items: Item[], currentTopic: number | null): TriageState | null {
  const queue = triageItems(items, currentTopic).map((t) => t.id);
  return queue.length ? { queue, i: 0, review: false } : null;
}

export function advance(s: TriageState): TriageState {
  const i = s.i + 1;
  return { ...s, i, review: i >= s.queue.length };
}

export function back(s: TriageState): TriageState {
  if (s.review) return { ...s, review: false, i: Math.max(0, s.queue.length - 1) };
  return { ...s, i: Math.max(0, s.i - 1) };
}

export function pickedCount(s: TriageState, picks: Picks): number {
  return s.queue.filter((id) => picks[id]).length;
}
