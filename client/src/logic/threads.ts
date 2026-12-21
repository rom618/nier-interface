import type { ConversationEvent, Item, Thread, ThreadState, Topic, WorkerState } from "../api/types";

export interface FlatThread {
  thread: Thread;
  depth: number;
}

export function byActivity(threads: Thread[]): Thread[] {
  return threads.slice().sort((a, b) => b.last_activity - a.last_activity || a.id - b.id);
}

export const VISIBLE_KINDS: ConversationEvent["kind"][] = ["user_text", "assistant_text", "chip"];

export function touchThread(topics: Topic[], ev: ConversationEvent): Topic[] {
  if (ev.id <= 0 || !VISIBLE_KINDS.includes(ev.kind)) return topics;
  const topic = topics.find((t) => t.threads.some((x) => x.id === ev.thread_id && x.last_activity < ev.ts));
  if (!topic) return topics;
  const threads = byActivity(topic.threads.map((x) => (x.id === ev.thread_id ? { ...x, last_activity: ev.ts } : x)));
  return topics.map((t) => (t === topic ? { ...t, threads } : t));
}

export function flat(topic: Topic, archived = false): FlatThread[] {
  const shown = topic.threads.filter((t) => t.archived === archived);
  const ids = new Set(shown.map((t) => t.id));
  const out: FlatThread[] = [];
  const walk = (parent: number | null, depth: number) => {
    for (const th of shown.filter((t) => (parent === null ? t.parent_thread_id === null || !ids.has(t.parent_thread_id) : t.parent_thread_id === parent))) {
      out.push({ thread: th, depth });
      walk(th.id, depth + 1);
    }
  };
  walk(null, 0);
  return out;
}

export interface TopicState {
  needs: boolean;
  working: boolean;
  turn: boolean;
  background: number;
}

export function topicState(topic: Topic, items: Item[]): TopicState {
  const needs =
    topic.threads.some((t) => t.state === "needs-you") ||
    items.some((i) => i.topic_id === topic.id && !i.closed && i.blocking);
  return {
    needs,
    working: topic.threads.some((t) => t.state === "working"),
    turn: turnThread(topic) !== null,
    background: topic.threads.filter((t) => !t.archived && t.state !== "working").reduce((n, t) => n + (t.bg ?? 0), 0),
  };
}

export type Group = "needs" | "turn" | "working" | "recent" | "paused" | "done" | "archive";

export function groupOf(topic: Topic, items: Item[]): Group {
  if (topic.state === "archived") return "archive";
  if (topic.state === "done") return "done";
  if (topic.state === "paused" || (topic.threads.length > 0 && topic.threads.every((t) => t.base === "paused"))) return "paused";
  if (topic.threads.length > 0 && topic.threads.every((t) => t.base === "done")) return "done";
  const s = topicState(topic, items);
  return s.needs ? "needs" : s.working || (!s.turn && s.background > 0) ? "working" : s.turn ? "turn" : "recent";
}

export type Mark = "needs" | "working" | "turn" | "none";

export function markOf(s: TopicState): Mark {
  return s.needs ? "needs" : s.working ? "working" : s.turn ? "turn" : "none";
}

export function findThread(topics: Topic[], id: number): { thread: Thread; topic: Topic } | null {
  for (const topic of topics) {
    const thread = topic.threads.find((t) => t.id === id);
    if (thread) return { thread, topic };
  }
  return null;
}

export function defaultThread(topic: Topic, last: number | undefined): number | null {
  if (last !== undefined && topic.threads.some((t) => t.id === last)) return last;
  const f = flat(topic);
  const nd = f.find((x) => x.thread.state === "needs-you") ?? f[0];
  return nd ? nd.thread.id : (topic.threads[0]?.id ?? null);
}

export function turnThread(topic: Topic): number | null {
  const mine = topic.threads.filter((t) => t.state === "your-turn" && !t.archived).sort((a, b) => a.last_activity - b.last_activity || a.id - b.id);
  return mine[0]?.id ?? null;
}

function lastReplyTs(list: ConversationEvent[] | undefined): number | null {
  if (!list) return null;
  for (let i = list.length - 1; i >= 0; i--) if (list[i].id > 0 && list[i].role === "assistant") return list[i].ts;
  return null;
}

export function waitingSince(topic: Topic, items: Item[], events: Record<number, ConversationEvent[]>): number | null {
  const s = topicState(topic, items);
  if (s.needs) {
    const created = items.filter((i) => i.topic_id === topic.id && !i.closed && i.blocking).map((i) => i.created);
    return created.length ? Math.min(...created) : null;
  }
  if (s.working || !s.turn) return null;
  const times = topic.threads.filter((t) => t.state === "your-turn" && !t.archived).map((t) => lastReplyTs(events[t.id]) ?? topic.last_activity).filter((t) => t > 0);
  return times.length ? Math.min(...times) : null;
}

export function byWaiting(list: Topic[], items: Item[], events: Record<number, ConversationEvent[]>): Topic[] {
  const since = new Map(list.map((t) => [t.id, waitingSince(t, items, events) ?? Infinity]));
  return list.slice().sort((a, b) => since.get(a.id)! - since.get(b.id)! || a.name.localeCompare(b.name));
}

export function topicSubtitle(topic: Topic, last: number | undefined): string {
  const id = defaultThread(topic, last);
  const title = topic.threads.find((t) => t.id === id)?.title.trim() ?? "";
  return title && title !== topic.name ? title : topic.goal.trim();
}

export function markLabel(m: Mark, bg = 0): string {
  if (m === "needs") return "blocked on you";
  if (m === "working") return "working";
  if (m === "turn") return bg > 0 ? `your turn, ${bg} in background` : "your turn";
  return bg > 0 ? "in background" : "idle";
}

export function deriveThreadState(
  thread: Thread,
  topicItems: Item[],
  workers: Record<number, WorkerState>,
  turn: Record<number, boolean>,
): ThreadState {
  if (thread.base !== "active") return thread.base;
  if (topicItems.some((i) => i.thread_id === thread.id && !i.closed && i.blocking)) return "needs-you";
  if (workers[thread.id] === "working") return "working";
  return turn[thread.id] ? "your-turn" : "idle";
}

export function deriveStates(
  topics: Topic[],
  items: Item[],
  workers: Record<number, WorkerState>,
  turn: Record<number, boolean>,
  bg: Record<number, number>,
): Topic[] {
  let changed = false;
  const next = topics.map((topic) => {
    const own = items.filter((i) => i.topic_id === topic.id);
    let tChanged = false;
    const threads = topic.threads.map((th) => {
      const state = deriveThreadState(th, own, workers, turn);
      const n = bg[th.id] ?? 0;
      if (state === th.state && n === (th.bg ?? 0)) return th;
      tChanged = true;
      return { ...th, state, bg: n };
    });
    if (!tChanged) return topic;
    changed = true;
    return { ...topic, threads };
  });
  return changed ? next : topics;
}

export function workerTurnUpdate(
  prev: WorkerState | undefined,
  next: WorkerState,
  turn: Record<number, boolean>,
  thread: number,
): Record<number, boolean> {
  if (prev !== "working" && next === "working" && turn[thread]) return { ...turn, [thread]: false };
  return turn;
}

export interface WaitTarget {
  key: string;
  topic: number;
  thread: number;
  item: number | null;
  created: number;
}

/** What waits on the person in a topic, oldest first: open blocking items not answered yet, then threads marked needs-you without one. */
export function waitTargets(topic: Topic, items: Item[], picks: Record<number, unknown>): WaitTarget[] {
  const open = items.filter((i) => i.topic_id === topic.id && !i.closed && i.blocking && !picks[i.id]).sort((a, b) => a.created - b.created || a.id - b.id);
  const out: WaitTarget[] = open.map((i) => ({ key: `i${i.id}`, topic: topic.id, thread: i.thread_id, item: i.id, created: i.created }));
  const covered = new Set(open.map((i) => i.thread_id));
  const rest = topic.threads.filter((t) => t.state === "needs-you" && !covered.has(t.id)).sort((a, b) => a.last_activity - b.last_activity || a.id - b.id);
  return out.concat(rest.map((t) => ({ key: `t${t.id}`, topic: topic.id, thread: t.id, item: null, created: t.last_activity })));
}

/** The oldest target, or the one after the last opened while its thread is still on screen. */
export function nextWait(targets: WaitTarget[], last: string | null, current: number | null): WaitTarget | null {
  if (!targets.length) return null;
  const i = targets.findIndex((t) => t.key === last);
  return i >= 0 && targets[i].thread === current ? targets[(i + 1) % targets.length] : targets[0];
}
