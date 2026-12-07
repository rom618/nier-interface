import type { ConversationEvent, Item, Topic } from "../api/types";
import { ageStr, minutesSince } from "./format";
import { topicState, waitingSince } from "./threads";

export interface NotifyMemo {
  needs: Set<number>;
  turn: Map<number, number>;
}

export interface Note {
  topic: number;
  title: string;
  body: string;
}

export const emptyMemo = (): NotifyMemo => ({ needs: new Set(), turn: new Map() });

export function dueNotes(
  topics: Topic[],
  items: Item[],
  events: Record<number, ConversationEvent[]>,
  now: number,
  afterMin: number,
  focused: number | null,
  memo: NotifyMemo,
): Note[] {
  const notes: Note[] = [];
  for (const t of topics) {
    if (t.state !== "active") {
      memo.needs.delete(t.id);
      memo.turn.delete(t.id);
      continue;
    }
    const s = topicState(t, items);
    if (!s.needs) memo.needs.delete(t.id);
    else if (!memo.needs.has(t.id)) {
      memo.needs.add(t.id);
      const first = items.filter((i) => i.topic_id === t.id && !i.closed && i.blocking).sort((a, b) => a.created - b.created)[0];
      if (t.id !== focused) notes.push({ topic: t.id, title: `${t.name} needs you`, body: first?.short ?? "" });
    }
    const since = !s.needs && !s.working && s.turn ? waitingSince(t, items, events) : null;
    if (since === null) {
      memo.turn.delete(t.id);
      continue;
    }
    if (now - since < afterMin * 60000 || memo.turn.get(t.id) === since) continue;
    memo.turn.set(t.id, since);
    const line = t.threads.find((x) => x.state === "your-turn")?.last_line ?? "";
    if (t.id !== focused) notes.push({ topic: t.id, title: `${t.name}: reply unread for ${ageStr(minutesSince(since, now))}`, body: line });
  }
  return notes;
}
