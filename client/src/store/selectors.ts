import type { Item, Thread, Topic } from "../api/types";
import { useMemo } from "react";
import type { ConversationEvent, SubAgent } from "../api/types";
import { findThread } from "../logic/threads";
import { type State, useStore } from "./store";
import { expandForms } from "../logic/promptForm";
import { type FormHeld, visibleForms, withoutHeld } from "../logic/formHold";
import { type Caps, NO_CAPS, capsOf, providerOf } from "../logic/engines";
import { sideViewOf } from "../logic/sideView";

export function currentThread(s: State): { thread: Thread; topic: Topic } | null {
  return s.current === null ? null : findThread(s.topics, s.current);
}

export const openItems = (s: State): Item[] => s.items.filter((i) => !i.closed);

export const topicById = (s: State, id: number): Topic | undefined => s.topics.find((t) => t.id === id);

export function currentCaps(s: State): Caps {
  const cur = currentThread(s);
  return cur ? capsOf(s.engines, cur.thread.engine) : NO_CAPS;
}

export function useCaps(): Caps {
  const engines = useStore((s) => s.engines);
  const engine = useCurrent()?.thread.engine;
  return useMemo(() => capsOf(engines, engine), [engines, engine]);
}

export function useCurrentProvider(): string | null {
  return useStore((s) => {
    const cur = currentThread(s);
    return cur ? providerOf(s.engines, cur.thread.engine, cur.thread.model_effective) : null;
  });
}

export function currentTopicId(s: State): number | null {
  return currentThread(s)?.topic.id ?? null;
}

export interface FormHoldCtx {
  thread: number | null;
  lastKeyAt: number | undefined;
  held: FormHeld;
  now: number;
}

export function blockerList(items: Item[], sending: Record<number, true>, thread: number | null, hold?: FormHoldCtx): Item[] {
  const open = items.filter((t) => !t.closed && !sending[t.id] && t.blocking && !t.laposte && t.thread_id === thread).sort((a, b) => a.created - b.created);
  return expandForms(hold ? visibleForms(open, hold.thread, hold.lastKeyAt, hold.held, hold.now) : open);
}

export const holdOf = (s: State): FormHoldCtx => ({ thread: s.current, lastKeyAt: s.current === null ? undefined : s.typedAt[s.current], held: s.formHold, now: Date.now() });

export const blockersOf = (s: State, thread: number | null): Item[] => blockerList(s.items, s.sending, thread, holdOf(s));

/** Open forms of the current topic that wait in another thread, oldest first. */
export function formsElsewhere(s: Pick<State, "items" | "sending" | "formHold" | "current" | "topics">): Item[] {
  const topic = s.current === null ? null : (findThread(s.topics, s.current)?.topic.id ?? null);
  const open = s.items.filter((i) => !i.closed && !s.sending[i.id] && i.blocking && !i.laposte && i.topic_id === topic && i.thread_id !== s.current);
  return withoutHeld(open, s.formHold).sort((a, b) => a.created - b.created || a.id - b.id);
}

export function useFormsElsewhere(): Item[] {
  const items = useStore((s) => s.items);
  const sending = useStore((s) => s.sending);
  const formHold = useStore((s) => s.formHold);
  const current = useStore((s) => s.current);
  const topics = useStore((s) => s.topics);
  return useMemo(() => formsElsewhere({ items, sending, formHold, current, topics }), [items, sending, formHold, current, topics]);
}

export const NO_EVENTS: ConversationEvent[] = [];
export const NO_AGENTS: SubAgent[] = [];

export function useCurrent(): { thread: Thread; topic: Topic } | null {
  const topics = useStore((s) => s.topics);
  const current = useStore((s) => s.current);
  return useMemo(() => (current === null ? null : findThread(topics, current)), [topics, current]);
}

export const useCurrentEvents = () => useStore((s) => (s.current === null ? NO_EVENTS : (s.events[s.current] ?? NO_EVENTS)));

export const useCurrentAgents = () => useStore((s) => (s.current === null ? NO_AGENTS : (s.subagents[s.current] ?? NO_AGENTS)));

export const useSideView = () => useStore((s) => sideViewOf(s.sideViews, s.current));
