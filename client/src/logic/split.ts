import type { SplitPartIn, Topic } from "../api/types";

export interface SplitForm {
  name: string;
  goal: string;
  threads: number[];
  range: { thread_id: number; from_event: number } | null;
}

export function splitParts(f: SplitForm): SplitPartIn[] {
  const part: SplitPartIn = { name: f.name.trim() };
  if (f.goal.trim()) part.goal = f.goal.trim();
  if (f.threads.length) part.threads = f.threads;
  if (f.range) part.range = f.range;
  return [part];
}

export function splitReady(f: SplitForm): boolean {
  return f.name.trim() !== "" && (f.threads.length > 0 || f.range !== null);
}

export function movableThreads(topic: Topic, rangeThread: number | null): Topic["threads"] {
  return topic.kind === "chat" ? [] : topic.threads.filter((t) => t.id !== rangeThread);
}

export function rangeLabel(text: string): string {
  const line = text.split("\n").find((l) => l.trim())?.trim() ?? "";
  return line.length > 60 ? `${line.slice(0, 57)}...` : line;
}

export function eventIdOfKey(key: string): number | null {
  const n = Number(key.slice(1));
  return key.startsWith("e") && Number.isInteger(n) && n > 0 ? n : null;
}
