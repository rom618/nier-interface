import type { Item } from "../api/types";

export interface WalkEntry {
  item: number;
  topic: number;
  thread: number;
  seen: boolean;
}

export interface WalkState {
  queue: WalkEntry[];
  i: number;
  from: number | null;
}

const waits = (t: Item) => !t.closed && t.blocking && !t.laposte && !t.run && t.state !== "selected";

const oldestFirst = (a: Item, b: Item) => a.created - b.created || a.id - b.id;

export function walkQueue(items: Item[], currentTopic: number | null): WalkEntry[] {
  const threads = new Set<number>();
  return items
    .filter((t) => waits(t) && t.topic_id !== currentTopic && t.thread_id > 0)
    .sort(oldestFirst)
    .flatMap((t) => {
      if (threads.has(t.thread_id)) return [];
      threads.add(t.thread_id);
      return [{ item: t.id, topic: t.topic_id, thread: t.thread_id, seen: false }];
    });
}

export function waitingIn(items: Item[], entry: WalkEntry): Item | undefined {
  return items.filter((t) => t.thread_id === entry.thread && waits(t)).sort(oldestFirst)[0];
}

export function walkTo(walk: WalkState, i: number): WalkState {
  return { ...walk, i, queue: walk.queue.map((e, j) => (j === i ? { ...e, seen: true } : e)) };
}

export function startWalk(items: Item[], currentTopic: number | null, from: number | null): WalkState | null {
  const queue = walkQueue(items, currentTopic);
  return queue.length ? walkTo({ queue, i: 0, from }, 0) : null;
}

/** An entry answered elsewhere before it was reached is skipped. */
export function walkNext(walk: WalkState, items: Item[], dir: 1 | -1): number | null {
  for (let i = walk.i + dir; i >= 0 && i < walk.queue.length; i += dir) {
    if (walk.queue[i].seen || waitingIn(items, walk.queue[i])) return i;
  }
  return null;
}
