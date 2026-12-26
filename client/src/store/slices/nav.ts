import {
  type CommandView,
  type ConversationEvent,
  type HistoryEntry,
  type Item,
  type ReaderCommit,
  type ReaderHit,
  type ReaderIndex,
  type ReaderPage,
  type ReaderRepo,
  type WorkerMeta,
  type AllHit,
  type Delivery,
} from "../../api/types";
import { type FormState, goTo, initialForm } from "../../logic/promptForm";
import {
  type WaitTarget,
  defaultThread,
  findThread,
  nextWait,
  touchThread,
  turnThread,
  waitTargets,
} from "../../logic/threads";
import { type Jump, jumpOf } from "../../logic/searchAll";
import * as api from "../../api/client";
import { matchLocalSend, mergeEvent, mergeLoaded, replaceLocal, setDelivery } from "../../logic/events";
import { isPendingId } from "../../logic/pending";
import { blockersOf, currentTopicId } from "../selectors";
import { rt } from "../runtime";
import { attachmentName } from "../../logic/attach";
import { getState, loadLastThreads, saveLocal, set } from "../store";

export interface NavSlice {
  events: Record<number, ConversationEvent[]>;
  fetched: Record<number, boolean>;
  meta: Record<number, WorkerMeta>;
  metaApplies: Record<number, string>;
  commands: Record<number, CommandView[]>;
  current: number | null;
  lastThread: Record<number, number>;
  view: "chat" | "stats" | "sort" | "reader" | "settings" | "roadmap";
  reader: ReaderState;
  modal: Modal;
  lightbox: { topic: number; paths: string[]; index: number } | null;
  rewindPick: number | null;
  switcherNeeds: boolean;
  jump: Jump | null;
  assignSlot: number | null;
  rail: boolean;
  agPhone: boolean;
  history: Record<number, HistoryEntry[]>;
  agSel: string | null;
  detail: boolean;
  shell: boolean;
  find: boolean;
  alt: boolean;
  railCur: number | null;
  toast: { text: string; key: number; action?: ToastAction } | null;
}

export function navInitial(): NavSlice {
  return {
    events: {},
    fetched: {},
    meta: {},
    metaApplies: {},
    commands: {},
    current: null,
    lastThread: loadLastThreads(),
    view: "chat",
    reader: initialReader,
    modal: null,
    lightbox: null,
    rewindPick: null,
    switcherNeeds: false,
    jump: null,
    assignSlot: null,
    rail: false,
    agPhone: false,
    history: {},
    agSel: null,
    detail: false,
    shell: false,
    find: false,
    alt: false,
    railCur: null,
    toast: null,
  };
}

export type Modal = null | "switcher" | "help" | "history" | "rewind" | "info" | "meta" | "move" | "perms" | "side" | "split" | "laposte" | "rename" | "closed";

export interface ToastAction {
  label: string;
  run: () => void;
}

export interface ReaderState {
  repos: ReaderRepo[] | null;
  repo: string;
  path: string | null;
  page: ReaderPage | null;
  pageError: string | null;
  loadingPage: boolean;
  indexes: Record<string, ReaderIndex>;
  indexError: string | null;
  logs: Record<string, ReaderCommit[]>;
  q: string;
  hits: ReaderHit[] | null;
  pane: "list" | "page";
  refreshing: boolean;
  refreshNote: string | null;
}

export const initialReader: ReaderState = {
  repos: null,
  repo: "",
  path: null,
  page: null,
  pageError: null,
  loadingPage: false,
  indexes: {},
  indexError: null,
  logs: {},
  q: "",
  hits: null,
  pane: "list",
  refreshing: false,
  refreshNote: null,
};

export function fail(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

export async function uploadAttachments(topic: number, files: File[]): Promise<string[]> {
  const saved: string[] = [];
  for (const f of files) {
    const data = await f.arrayBuffer();
    for (let attempt = 0; attempt < 5; attempt++) {
      const name = attachmentName(f, new Date(), attempt);
      if (!name) {
        toast(`${f.name}: name not allowed`);
        break;
      }
      try {
        await api.uploadFile(topic, name, data, false);
        saved.push(name);
        break;
      } catch (e) {
        if (!(e instanceof api.ApiError && e.status === 409)) {
          toast(`${name}: ${e instanceof Error ? e.message : "upload failed"}`);
          break;
        }
      }
    }
  }
  return saved;
}

export function toast(text: string, action?: ToastAction) {
  const key = Date.now();
  set({ toast: { text, key, action } });
  setTimeout(() => {
    if (getState().toast?.key === key) set({ toast: null });
  }, 4200);
}

export function markCurrentRead() {
  const t = getState().current;
  if (t === null || getState().readOnly) return;
  set((s) => ({ turn: { ...s.turn, [t]: false } }));
  void api.markRead(t).catch(() => undefined);
}

export const PAGE = 200;

export async function loadOlder(id: number): Promise<number> {
  const first = getState().events[id]?.[0]?.seq;
  if (first === undefined) return 0;
  try {
    const page = await api.listEvents(id, first, PAGE);
    const older = page.slice().sort((a, b) => a.seq - b.seq);
    if (older.length) set((st) => ({ events: { ...st.events, [id]: older.concat((st.events[id] ?? []).filter((e) => e.seq >= first)) } }));
    return older.length;
  } catch (e) {
    toast(`Could not load earlier messages: ${fail(e)}`);
    return -1;
  }
}

export async function loadThread(id: number, force = false) {
  if (isPendingId(id)) {
    set((st) => ({ fetched: { ...st.fetched, [id]: true } }));
    return;
  }
  const s = getState();
  if (force || !s.fetched[id]) {
    try {
      const events = await api.listEvents(id);
      set((st) => ({ events: { ...st.events, [id]: mergeLoaded(events, st.events[id] ?? []) }, fetched: { ...st.fetched, [id]: true } }));
    } catch (e) {
      toast(`Could not load the conversation: ${fail(e)}`);
    }
  }
  api
    .getActivity(id)
    .then((a) => set((st) => ({ activity: { ...st.activity, [id]: a && a.running ? a : null } })))
    .catch(() => undefined);
  api
    .threadHistory(id)
    .then((h) => set((st) => ({ history: { ...st.history, [id]: h } })))
    .catch(() => undefined);
  loadCommands(id);
  const heldAt = liveStamp("held", id);
  api
    .listHeld(id)
    .then((items) => {
      if (liveStamp("held", id) === heldAt) set((st) => ({ held: { ...st.held, [id]: items } }));
    })
    .catch(() => undefined);
  const tasksAt = liveStamp("tasks", id);
  api
    .getTasks(id)
    .then((tasks) => {
      if (liveStamp("tasks", id) === tasksAt) set((st) => ({ tasks: { ...st.tasks, [id]: tasks } }));
    })
    .catch(() => undefined);
  const agentsAt = liveStamp("subagents", id);
  api
    .listSubAgents(id)
    .then((agents) => {
      if (liveStamp("subagents", id) === agentsAt) set((st) => ({ subagents: { ...st.subagents, [id]: agents } }));
    })
    .catch(() => undefined);
}

function liveStamp(kind: string, thread: number): number {
  return rt.liveStamps[`${kind}:${thread}`] ?? 0;
}

export function markLive(kind: string, thread: number) {
  rt.liveStamps[`${kind}:${thread}`] = ++rt.liveCounter;
}

export function loadCommands(id: number) {
  api
    .getCommands(id)
    .then((list) => set((st) => ({ commands: { ...st.commands, [id]: list } })))
    .catch(() => undefined);
}

export async function openThread(id: number, jump: Jump | null = null) {
  const f = findThread(getState().topics, id);
  if (!f) return;
  if (!isPendingId(id)) saveLocal("nier-thread", String(id));
  if (!getState().readOnly && !isPendingId(id)) void api.markRead(id).catch(() => undefined);
  set((s) => ({
    turn: { ...s.turn, [id]: false },
    current: id,
    view: "chat",
    agSel: null,
    modal: null,
    jump,
    lastThread: { ...s.lastThread, [f.topic.id]: id },
    forms: { ...s.forms, [id]: { ...(s.forms[id] ?? initialForm()), idx: 0 } },
  }));
  saveLastThreads();
  await loadThread(id);
}

/** Opens a hit of the search in all conversations, loading older live messages until the hit is among them. */
export async function openHit(hit: AllHit) {
  const jump = jumpOf(hit);
  if (!jump) {
    openTopic(hit.topic_id);
    return;
  }
  await openThread(jump.thread);
  if (jump.event !== null && jump.transcript === null && hit.seq !== null) {
    const have = getState().events[jump.thread] ?? [];
    let older: ConversationEvent[] = [];
    let first = have[0]?.seq;
    while (first !== undefined && first > hit.seq && !have.some((e) => e.id === jump.event)) {
      const page = await api.listEvents(jump.thread, first);
      if (!page.length) break;
      older = page.concat(older);
      first = page[0].seq;
    }
    if (older.length) set((st) => ({ events: { ...st.events, [jump.thread]: older.concat(st.events[jump.thread] ?? []) } }));
  }
  if (getState().current === jump.thread) set({ jump });
}

/** Opens a thread on one of its messages, loading older pages until that message is there. */
export async function openAt(thread: number, event: number) {
  const jump = { thread, event, transcript: null };
  await openThread(thread, jump);
  const missing = () => {
    const have = getState().events[thread] ?? [];
    return have.length > 0 && have[0].id > event && !have.some((e) => e.id === event);
  };
  let older = false;
  while (missing() && (await loadOlder(thread)) > 0) older = true;
  if (older && getState().current === thread) set({ jump: { ...jump } });
}

export async function openWait(t: WaitTarget) {
  rt.waitLast = t.key;
  const opened = openThread(t.thread);
  if (t.item !== null) {
    const list = blockersOf(getState(), t.thread);
    const i = list.findIndex((x) => x.id === t.item || x.form?.parent === t.item);
    if (i >= 0) setForm(t.thread, goTo(formOf(t.thread), list.length, i));
  }
  await opened;
  requestAnimationFrame(() => {
    const card = document.querySelector<HTMLElement>(`[data-laposte="${t.item}"]`);
    (card ?? document.getElementById("prompt"))?.scrollIntoView({ block: "nearest" });
    card?.focus({ preventScroll: true });
  });
}

/** Opens the thread an item waits in, with its form selected. */
export function openWaitItem(item: Item) {
  void openWait({ key: `i${item.id}`, topic: item.topic_id, thread: item.thread_id, item: item.id, created: item.created });
}

/** Opens what waits on the person in the other topics, oldest first; each click goes to the next. */
export function openWaitOthers() {
  const s = getState();
  const cur = currentTopicId(s);
  const all = s.topics.filter((t) => t.id !== cur).flatMap((t) => waitTargets(t, s.items, s.picks)).sort((a, b) => a.created - b.created);
  const t = nextWait(all, rt.waitLast, s.current);
  if (t) void openWait(t);
}

export function openTopic(topicId: number) {
  const s = getState();
  const topic = s.topics.find((t) => t.id === topicId);
  if (!topic) return;
  const wait = nextWait(waitTargets(topic, s.items, s.picks), rt.waitLast, s.current);
  if (wait) {
    void openWait(wait);
    return;
  }
  const id = turnThread(topic) ?? defaultThread(topic, s.lastThread[topicId]) ?? topic.moved_to?.thread_id ?? null;
  if (id !== null) void openThread(id);
}

export function openSlot(index: number) {
  const t = getState().slots[index];
  if (t) openTopic(t);
  else set({ assignSlot: index, modal: "switcher", switcherNeeds: false });
}

export function setLastLine(thread: number, text: string) {
  const line = text.split("\n").find((l) => l.trim()) ?? "";
  if (!line) return;
  set((s) => ({
    topics: s.topics.map((t) => (t.threads.some((x) => x.id === thread) ? { ...t, threads: t.threads.map((x) => (x.id === thread ? { ...x, last_line: line } : x)) } : t)),
  }));
}

export function applyEvent(ev: ConversationEvent) {
  set((s) => {
    const cur = s.events[ev.thread_id] ?? [];
    const local = matchLocalSend(cur, ev);
    if (local !== null) return { events: { ...s.events, [ev.thread_id]: replaceLocal(cur, local, ev) } };
    const prev = cur.filter((e) => !(ev.kind === "flow" && e.kind === "flow" && e.id < 0 && e.body.item_id === ev.body.item_id));
    return { events: { ...s.events, [ev.thread_id]: mergeEvent(prev, ev) } };
  });
  set((s) => ({ topics: touchThread(s.topics, ev) }));
  if (ev.kind === "assistant_text") setLastLine(ev.thread_id, ev.body.text);
}

export function localEvent<K extends ConversationEvent["kind"]>(
  thread: number,
  kind: K,
  body: Extract<ConversationEvent, { kind: K }>["body"],
  role: ConversationEvent["role"] = "system",
) {
  const list = getState().events[thread] ?? [];
  const seq = (list.length ? list[list.length - 1].seq : 0) + 1;
  applyEvent({ id: rt.localId--, thread_id: thread, seq, ts: Date.now(), kind, role, body } as ConversationEvent);
}

export function patchDelivery(thread: number, eventId: number, state: Delivery | "read", error?: string | null) {
  set((s) => {
    const list = s.events[thread];
    if (!list) return {};
    const next = setDelivery(list, eventId, state, error);
    return next === list ? {} : { events: { ...s.events, [thread]: next } };
  });
}

export function setFind(find: boolean) {
  set({ find });
}

export function setModal(modal: Modal, needs = false) {
  set({ modal, switcherNeeds: needs, assignSlot: null, rewindPick: null });
}

export function openRewindAt(eventId: number) {
  set({ modal: "rewind", switcherNeeds: false, assignSlot: null, rewindPick: eventId });
}

export function fillComposer(text: string) {
  window.dispatchEvent(new CustomEvent("nier-fill-composer", { detail: text }));
}

export function setRail(on: boolean) {
  set({ rail: on });
}

export function openTopicInfo() {
  set({ modal: "info" });
}

export function showSettings(on: boolean) {
  set({ view: on ? "settings" : "chat", modal: null });
}

export function toggleDetail() {
  set((s) => ({ detail: !s.detail }));
}

export function focusComposer() {
  setTimeout(() => document.getElementById("msgbox")?.focus(), 0);
}

export function saveLastThreads() {
  const last = Object.fromEntries(Object.entries(getState().lastThread).filter(([k, v]) => Number(k) > 0 && v > 0));
  saveLocal("nier-last-thread", JSON.stringify(last));
}

export function formOf(thread: number) {
  return getState().forms[thread] ?? initialForm();
}

export function setForm(thread: number, f: FormState, msg?: string) {
  set((s) => ({ forms: { ...s.forms, [thread]: { ...f, msg } } }));
}

