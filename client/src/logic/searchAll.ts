import type { AllHit, Topic } from "../api/types";
import type { Block } from "./events";
import { fuzzy } from "./keys";

export interface Jump {
  thread: number;
  event: number | null;
  transcript: number | null;
}

export const SEARCH_ALL_MIN = 2;

export function wantsConversationSearch(query: string, topics: Topic[]): boolean {
  const q = query.trim().toLowerCase();
  return q.length >= SEARCH_ALL_MIN && !topics.some((t) => fuzzy(q, t.name) !== null);
}

export function jumpOf(hit: AllHit): Jump | null {
  if (hit.kind === "topic" || hit.thread_id === null) return null;
  return { thread: hit.thread_id, event: hit.event_id, transcript: hit.transcript_id };
}

export function hitPlace(hit: AllHit): string {
  return hit.thread_title && hit.thread_title !== hit.topic_name ? `${hit.topic_name} › ${hit.thread_title}` : hit.topic_name;
}

export function blockKeyOf(blocks: Block[], event: number): string | null {
  for (const b of blocks) {
    if (b.key === `e${event}`) return b.key;
    if (b.type === "agent" && b.ids.includes(event)) return b.key;
  }
  return null;
}
