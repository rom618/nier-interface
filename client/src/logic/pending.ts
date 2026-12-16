import type { Thread, Topic } from "../api/types";

export function pendingThread(id: number, topic: number, title: string, engine: string, now: number): Thread {
  return {
    id,
    topic_id: topic,
    parent_thread_id: null,
    title: title.trim(),
    base: "active",
    state: "idle",
    last_line: "",
    depth: 0,
    archived: false,
    last_activity: now,
    engine,
    pending: true,
  };
}

export function pendingTopic(id: number, threadId: number, name: string, engine: string, now: number): Topic {
  return {
    id,
    name: name.trim(),
    kind: "task",
    state: "active",
    folder: "",
    perm_mode: "auto",
    goal: "",
    doc_page: "",
    notes: "",
    open_items: 0,
    needs_you: false,
    started: true,
    last_activity: now,
    default_engine: engine,
    pending: true,
    threads: [pendingThread(threadId, id, name, engine, now)],
  };
}

export function withPendingThread(topics: Topic[], topic: number, thread: Thread): Topic[] {
  return topics.map((t) => (t.id === topic ? { ...t, threads: [thread, ...t.threads] } : t));
}

export function keepPending(fresh: Topic[], old: Topic[]): Topic[] {
  const keptTopics = old.filter((t) => t.pending && !fresh.some((f) => f.id === t.id));
  const merged = fresh.map((f) => {
    const extra = (old.find((o) => o.id === f.id)?.threads ?? []).filter((x) => x.pending);
    return extra.length ? { ...f, threads: [...extra, ...f.threads] } : f;
  });
  return [...merged, ...keptTopics];
}

export function settleTopic(topics: Topic[], localTopic: number, made: Topic): Topic[] {
  const stillPending = (topics.find((t) => t.id === made.id)?.threads ?? []).filter((x) => x.pending);
  const next = topics.filter((t) => t.id !== localTopic && t.id !== made.id);
  return [...next, stillPending.length ? { ...made, threads: [...stillPending, ...made.threads] } : made];
}

export function settleThread(topics: Topic[], localThread: number, made: Topic): Topic[] {
  const others = (topics.find((t) => t.id === made.id)?.threads ?? []).filter((x) => x.pending && x.id !== localThread);
  return topics.map((t) => (t.id === made.id ? { ...made, threads: [...others, ...made.threads] } : t));
}

export function dropPending(topics: Topic[], localTopic: number | null, localThread: number): Topic[] {
  return topics.flatMap((t) => {
    if (t.id === localTopic) return [];
    return t.threads.some((x) => x.id === localThread) ? [{ ...t, threads: t.threads.filter((x) => x.id !== localThread) }] : [t];
  });
}

export function rekey<T>(rec: Record<number, T>, from: number, to: number): Record<number, T> {
  if (!(from in rec)) return rec;
  const { [from]: moved, ...rest } = rec;
  return { ...rest, [to]: moved };
}

export function isPendingId(id: number | null): boolean {
  return id !== null && id < 0;
}
