import type { Item, Thread, Topic } from "../api/types";

export interface FlatThread {
  thread: Thread;
  depth: number;
}

export function flat(topic: Topic): FlatThread[] {
  const out: FlatThread[] = [];
  const walk = (parent: number | null, depth: number) => {
    for (const th of topic.threads.filter((t) => t.parent_thread_id === parent)) {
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
}

export function topicState(topic: Topic, items: Item[]): TopicState {
  const needs =
    topic.threads.some((t) => t.state === "needs-you") ||
    items.some((i) => i.topic_id === topic.id && !i.closed && i.blocking);
  return {
    needs,
    working: topic.threads.some((t) => t.state === "working"),
    turn: topic.threads.some((t) => t.state === "your-turn"),
  };
}

export type Group = "needs" | "working" | "recent" | "paused" | "done" | "archive";

export function groupOf(topic: Topic, items: Item[]): Group {
  if (topic.state === "paused") return "paused";
  if (topic.state === "done") return "done";
  if (topic.state === "archived") return "archive";
  const s = topicState(topic, items);
  return s.needs ? "needs" : s.working ? "working" : "recent";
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
  return nd ? nd.thread.id : null;
}

export function markLabel(m: Mark): string {
  return m === "needs" ? "blocked on you" : m === "working" ? "working" : m === "turn" ? "your turn" : "idle";
}
