import {
  type ChangeOut,
  type Topic,
  type SplitOut,
  type SplitPartIn,
  type InfoPatch,
  type Thread,
} from "../../api/types";
import { initialEngine, pickable } from "../../logic/engines";
import { type ThreadAccounts, type ThreadRoutes } from "../../logic/accounts";
import { defaultThread, findThread, nextWait, waitTargets } from "../../logic/threads";
import * as api from "../../api/client";
import { drafts } from "../../logic/drafts";
import { isChatTopic, needsArea } from "../../logic/topics";
import {
  dropPending,
  pendingThread,
  pendingTopic,
  rekey,
  settleThread,
  settleTopic,
  withPendingThread,
} from "../../logic/pending";
import { currentThread } from "../selectors";
import { rt } from "../runtime";
import { getState, saveLocal, set } from "../store";
import { fail, focusComposer, openThread, openWait, saveLastThreads, toast } from "./nav";
import { showApplied } from "./stats";
import { placeTopic, unpinSlot } from "./slots";
import { loadTopics, refresh } from "./stream";

export interface TopicsSlice {
  topics: Topic[];
  threadAccounts: ThreadAccounts;
  threadRoutes: ThreadRoutes;
  move: MoveSheet | null;
  split: SplitSheet | null;
  retryName: { kind: "topic" | "thread"; name: string } | null;
}

export function topicsInitial(): TopicsSlice {
  return {
    topics: [],
    threadAccounts: {},
    threadRoutes: {},
    move: null,
    split: null,
    retryName: null,
  };
}

export interface MoveSheet {
  thread: number;
  topicId: number;
  topicName: string;
  out: ChangeOut;
}

export interface SplitSheet {
  topic: number;
  range: { thread_id: number; from_event: number; label: string } | null;
}

function upsertTopicThread(thread: Thread) {
  set((s) => ({
    topics: s.topics.map((t) =>
      t.id === thread.topic_id
        ? {
            ...t,
            threads: t.threads.some((x) => x.id === thread.id)
              ? t.threads.map((x) => (x.id === thread.id ? { ...x, base: thread.base, state: thread.base === "active" ? x.state : thread.base } : x))
              : t.threads.concat(thread),
          }
        : t,
    ),
  }));
}

export async function togglePause() {
  const cur = currentThread(getState());
  if (!cur) return;
  try {
    const th = cur.thread.base === "paused" ? await api.resumeThread(cur.thread.id) : await api.pauseThread(cur.thread.id);
    upsertTopicThread(th);
  } catch (e) {
    toast(`Could not change the thread: ${fail(e)}`);
  }
}

export async function toggleArchive() {
  const cur = currentThread(getState());
  if (!cur) return;
  try {
    const topic = cur.topic.state === "archived" ? await api.unarchiveTopic(cur.topic.id) : await api.archiveTopic(cur.topic.id);
    set((st) => ({ topics: st.topics.map((t) => (t.id === topic.id ? { ...topic, threads: t.threads.map((x) => ({ ...x, base: topic.threads.find((y) => y.id === x.id)?.base ?? x.base })) } : t)) }));
    const i = getState().slots.indexOf(topic.id);
    if (topic.state === "archived" && i >= 0) await unpinSlot(i);
  } catch (e) {
    toast(`Could not archive: ${fail(e)}`);
  }
}

export async function toggleDone() {
  const s = getState();
  const cur = currentThread(s);
  if (!cur) return;
  const reopening = cur.thread.base === "done";
  try {
    const th = reopening ? await api.resumeThread(cur.thread.id) : await api.doneThread(cur.thread.id);
    upsertTopicThread(th);
    const allDone = !reopening && cur.topic.threads.every((t) => t.id === cur.thread.id || t.base === "done");
    set((st) => ({ topics: st.topics.map((t) => (t.id === cur.topic.id ? { ...t, state: allDone ? "done" : "active" } : t)) }));
    if (allDone) {
      const i = getState().slots.indexOf(cur.topic.id);
      if (i >= 0) await unpinSlot(i);
    }
  } catch (e) {
    toast(`Could not change state: ${fail(e)}`);
  }
}

export async function saveTopicInfo(topic: number, patch: InfoPatch): Promise<string | null> {
  try {
    const t = await api.patchTopic(topic, patch);
    set((st) => ({ topics: st.topics.map((x) => (x.id === topic ? { ...x, goal: t.goal, doc_page: t.doc_page, notes: t.notes } : x)) }));
    return null;
  } catch (e) {
    return fail(e);
  }
}

export async function applyMove(): Promise<boolean> {
  const mv = getState().move;
  if (!mv) return false;
  try {
    await api.moveThread(mv.thread, mv.topicId, false);
  } catch (e) {
    toast(`Could not move: ${fail(e)}`);
    return false;
  }
  set({ move: null, modal: null });
  await refresh();
  await openThread(mv.thread);
  toast(`Moved to ${mv.topicName}`, { label: "Undo", run: showApplied });
  return true;
}

export async function toggleThreadArchive() {
  const cur = currentThread(getState());
  if (!cur) return;
  const archiving = !cur.thread.archived;
  try {
    const out = await api.archiveThread(cur.thread.id, archiving, false);
    if (!out.changed) return;
    await refresh();
    const next = archiving ? getState().topics.find((t) => t.id === cur.topic.id)?.threads.find((t) => !t.archived) : undefined;
    if (next) await openThread(next.id);
    toast(`Thread ${cur.thread.title} ${archiving ? "archived" : "unarchived"}`, { label: "Undo", run: showApplied });
  } catch (e) {
    toast(`Could not ${archiving ? "archive" : "unarchive"} the thread: ${fail(e)}`);
  }
}

export async function renameThread(thread: number, title: string): Promise<string | null> {
  try {
    const out = await api.renameThread(thread, title, false);
    set({ modal: null });
    if (!out.changed) return null;
    await refresh();
    toast(`Thread renamed to ${title.trim()}`, { label: "Undo", run: showApplied });
    return null;
  } catch (e) {
    return fail(e);
  }
}

function moveLocalState(fromThread: number, toThread: number, fromTopic: number | null, toTopic: number) {
  const draft = drafts.get(fromThread);
  if (draft) {
    drafts.set(toThread, draft);
    drafts.set(fromThread, "");
  }
  set((st) => ({
    events: rekey(st.events, fromThread, toThread),
    fetched: rekey(st.fetched, fromThread, toThread),
    workers: rekey(st.workers, fromThread, toThread),
    turn: rekey(st.turn, fromThread, toThread),
    bg: rekey(st.bg, fromThread, toThread),
    current: st.current === fromThread ? toThread : st.current,
    forms: rekey(st.forms, fromThread, toThread),
    lastThread: Object.fromEntries(
      Object.entries(rekey(st.lastThread, fromTopic ?? 0, toTopic)).map(([k, v]) => [k, v === fromThread ? toThread : v]),
    ),
  }));
  if (getState().current === toThread) saveLocal("nier-thread", String(toThread));
  saveLastThreads();
}

function afterCreation() {
  rt.creating--;
  if (rt.creating === 0 && rt.refreshWanted) {
    rt.refreshWanted = false;
    void refresh();
  }
}

function failCreation(kind: "topic" | "thread", name: string, localTopic: number | null, localThread: number, back: number | null, e: unknown) {
  rt.creations.delete(localThread);
  const wasCurrent = getState().current === localThread;
  set((st) => ({
    topics: dropPending(st.topics, localTopic, localThread),
    events: Object.fromEntries(Object.entries(st.events).filter(([k]) => Number(k) !== localThread)),
    retryName: { kind, name },
  }));
  if (wasCurrent) {
    const fallback = back !== null && findThread(getState().topics, back) ? back : null;
    if (fallback !== null) void openThread(fallback);
    else set({ current: null });
  }
  toast(`Not created: ${fail(e)}`);
}

export function takeRetryName(kind: "topic" | "thread"): string {
  const r = getState().retryName;
  if (!r || r.kind !== kind) return "";
  set({ retryName: null });
  return r.name;
}

export function createTopicNamed(name: string, engine: string, slot: number | null = null) {
  const prev = getState().current;
  const localTopic = rt.pendingSeq--;
  const localThread = rt.pendingSeq--;
  const topic = pendingTopic(localTopic, localThread, name, engine, Date.now());
  set((s) => ({ topics: [...s.topics, topic], modal: null, assignSlot: null, retryName: null }));
  void openThread(localThread);
  focusComposer();
  rt.creating++;
  const job = api
    .createTopic({ name: name.trim(), kind: "task", engine })
    .then((made) => {
      const real = made.threads[0]?.id;
      if (real === undefined) throw new Error("the server returned no thread");
      set((st) => ({ topics: settleTopic(st.topics, localTopic, made) }));
      moveLocalState(localThread, real, localTopic, made.id);
      rt.creations.delete(localThread);
      if (slot !== null) void placeTopic(made.id, slot);
      return real;
    });
  rt.creations.set(localThread, job);
  job.then(
    () => {
      afterCreation();
      void refresh();
    },
    (e) => {
      failCreation("topic", name, localTopic, localThread, prev, e);
      afterCreation();
    },
  );
}

export async function startEngine(preferred: string | undefined): Promise<string> {
  await rt.enginesLoad;
  return initialEngine(pickable(getState().engines), preferred);
}

export function createThreadNamed(title: string, engine: string) {
  const cur = currentThread(getState());
  if (!cur) return;
  const prev = cur.thread.id;
  const topicId = cur.topic.id;
  const localThread = rt.pendingSeq--;
  const thread = pendingThread(localThread, topicId, title, engine, Date.now());
  set((s) => ({ topics: withPendingThread(s.topics, topicId, thread), modal: null, retryName: null }));
  void openThread(localThread);
  focusComposer();
  rt.creating++;
  const job = (needsArea(cur.topic) ? api.setTopicKind(topicId, "area") : Promise.resolve())
    .then(() => api.createTopic({ name: title.trim(), kind: "task", parent_topic: topicId, engine }))
    .then((made) => {
      const real = made.threads.find((t) => t.title === title.trim());
      if (!real) throw new Error("the server returned no thread");
      set((st) => ({ topics: settleThread(st.topics, localThread, made) }));
      moveLocalState(localThread, real.id, null, made.id);
      rt.creations.delete(localThread);
      return real.id;
    });
  rt.creations.set(localThread, job);
  job.then(
    () => {
      afterCreation();
      void refresh();
    },
    (e) => {
      failCreation("thread", title, null, localThread, prev, e);
      afterCreation();
    },
  );
}

export function startSplit(topic: number, range: SplitSheet["range"] = null) {
  set({ split: { topic, range }, modal: "split" });
}

export async function runSplit(parts: SplitPartIn[], dryRun: boolean): Promise<SplitOut | null> {
  const sp = getState().split;
  if (!sp) return null;
  try {
    const out = await api.splitTopic(sp.topic, parts, dryRun);
    if (dryRun) return out;
    set({ split: null, modal: null });
    await refresh();
    const first = out.topics[0];
    if (first) await openThread(first.thread_id);
    toast(`Split into ${out.topics.map((t) => t.name).join(", ")}`, { label: "Undo", run: showApplied });
    return out;
  } catch (e) {
    toast(`${dryRun ? "Cannot split" : "Could not split"}: ${fail(e)}`);
    return null;
  }
}

export async function changeEngine(topicId: number, threadId: number, engine: string) {
  const patch = (value: string) => set((s) => ({ topics: s.topics.map((t) => (t.id === topicId ? { ...t, threads: t.threads.map((x) => (x.id === threadId ? { ...x, engine: value } : x)) } : t)) }));
  const before = findThread(getState().topics, threadId)?.thread.engine;
  if (before === undefined || before === engine) return;
  const mine = ++rt.topicsSeq;
  rt.engineOverrides.set(threadId, { engine, seq: mine });
  patch(engine);
  try {
    const r = await api.setEngine(threadId, engine);
    if (rt.engineOverrides.get(threadId)?.seq === mine) {
      rt.engineOverrides.set(threadId, { engine: r.engine, seq: ++rt.topicsSeq });
      patch(r.engine);
    }
  } catch (e) {
    if (rt.engineOverrides.get(threadId)?.seq === mine) {
      rt.engineOverrides.delete(threadId);
      patch(before);
    }
    toast(`Not changed: ${fail(e)}`);
    void loadTopics();
  }
}

export async function changeTopicEngine(topicId: number, engine: string) {
  const patch = (value: string) => set((s) => ({ topics: s.topics.map((t) => (t.id === topicId ? { ...t, default_engine: value } : t)) }));
  const before = getState().topics.find((t) => t.id === topicId)?.default_engine;
  if (before === undefined || before === engine) return;
  patch(engine);
  try {
    const r = await api.setTopicEngine(topicId, engine);
    if (r.default_engine !== engine) patch(r.default_engine);
  } catch (e) {
    patch(before);
    toast(`Not changed: ${fail(e)}`);
  }
}

export async function toggleChat() {
  const s = getState();
  const cur = currentThread(s);
  const onChat = !!cur && isChatTopic(cur.topic);
  set({ modal: null, view: "chat" });
  if (onChat) {
    if (rt.beforeChat !== null && findThread(getState().topics, rt.beforeChat)) await openThread(rt.beforeChat);
    focusComposer();
    return;
  }
  if (cur) rt.beforeChat = cur.thread.id;
  const chat = s.topics.find(isChatTopic);
  const wait = chat ? nextWait(waitTargets(chat, s.items, s.picks), rt.waitLast, s.current) : null;
  if (wait) return openWait(wait);
  const thread = await chatThread();
  if (thread === null) return;
  await openThread(thread);
  focusComposer();
}

async function chatThread(): Promise<number | null> {
  const s = getState();
  const known = s.topics.find(isChatTopic);
  let thread = known ? defaultThread(known, s.lastThread[known.id]) : null;
  if (thread === null) {
    try {
      const out = await api.getChat();
      thread = out.thread_id;
      if (!findThread(getState().topics, thread)) await refresh();
    } catch (e) {
      if (!(e instanceof api.ApiError && e.status === 404)) toast(`Could not open Chat: ${fail(e)}`);
      return null;
    }
  }
  return thread;
}

export async function openChatWith(text: string) {
  const cur = currentThread(getState());
  if (cur && !isChatTopic(cur.topic)) rt.beforeChat = cur.thread.id;
  const thread = await chatThread();
  if (thread === null) return;
  const old = drafts.get(thread).trim();
  const draft = old ? `${old}\n${text}` : text;
  drafts.set(thread, draft);
  set({ modal: null, view: "chat" });
  await openThread(thread);
  setTimeout(() => window.dispatchEvent(new CustomEvent("nier-fill-composer", { detail: draft })), 50);
}
