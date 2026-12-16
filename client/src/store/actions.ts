import { GLASS, TEXT_PX, parsePrefs, type Prefs } from "../logic/prefs";
import { accountsFromRows, routesFromRows } from "../logic/accounts";
import * as api from "../api/client";
import { adaptEvent } from "../api/adapt";
import { openStream } from "../api/stream";
import type {
  AllHit,
  SplitOut,
  SplitPartIn,
  ConversationEvent,
  Delivery,
  InfoPatch,
  ItemAnswerIn,
  SlotsView,
  Item,
  PermMode,
  RewindOut,
  StreamMessage,
  WorkerMeta,
  WorkerState,
  Thread,
  Topic,
} from "../api/types";
import { routeFor } from "../logic/commands";
import { routeAnswer } from "../logic/route";
import { answer as laposteAnswer } from "../logic/laposte";
import { forPerson } from "../logic/closed";
import { routeItem } from "../logic/itemRef";
import { capsOf, commandAllowed, enginesMap } from "../logic/engines";
import { drafts } from "../logic/drafts";
import { appliesNote } from "../logic/meta";
import { takeBackTarget, withHeld, withoutHeld } from "../logic/queue";
import { matchLocalSend, mergeEvent, mergeLoaded, replaceLocal, setDelivery } from "../logic/events";
import {
  type Pick,
  clearPick,
  closedLine,
  planSendBlocking,
  rowChoices,
  setPick,
} from "../logic/outbox";
import {
  CHAT_TEXT,
  afterSend,
  choicesOf,
  type FormState,
  clampIdx,
  clearAnswer,
  cursorOf,
  expandForms,
  firstGap,
  formSends,
  go,
  goTo,
  initialForm,
  isAnswered,
  moveCursor,
  moveReview,
  payloadFor,
  readyAnswers,
  select,
  sendsAlone,
  setCursor,
  wantsFree,
  typeFree,
  typeOther,
} from "../logic/promptForm";
import { firstFree, moveToFree, normalize, normalizePinned, place, reopenIndex, slotOf, swap, unpin } from "../logic/slots";
import { type WaitTarget, defaultThread, findThread, nextWait, touchThread, turnThread, waitTargets, workerTurnUpdate } from "../logic/threads";
import { isChatTopic, listedTopics } from "../logic/topics";
import { dropPending, isPendingId, keepPending, pendingThread, pendingTopic, rekey, settleThread, settleTopic, withPendingThread } from "../logic/pending";
import { withSideView } from "../logic/sideView";
import { advance, back, pickedCount, startTriage } from "../logic/triage";
import { blockersOf, currentCaps, currentThread, currentTopicId } from "./selectors";
import { type Jump, jumpOf } from "../logic/searchAll";
import { type Me, meChanged } from "../logic/readonly";
import { checkUpdate } from "./update";
import { attachmentName } from "../logic/attach";
import { type Modal, type SideTab, type SplitSheet, type ThemeChoice, type ToastAction, getState, loadLocal, saveLocal, set } from "./store";

const PERM_MODES: PermMode[] = ["default", "accept edits", "plan", "auto"];
let localId = -1;
let pendingSeq = -1;
const creations = new Map<number, Promise<number>>();
let creating = 0;
let refreshWanted = false;
let stream: { close(): void } | null = null;
let streamSeen = false;
let refreshing: Promise<void> | null = null;
let refreshBuf: StreamMessage[] | null = null;
let usageTimer: ReturnType<typeof setInterval> | undefined;
let meTimer: ReturnType<typeof setInterval> | undefined;
let laposteTimer: ReturnType<typeof setInterval> | undefined;

function fail(e: unknown): string {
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

async function loadItems(): Promise<Item[]> {
  try {
    return await api.listItems();
  } catch {
    return getState().items;
  }
}

function applyMe(me: Me) {
  api.setReadOnly(me.read_only);
  document.body.classList.toggle("ro", me.read_only);
  set({ readOnly: me.read_only, mirror: me.mirror, asOf: me.as_of, hostLabel: me.host_label });
}

async function loadMe() {
  applyMe(await api.getMe());
}

async function pollMe() {
  const s = getState();
  if (!s.mirror) return;
  const before: Me = { read_only: s.readOnly, mirror: s.mirror, as_of: s.asOf, host_label: s.hostLabel };
  const me = await api.getMe();
  applyMe(me);
  if (meChanged(before, me)) await refresh();
}

async function refreshTurn(thread: number) {
  try {
    const snap = await api.getWorkers();
    const w = snap[thread];
    set((s) => ({ turn: { ...s.turn, [thread]: !!w?.turn && thread !== s.current } }));
  } catch {
    return;
  }
}

export function markCurrentRead() {
  const t = getState().current;
  if (t === null || getState().readOnly) return;
  set((s) => ({ turn: { ...s.turn, [t]: false } }));
  void api.markRead(t).catch(() => undefined);
}

async function loadEngines() {
  try {
    set({ engines: enginesMap(await api.getEngines()) });
  } catch (e) {
    toast(`Engine features unknown: ${fail(e)}`);
  }
}

async function loadWorkers() {
  try {
    const snap = await api.getWorkers();
    const workers: Record<number, WorkerState> = {};
    const turn: Record<number, boolean> = {};
    const meta: Record<number, WorkerMeta> = {};
    const hold: Record<number, boolean> = {};
    for (const [id, w] of Object.entries(snap)) {
      workers[Number(id)] = w.state;
      turn[Number(id)] = w.turn && Number(id) !== getState().current;
      hold[Number(id)] = !!w.hold;
      if (w.meta) meta[Number(id)] = w.meta;
    }
    set({ workers, turn, meta, hold });
  } catch {
    return;
  }
}

export async function init() {
  await loadMe();
  const pollUsage = () => {
    api.getUsage().then((usage) => set({ usage })).catch(() => undefined);
    api.getThreadAccounts().then((rows) => set({ threadAccounts: accountsFromRows(rows), threadRoutes: routesFromRows(rows) })).catch(() => undefined);
  };
  void pollUsage();
  clearInterval(usageTimer);
  clearInterval(meTimer);
  clearInterval(laposteTimer);
  usageTimer = setInterval(pollUsage, 60000);
  meTimer = setInterval(() => void pollMe(), 60000);
  void loadLaposte();
  laposteTimer = setInterval(() => void loadLaposte(), 60000);
  try {
    const topics = await api.listTopics();
    set({ topics });
    const items = await loadItems();
    set({ items });
    await loadEngines();
    await loadWorkers();
    await loadSlots();
    api.getStats().then((stats) => set({ stats })).catch(() => undefined);
    const first = pickStart(topics, getState().slots);
    set({ loaded: true, loadError: null, rail: false });
    if (first !== null) await openThread(first);
  } catch (e) {
    set({ loaded: true, loadError: fail(e) });
  }
  stream?.close();
  stream = openStream(handleStream, (live) => {
    const was = getState().live;
    set({ live });
    if (live && (!was || !streamSeen)) void refresh();
    if (live) streamSeen = true;
  });
}

function pickStart(topics: Topic[], slots: (number | null)[]): number | null {
  const saved = Number(loadLocal("nier-thread"));
  if (saved && findThread(topics, saved)) return saved;
  const shown = listedTopics(topics);
  const first = shown.find((t) => t.id === slots[0]) ?? shown.find((t) => t.state === "active") ?? shown[0];
  return first ? defaultThread(first, undefined) : null;
}

async function runRefresh() {
  const buf: StreamMessage[] = [];
  refreshBuf = buf;
  set({ fetched: {} });
  try {
    const topics = await api.listTopics();
    set((s) => ({ topics: keepPending(topics, s.topics) }));
    set({ items: await loadItems() });
    await loadWorkers();
    await loadSlots();
    const cur = getState().current;
    if (cur !== null) await loadThread(cur, true);
  } catch {
    return;
  } finally {
    refreshBuf = null;
    for (const m of buf) handleStream(m);
  }
}

export async function refresh() {
  if (creating > 0) {
    refreshWanted = true;
    return;
  }
  while (refreshing) await refreshing;
  refreshing = runRefresh();
  try {
    await refreshing;
  } finally {
    refreshing = null;
  }
}

export function stopStream() {
  clearInterval(usageTimer);
  clearInterval(meTimer);
  clearInterval(laposteTimer);
  stream?.close();
  stream = null;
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

const liveStamps: Record<string, number> = {};
let liveCounter = 0;

function liveStamp(kind: string, thread: number): number {
  return liveStamps[`${kind}:${thread}`] ?? 0;
}

function markLive(kind: string, thread: number) {
  liveStamps[`${kind}:${thread}`] = ++liveCounter;
}

function loadCommands(id: number) {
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
    forms: { ...s.forms, [f.topic.id]: { ...(s.forms[f.topic.id] ?? initialForm()), idx: 0 } },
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

let waitLast: string | null = null;

async function openWait(t: WaitTarget) {
  waitLast = t.key;
  const opened = openThread(t.thread);
  if (t.item !== null) {
    const list = blockersOf(getState(), t.topic);
    const i = list.findIndex((x) => x.id === t.item || x.form?.parent === t.item);
    if (i >= 0) setForm(t.topic, goTo(formOf(t.topic), list.length, i));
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
  const t = nextWait(all, waitLast, s.current);
  if (t) void openWait(t);
}

export function openTopic(topicId: number) {
  const s = getState();
  const topic = s.topics.find((t) => t.id === topicId);
  if (!topic) return;
  const wait = nextWait(waitTargets(topic, s.items, s.picks), waitLast, s.current);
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

export async function placeTopic(topic: number, index: number) {
  const s = getState();
  const from = slotOf(s.slots, topic);
  try {
    for (const k of [index, from]) if (k >= 0 && s.pinned[k]) await api.pinSlot(k, false);
  } catch {
    return;
  }
  if (from !== index) await putSlots(place(s.slots, topic, index));
  try {
    applySlots(await api.pinSlot(index, true));
  } catch {
    return;
  }
}

export function placeCurrent(index: number) {
  const topic = currentTopicId(getState());
  if (topic !== null) void placeTopic(topic, index);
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

function setLastLine(thread: number, text: string) {
  const line = text.split("\n").find((l) => l.trim()) ?? "";
  if (!line) return;
  set((s) => ({
    topics: s.topics.map((t) => (t.threads.some((x) => x.id === thread) ? { ...t, threads: t.threads.map((x) => (x.id === thread ? { ...x, last_line: line } : x)) } : t)),
  }));
}

function applyEvent(ev: ConversationEvent) {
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

export function applyItem(item: Item) {
  const s = getState();
  if (item.state === "dismissed") {
    set({ items: s.items.filter((i) => i.id !== item.id) });
    return;
  }
  const isCurrent = currentTopicId(s) === item.topic_id;
  const known = s.items.some((i) => i.id === item.id);
  if (item.closed && !known) return;
  if (item.closed && isCurrent && !item.closed.fail) {
    set({ items: s.items.filter((i) => i.id !== item.id) });
    addLocalFlow(item);
    return;
  }
  const items = known ? s.items.map((i) => (i.id === item.id ? item : i)) : [item].concat(s.items);
  set({ items });
  if (item.closed) addLocalFlow(item);
  if (!known && !item.closed && !isCurrent && forPerson(item)) announceNew(item);
  if (item.closed && !item.closed.fail) {
    setTimeout(() => set((st) => ({ items: st.items.filter((i) => i.id !== item.id || !i.closed) })), 10000);
  }
}

function addLocalFlow(item: Item) {
  if (!item.closed || !["permission", "question", "script"].includes(item.kind)) return;
  const list = getState().events[item.thread_id];
  if (!list || list.some((e) => e.kind === "flow" && e.body.item_id === item.id)) return;
  if (currentTopicId(getState()) !== item.topic_id) return;
  localEvent(item.thread_id, "flow", { item_id: item.id, line: item.closed.line, state: "sent", fail: item.closed.fail, log: item.closed.log }, "system");
}

function announceNew(item: Item) {
  const s = getState();
  set({ newItemId: item.id });
  const topic = s.topics.find((t) => t.id === item.topic_id);
  if (window.matchMedia("(max-width:767px)").matches) toast(`New to do in ${topic?.name ?? "another topic"}`);
  setTimeout(() => {
    if (getState().newItemId === item.id) set({ newItemId: null });
  }, 7000);
}

export function handleStream(m: StreamMessage) {
  refreshBuf?.push(m);
  switch (m.type) {
    case "event": {
      const ev = adaptEvent(m.data.event);
      if (ev) applyEvent(ev);
      break;
    }
    case "pending":
      break;
    case "held":
      markLive("held", m.data.thread_id);
      set((s) => ({
        held: { ...s.held, [m.data.thread_id]: m.data.items },
        hold: m.data.items.length ? { ...s.hold, [m.data.thread_id]: true } : s.hold,
      }));
      break;
    case "delivery":
      patchDelivery(m.data.thread_id, m.data.event_id, m.data.state, m.data.error);
      break;
    case "item":
      applyItem(m.data);
      break;
    case "button":
      set((s) => ({ buttonNote: { ...s.buttonNote, [m.data.thread_id]: m.data.text } }));
      setLastLine(m.data.thread_id, m.data.text);
      break;
    case "activity":
      set((s) => ({ activity: { ...s.activity, [m.data.thread_id]: m.data.running ? m.data : null } }));
      break;
    case "subagents":
      markLive("subagents", m.data.thread_id);
      set((s) => ({ subagents: { ...s.subagents, [m.data.thread_id]: m.data.agents } }));
      break;
    case "worker_meta":
      set((s) => ({ meta: { ...s.meta, [m.data.thread_id]: m.data.meta } }));
      break;
    case "tasks":
      markLive("tasks", m.data.thread_id);
      set((s) => ({ tasks: { ...s.tasks, [m.data.thread_id]: m.data.tasks } }));
      break;
    case "snapshot":
      void pollMe();
      break;
    case "hello":
      set({ serverApi: m.data.api, disk: m.data.disk });
      void checkUpdate().catch((e) => console.warn("update check", e));
      break;
    case "disk":
      set({ disk: m.data });
      break;
    case "slots":
      applySlots(m.data);
      break;
    case "lagged":
      void refresh();
      break;
    case "topics":
      void loadTopics();
      break;
    case "worker": {
      const t = m.data.thread_id;
      const ended = getState().workers[t] === "working" && m.data.state !== "working";
      set((s) => ({
        workers: { ...s.workers, [t]: m.data.state },
        turn: workerTurnUpdate(s.workers[t], m.data.state, s.turn, t),
      }));
      if (ended) {
        if (t === getState().current && document.hasFocus() && !getState().readOnly) void api.markRead(t).catch(() => undefined);
        else void refreshTurn(t);
      }
      if (m.data.state === "warm" && m.data.thread_id === getState().current) loadCommands(m.data.thread_id);
      break;
    }
  }
}

function applySlots(v: SlotsView) {
  set({ slots: normalize(v.slots), pinned: normalizePinned(v.pinned) });
}

async function loadTopics() {
  try {
    set({ topics: await api.listTopics() });
  } catch {
    return;
  }
}

async function loadSlots() {
  try {
    applySlots(await api.getSlots());
  } catch {
    return;
  }
}

function localEvent<K extends ConversationEvent["kind"]>(
  thread: number,
  kind: K,
  body: Extract<ConversationEvent, { kind: K }>["body"],
  role: ConversationEvent["role"] = "system",
) {
  const list = getState().events[thread] ?? [];
  const seq = (list.length ? list[list.length - 1].seq : 0) + 1;
  applyEvent({ id: localId--, thread_id: thread, seq, ts: Date.now(), kind, role, body } as ConversationEvent);
}

function patchDelivery(thread: number, eventId: number, state: Delivery, error?: string | null) {
  set((s) => {
    const list = s.events[thread];
    if (!list) return {};
    const next = setDelivery(list, eventId, state, error);
    return next === list ? {} : { events: { ...s.events, [thread]: next } };
  });
}

const inFlight = new Map<number, { thread: number; text: string; shell: boolean; now: boolean }>();

function postLocal(thread: number, id: number) {
  const job = inFlight.get(id);
  if (!job) return;
  let target = thread;
  const ready = isPendingId(thread) ? (creations.get(thread) ?? Promise.reject(new Error("the thread was not created"))) : Promise.resolve(thread);
  ready
    .then((real) => {
      target = real;
      return api.sendMessage(real, { text: job.shell ? `!${job.text}` : job.text, ...(job.now ? { now: true } : {}) });
    })
    .then((out) => {
      inFlight.delete(id);
      const list = getState().events[target] ?? [];
      const mine = list.find((e) => e.id === id);
      if (out.held_id !== undefined) {
        const heldItem = { id: out.held_id, text: job.text, created: Date.now() };
        set((s) => ({
          events: { ...s.events, [target]: (s.events[target] ?? []).filter((e) => e.id !== id) },
          held: { ...s.held, [target]: withHeld(s.held[target] ?? [], heldItem) },
          hold: { ...s.hold, [target]: true },
        }));
        return;
      }
      const realId = out.event_id;
      if (realId !== undefined && mine && mine.kind === "user_text") {
        const body = { ...mine.body, delivery: mine.body.delivery === "delivered" ? "delivered" : "queued" } as typeof mine.body;
        set((s) => ({ events: { ...s.events, [target]: replaceLocal(list, id, { ...mine, id: realId, body }) } }));
      }
    })
    .catch((e) => {
      inFlight.delete(id);
      patchDelivery(target, id, "failed", fail(e));
    });
}

export function sendComposer(text: string, shell: boolean, now = false): boolean {
  const s = getState();
  const cur = currentThread(s);
  if (!cur) return false;
  const v = text.trim();
  if (!v) return false;
  const thread = cur.thread.id;
  if (v.startsWith("/") && !shell) {
    if (isPendingId(thread)) {
      toast("Still creating this thread");
      return true;
    }
    void runSlash(v, thread);
    return true;
  }
  const id = localId;
  inFlight.set(id, { thread, text: v, shell, now });
  localEvent(thread, "user_text", { text: v, shell, queued: s.workers[thread] === "working", delivery: "sending" }, "user");
  set((st) => ({ turn: { ...st.turn, [thread]: false } }));
  postLocal(thread, id);
  return true;
}

export function takeBackHeld(thread: number): string | null {
  const list = getState().held[thread] ?? [];
  const target = takeBackTarget(list, "", 0);
  if (!target) return null;
  set((s) => ({ held: { ...s.held, [thread]: withoutHeld(s.held[thread] ?? [], target.id) } }));
  api.takeBackHeld(thread, target.id).catch((e) => {
    if (e instanceof api.ApiError && e.status === 409) {
      toast("Already sent");
      return;
    }
    set((s) => ({ held: { ...s.held, [thread]: withHeld(s.held[thread] ?? [], target) } }));
    toast(`Could not take it back: ${fail(e)}`);
  });
  return target.text;
}

export function sendHeldNow(thread: number) {
  api.sendHeldNow(thread).catch((e) => toast(fail(e)));
}

export function retrySend(thread: number, eventId: number) {
  if (eventId < 0) {
    const list = getState().events[thread] ?? [];
    const ev = list.find((e) => e.id === eventId);
    if (!ev || ev.kind !== "user_text") return;
    inFlight.set(eventId, { thread, text: ev.body.text, shell: !!ev.body.shell, now: false });
    patchDelivery(thread, eventId, "sending");
    postLocal(thread, eventId);
    return;
  }
  patchDelivery(thread, eventId, "queued");
  api.retryMessage(thread, eventId).catch((e) => patchDelivery(thread, eventId, "failed", fail(e)));
}

export function editFailed(thread: number, eventId: number) {
  const list = getState().events[thread] ?? [];
  const ev = list.find((e) => e.id === eventId);
  if (!ev || ev.kind !== "user_text") return;
  const text = ev.body.text;
  const shell = !!ev.body.shell;
  set((s) => ({ events: { ...s.events, [thread]: (s.events[thread] ?? []).filter((e) => e.id !== eventId) }, shell }));
  window.dispatchEvent(new CustomEvent("nier-fill-composer", { detail: text }));
  if (eventId > 0) api.withdrawMessage(thread, eventId).catch((e) => toast(`Could not withdraw: ${fail(e)}`));
}

async function runSlash(v: string, thread: number): Promise<boolean> {
  const [cmd, ...rest] = v.slice(1).split(/\s+/);
  const rawArg = rest.join(" ").trim();
  const arg = rawArg.toLowerCase();
  const route = routeFor(cmd, getState().commands[thread] ?? []);
  const f = findThread(getState().topics, thread);
  if (f && !commandAllowed(cmd, capsOf(getState().engines, f.thread.engine))) {
    localEvent(thread, "system", { text: `/${cmd} is not available with ${f.thread.engine}` }, "system");
    return true;
  }
  if (route === "server") return runServerCommand(thread, cmd, rawArg);
  if (cmd === "context") {
    set({ modal: "meta" });
    return true;
  }
  if (cmd === "model" || cmd === "effort") {
    if (!rawArg) {
      set({ modal: "meta" });
      return true;
    }
    await chooseModelEffort(cmd === "model" ? { model: arg === "default" ? null : arg } : { effort: arg === "default" ? null : arg });
    return true;
  }
  if (cmd === "resume") {
    const h = document.getElementById("history");
    h?.setAttribute("open", "");
    h?.scrollIntoView({ block: "center" });
    return true;
  }
  if (cmd === "tasks") {
    openAgents();
    return true;
  }
  if (cmd === "btw") {
    if (!rawArg) {
      toast("Usage: /btw <question>");
      return true;
    }
    void askSide(thread, rawArg);
    return true;
  }
  if (cmd === "agents") {
    openAgents();
    return true;
  }
  if (cmd === "help") {
    set({ modal: "help" });
    return true;
  }
  if (cmd === "rewind") {
    set({ modal: "rewind" });
    return true;
  }
  if (cmd === "permissions") {
    const mode = PERM_MODES.find((m) => arg && m.startsWith(arg)) ?? (arg === "edits" ? "accept edits" : undefined);
    if (!arg) {
      openPerms();
      return true;
    }
    if (mode) await applyMode(thread, mode);
    const cur = currentThread(getState());
    localEvent(
      thread,
      "system",
      {
        text: mode
          ? `Permission mode: ${mode}`
          : `Permission mode: ${cur?.topic.perm_mode ?? "auto"}. Use /permissions default, accept edits, plan or auto`,
      },
      "system",
    );
    return true;
  }
  try {
    await api.sendMessage(thread, { text: v });
  } catch (e) {
    toast(`Command not sent: ${fail(e)}`);
    return false;
  }
  return true;
}

async function runServerCommand(thread: number, name: string, arg: string): Promise<boolean> {
  try {
    const out = await api.runCommand(thread, name, arg);
    if (out.note) localEvent(thread, "system", { text: out.note }, "system");
    return true;
  } catch (e) {
    toast(`/${name} failed: ${fail(e)}`);
    return false;
  }
}

async function applyMode(thread: number, mode: PermMode) {
  const f = findThread(getState().topics, thread);
  if (!f) return;
  set((s) => ({ topics: s.topics.map((t) => (t.id === f.topic.id ? { ...t, perm_mode: mode } : t)) }));
  try {
    await api.setPermMode(thread, mode);
  } catch {
    return;
  }
}

export async function rewindTo(eventId: number, dryRun: boolean): Promise<RewindOut | null> {
  const cur = currentThread(getState());
  if (!cur) return null;
  try {
    const out = await api.rewindThread(cur.thread.id, eventId, dryRun);
    if (!dryRun) await loadThread(cur.thread.id, true);
    return out;
  } catch (e) {
    toast(`Rewind failed: ${fail(e)}`);
    return null;
  }
}

export function denyPrompt(refuse = false) {
  const s = getState();
  const t = currentTopicId(s);
  if (t === null) return;
  const list = blockersOf(s, t);
  const form = formOf(t);
  const item = list[form.idx];
  if (!item) {
    const parents = [...new Set(list.flatMap((i) => (i.form ? [i.form.parent] : [])))];
    for (const p of parents) void declineForm(t, p);
    return;
  }
  if (item.form) {
    void declineForm(t, item.form.parent);
    return;
  }
  if (item.kind === "script") return;
  if (item.kind === "permission") {
    const i = choicesOf(item).findIndex((c) => c.ans === "deny");
    if (i < 0) return;
    const next = select(form, list, i);
    const r = readyAnswers([item], next)[0];
    if (!refuse || !r) {
      setForm(t, next);
      return;
    }
    setForm(t, afterSend(next, [item.id]));
    void commitAnswer(r.item, { ans: r.choice.ans ?? "", label: r.choice.label, note: r.comment }, payloadFor(r.item, r));
    return;
  }
  setForm(t, clearAnswer(form, item.id));
  if (refuse) dismissItem(item.id);
}

async function declineForm(t: number, parentId: number) {
  const parent = getState().items.find((i) => i.id === parentId);
  if (!parent) return;
  setForm(t, afterSend(formOf(t), expandForms([parent]).map((p) => p.id)));
  await commitAnswer(parent, { ans: "", label: "Declined", note: "" }, { answers: {} });
  setTimeout(() => (document.getElementById("prompt") ?? document.getElementById("msgbox"))?.focus(), 0);
}

export async function chooseModelEffort(patch: { model?: string | null; effort?: string | null }) {
  const cur = currentThread(getState());
  if (!cur) return;
  const topic = cur.topic.id;
  const thread = cur.thread.id;
  try {
    const out = await api.setModelEffort(thread, patch);
    set((s) => ({
      topics: s.topics.map((t) => (t.id === topic ? { ...t, threads: t.threads.map((x) => (x.id === thread ? { ...x, model: out.model, effort: out.effort, model_effective: out.model ?? x.model_effective, effort_effective: out.effort ?? x.effort_effective } : x)) } : t)),
      metaApplies: { ...s.metaApplies, [thread]: appliesNote(out.applies) },
    }));
  } catch (e) {
    toast(`Not changed: ${fail(e)}`);
  }
}

export async function resumeFullContext(thread: number) {
  try {
    await api.resumeFull(thread);
    toast("Resuming with the full context");
  } catch (e) {
    toast(`Not resumed: ${fail(e)}`);
  }
}

export function runNierCommand(name: string) {
  const cur = currentThread(getState());
  if (cur) void runServerCommand(cur.thread.id, name, "");
}

export function toggleMeta() {
  set((s) => ({ modal: s.modal === "meta" ? null : "meta" }));
}

export function showTasks() {
  if (!currentCaps(getState()).has("tasks")) return;
  showSide("agents");
}

export function cycleMode() {
  const cur = currentThread(getState());
  if (!cur) return;
  const i = PERM_MODES.indexOf(cur.topic.perm_mode);
  void applyMode(cur.thread.id, PERM_MODES[(i + 1) % PERM_MODES.length]);
}

export function interrupt(): boolean {
  const s = getState();
  const cur = currentThread(s);
  if (!cur || !(s.activity[cur.thread.id]?.running || s.workers[cur.thread.id] === "working")) return false;
  void api.interruptThread(cur.thread.id).catch((e) => toast(`Interrupt failed: ${fail(e)}`));
  return true;
}

export function backgroundIt() {
  const cur = currentThread(getState());
  if (cur && currentCaps(getState()).has("background")) void api.backgroundThread(cur.thread.id).catch((e) => toast(fail(e)));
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

async function putSlots(slots: (number | null)[]) {
  const before = getState().slots;
  set({ slots });
  try {
    applySlots(await api.putSlots(slots));
  } catch {
    set({ slots: before });
    void loadSlots();
  }
}

export function commitSlots(slots: (number | null)[]) {
  void putSlots(slots);
}

export async function pinTopic(id: number) {
  const s = getState();
  if (s.slots.includes(id)) return;
  const i = firstFree(s.slots);
  if (i < 0) return;
  const next = s.slots.slice();
  next[i] = id;
  await putSlots(next);
  try {
    applySlots(await api.pinSlot(i, true));
  } catch {
    return;
  }
}

export const moveTopic = (id: number) => commitSlots(moveToFree(getState().slots, id));

const closedSlots: { topic: number; index: number; pinned: boolean }[] = [];

export async function closeSlot(i: number) {
  const s = getState();
  const topic = s.slots[i];
  if (topic == null) return;
  closedSlots.push({ topic, index: i, pinned: !!s.pinned[i] });
  if (closedSlots.length > 20) closedSlots.shift();
  await unpinSlot(i);
}

export function reopenClosedSlot(): boolean {
  const s = getState();
  while (closedSlots.length) {
    const c = closedSlots.pop()!;
    const t = s.topics.find((x) => x.id === c.topic);
    if (!t || t.state === "archived") continue;
    const at = reopenIndex(s.slots, c.topic, c.index);
    if (at < 0) {
      toast("No free slot to reopen it in");
      closedSlots.push(c);
      return true;
    }
    void (async () => {
      if (!s.slots.includes(c.topic)) {
        const next = s.slots.slice();
        next[at] = c.topic;
        await putSlots(next);
        if (c.pinned) {
          try {
            applySlots(await api.pinSlot(at, true));
          } catch {
            return openTopic(c.topic);
          }
        }
      }
      openTopic(c.topic);
    })();
    return true;
  }
  return false;
}

export async function unpinSlot(i: number) {
  try {
    if (getState().pinned[i]) applySlots(await api.pinSlot(i, false));
  } catch {
    return;
  }
  await putSlots(unpin(getState().slots, i));
}

export async function swapSlots(a: number, b: number) {
  const s = getState();
  try {
    if (s.pinned[a]) await api.pinSlot(a, false);
    if (s.pinned[b]) await api.pinSlot(b, false);
  } catch {
    return;
  }
  await putSlots(swap(s.slots, a, b));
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

export function openTriage() {
  const s = getState();
  const tri = startTriage(s.items, currentTopicId(s));
  if (tri) set({ triage: tri, modal: "triage" });
}

export function setRail(on: boolean) {
  set({ rail: on });
}

export function openAgents(key?: string) {
  if (key) {
    set({ agSel: key, agPhone: false });
    return;
  }
  showSide("agents");
}

export function showSide(tab: SideTab) {
  const s = getState();
  const mobile = window.matchMedia("(max-width:767px)").matches;
  const sideViews = s.current === null ? s.sideViews : withSideView(s.sideViews, s.current, tab);
  set(mobile ? { sideViews, agPhone: true, agSel: null } : { sideViews, agSel: null });
  saveLocal("nier-side-view", JSON.stringify(sideViews));
}

export function openTopicInfo() {
  set({ modal: "info" });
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

export function setTheme(t: ThemeChoice) {
  set({ theme: t });
  const root = document.documentElement;
  if (t === "auto") root.removeAttribute("data-theme");
  else root.setAttribute("data-theme", t);
  saveLocal("nier-theme", t);
}

export function loadTheme() {
  setTheme((loadLocal("nier-theme") as ThemeChoice) || "auto");
  const prefs = parsePrefs(loadLocal("nier-prefs"));
  applyPrefs(prefs);
  set({ prefs, detail: prefs.detailOpen });
}

function applyPrefs(p: Prefs) {
  const root = document.documentElement;
  const g = GLASS[p.glass];
  if (g) {
    root.setAttribute("data-glass", p.glass);
    root.style.setProperty("--glass-bg", `${g.bg}%`);
    root.style.setProperty("--glass-surface", `${g.surface}%`);
  } else {
    root.removeAttribute("data-glass");
    root.style.removeProperty("--glass-bg");
    root.style.removeProperty("--glass-surface");
  }
  root.style.fontSize = `${TEXT_PX[p.textSize]}px`;
  root.toggleAttribute("data-wide-chat", p.wideChat);
  if (api.isDesktop()) void import("@tauri-apps/api/core").then((m) => m.invoke("set_window_blur", { blur: p.blur })).catch(() => undefined);
}

export function setPref<K extends keyof Prefs>(key: K, value: Prefs[K]) {
  const prefs = { ...getState().prefs, [key]: value };
  set(key === "detailOpen" ? { prefs, detail: value as boolean } : { prefs });
  applyPrefs(prefs);
  saveLocal("nier-prefs", JSON.stringify(prefs));
}

export function toggleWideChat() {
  setPref("wideChat", !getState().prefs.wideChat);
}

export function showSettings(on: boolean) {
  set({ view: on ? "settings" : "chat", modal: null });
}

export function toggleDetail() {
  set((s) => ({ detail: !s.detail }));
}

export function refreshStats() {
  api.getStats().then((stats) => set({ stats })).catch(() => undefined);
}

export function showStats(on: boolean) {
  set({ view: on ? "stats" : "chat" });
  if (on) refreshStats();
}

let beforeChat: number | null = null;

export async function toggleChat() {
  const s = getState();
  const cur = currentThread(s);
  const onChat = !!cur && isChatTopic(cur.topic);
  set({ modal: null, view: "chat" });
  if (onChat) {
    if (beforeChat !== null && findThread(getState().topics, beforeChat)) await openThread(beforeChat);
    focusComposer();
    return;
  }
  if (cur) beforeChat = cur.thread.id;
  const chat = s.topics.find(isChatTopic);
  const wait = chat ? nextWait(waitTargets(chat, s.items, s.picks), waitLast, s.current) : null;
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
  if (cur && !isChatTopic(cur.topic)) beforeChat = cur.thread.id;
  const thread = await chatThread();
  if (thread === null) return;
  const old = drafts.get(thread).trim();
  const draft = old ? `${old}\n${text}` : text;
  drafts.set(thread, draft);
  set({ modal: null, view: "chat" });
  await openThread(thread);
  setTimeout(() => window.dispatchEvent(new CustomEvent("nier-fill-composer", { detail: draft })), 50);
}

function focusComposer() {
  setTimeout(() => document.getElementById("msgbox")?.focus(), 0);
}

export function showSort() {
  set({ view: "sort", modal: null, sortTab: "proposals" });
}

export function showApplied() {
  set({ view: "sort", modal: null, sortTab: "applied" });
}

export function startMove() {
  const cur = currentThread(getState());
  if (!cur) return;
  set({ pickTarget: { thread: cur.thread.id }, modal: "switcher", switcherNeeds: false, assignSlot: null });
}

export function cancelPick() {
  set({ pickTarget: null, modal: null });
}

export function startRoutePick(item: Item, text?: string) {
  set({ pickTarget: { route: item.id, text }, modal: "switcher", switcherNeeds: false, assignSlot: null });
}

export async function sendRoute(item: Item, topicId?: number, text?: string) {
  set((s) => ({ picks: setPick(s.picks, item.id, { ans: "send", label: "Send", note: "", pending: true }), pickTarget: null, modal: s.pickTarget ? null : s.modal }));
  try {
    const done = await api.answerItem(item.id, routeAnswer(topicId, text));
    applyItem(done);
    resultToast(done);
  } catch (e) {
    set((s) => ({ picks: clearPick(s.picks, item.id) }));
    toast(`Not sent: ${fail(e)}`);
  }
}

export async function loadLaposte() {
  try {
    set({ laposte: await api.getLaposte() });
  } catch {
    return;
  }
}

export function startLapostePick(item: Item) {
  set({ pickTarget: { laposte: item.id }, modal: "switcher", switcherNeeds: false, assignSlot: null });
}

export async function answerLaposte(item: Item, body: ItemAnswerIn): Promise<boolean> {
  try {
    const done = await api.answerItem(item.id, body);
    applyItem(done);
    if (done.result) resultToast(done);
    else toast(body.choice === "later" ? `Back ${body.text ?? "in 1 h"}` : body.choice === "reply" ? "Reply sent" : (done.closed?.line ?? "Done"));
    return true;
  } catch (e) {
    toast(`Not done: ${fail(e)}`);
    return false;
  }
}

export async function dismissLaposte(item: Item) {
  try {
    applyItem(await api.dismissItem(item.id));
    toast("Dismissed");
  } catch (e) {
    toast(`Not done: ${fail(e)}`);
  }
}

export async function chooseMoveTarget(topic: Topic) {
  const pt = getState().pickTarget;
  if (!pt) return;
  if ("laposte" in pt) {
    const item = getState().items.find((i) => i.id === pt.laposte);
    set({ pickTarget: null, modal: null });
    if (item) await answerLaposte(item, laposteAnswer.send(topic.id));
    return;
  }
  if ("route" in pt) {
    const item = getState().items.find((i) => i.id === pt.route);
    if (item) await sendRoute(item, topic.id, pt.text);
    else set({ pickTarget: null, modal: null });
    return;
  }
  try {
    const out = await api.moveThread(pt.thread, topic.id, true);
    set({ move: { thread: pt.thread, topicId: topic.id, topicName: topic.name, out }, pickTarget: null, modal: "move" });
  } catch (e) {
    set({ pickTarget: null, modal: null });
    toast(`Cannot move: ${fail(e)}`);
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

function saveLastThreads() {
  const last = Object.fromEntries(Object.entries(getState().lastThread).filter(([k, v]) => Number(k) > 0 && v > 0));
  saveLocal("nier-last-thread", JSON.stringify(last));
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
    current: st.current === fromThread ? toThread : st.current,
    forms: fromTopic === null ? st.forms : rekey(st.forms, fromTopic, toTopic),
    lastThread: Object.fromEntries(
      Object.entries(rekey(st.lastThread, fromTopic ?? 0, toTopic)).map(([k, v]) => [k, v === fromThread ? toThread : v]),
    ),
  }));
  if (getState().current === toThread) saveLocal("nier-thread", String(toThread));
  saveLastThreads();
}

function afterCreation() {
  creating--;
  if (creating === 0 && refreshWanted) {
    refreshWanted = false;
    void refresh();
  }
}

function failCreation(kind: "topic" | "thread", name: string, localTopic: number | null, localThread: number, back: number | null, e: unknown) {
  creations.delete(localThread);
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
  const localTopic = pendingSeq--;
  const localThread = pendingSeq--;
  const topic = pendingTopic(localTopic, localThread, name, engine, Date.now());
  set((s) => ({ topics: [...s.topics, topic], modal: null, assignSlot: null, retryName: null }));
  void openThread(localThread);
  focusComposer();
  creating++;
  const job = api
    .createTopic({ name: name.trim(), kind: "task", engine })
    .then((made) => {
      const real = made.threads[0]?.id;
      if (real === undefined) throw new Error("the server returned no thread");
      set((st) => ({ topics: settleTopic(st.topics, localTopic, made) }));
      moveLocalState(localThread, real, localTopic, made.id);
      creations.delete(localThread);
      if (slot !== null) void placeTopic(made.id, slot);
      return real;
    });
  creations.set(localThread, job);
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

export function createThreadNamed(title: string, engine: string) {
  const cur = currentThread(getState());
  if (!cur) return;
  const prev = cur.thread.id;
  const topicId = cur.topic.id;
  const localThread = pendingSeq--;
  const thread = pendingThread(localThread, topicId, title, engine, Date.now());
  set((s) => ({ topics: withPendingThread(s.topics, topicId, thread), modal: null, retryName: null }));
  void openThread(localThread);
  focusComposer();
  creating++;
  const job = api
    .createTopic({ name: title.trim(), kind: "task", parent_topic: topicId, engine })
    .then((made) => {
      const real = made.threads.find((t) => t.title === title.trim());
      if (!real) throw new Error("the server returned no thread");
      set((st) => ({ topics: settleThread(st.topics, localThread, made) }));
      moveLocalState(localThread, real.id, null, made.id);
      creations.delete(localThread);
      return real.id;
    });
  creations.set(localThread, job);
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

export function loadPreview(id: number) {
  if (getState().previews[id] !== undefined) return;
  api
    .previewItem(id)
    .then((p) => set((s) => ({ previews: { ...s.previews, [id]: p.summary } })))
    .catch(() => undefined);
}

function resultToast(item: Item) {
  const r = item.result;
  if (!r || item.closed?.fail) return;
  const name = r.name ?? "";
  const text = item.kind === "route" || item.laposte ? `Sent to ${name}` : r.created ? `Created ${name}` : r.summary;
  const thread = r.thread_id ?? null;
  const topic = r.topic_id ?? null;
  void refresh();
  const open = async () => {
    if (thread !== null) {
      if (!findThread(getState().topics, thread)) await refresh();
      await openThread(thread);
    } else if (topic !== null) {
      if (!getState().topics.some((t) => t.id === topic)) await refresh();
      openTopic(topic);
    }
  };
  toast(text, thread !== null || topic !== null ? { label: "Open", run: () => void open() } : undefined);
}

function formOf(topic: number) {
  return getState().forms[topic] ?? initialForm();
}

function setForm(topic: number, f: FormState, msg?: string) {
  set((s) => ({ forms: { ...s.forms, [topic]: { ...f, msg } } }));
}

function promptCtx() {
  const s = getState();
  const t = currentTopicId(s);
  if (t === null) return null;
  const list = blockersOf(s, t);
  const form = formOf(t);
  return { t, list, form, item: list[form.idx] as Item | undefined };
}

const NEED_TEXT = "Type your answer first, or pick an option";

function advanceForm(t: number, list: Item[], next: FormState) {
  const item = list[next.idx];
  if (item && !isAnswered(item, next) && wantsFree(item, next)) {
    setForm(t, next, NEED_TEXT);
    return;
  }
  if (item?.form && sendsAlone(item)) {
    setForm(t, next);
    void sendForm(t, item.form.parent);
    return;
  }
  if (isLone(list) && item && isAnswered(item, next)) {
    setForm(t, next);
    void sendAnswers();
    return;
  }
  if (isLone(list)) {
    setForm(t, next);
    return;
  }
  setForm(t, go(next, list.length, 1));
}

const isLone = (list: Item[]): boolean => list.length === 1 && !list[0].form?.multi;

export function promptGo(delta: number) {
  const c = promptCtx();
  if (c && !isLone(c.list)) setForm(c.t, go(c.form, c.list.length, delta));
}

export function promptCommentEnter() {
  const c = promptCtx();
  if (!c) return;
  if (!isLone(c.list)) {
    promptGo(1);
    return;
  }
  if (c.item && isAnswered(c.item, c.form)) void sendAnswers();
  else setForm(c.t, c.form, "Pick an option first");
}

export function promptTab(idx: number) {
  const c = promptCtx();
  if (c) setForm(c.t, goTo(c.form, c.list.length, idx));
}

export function promptSelect(i: number) {
  const c = promptCtx();
  if (!c?.item || i >= choicesOf(c.item).length) return;
  if (choicesOf(c.item)[i].next) {
    advanceForm(c.t, c.list, c.form);
    return;
  }
  setForm(c.t, select(c.form, c.list, i));
}

export function promptConfirm() {
  const c = promptCtx();
  if (!c?.item || c.item.kind === "script") return;
  const { t, list, form, item } = c;
  const cs = choicesOf(item);
  const i = cursorOf(form, item);
  if (i >= cs.length) {
    void promptChat(item);
    return;
  }
  const text = !!(form.answers[item.id]?.free ?? "").trim();
  if (item.form?.multi) {
    if (cs[i].next) advanceForm(t, list, form);
    else setForm(t, select(form, list, i));
    return;
  }
  const next = select(form, list, i);
  if (cs[i].free && !text) setForm(t, next);
  else advanceForm(t, list, next);
}

export function promptPick(i: number) {
  const c = promptCtx();
  if (!c?.item || c.item.kind === "script") return;
  const { t, list, form, item } = c;
  if (choicesOf(item)[i]?.next) {
    advanceForm(t, list, form);
    return;
  }
  const next = select(form, list, i);
  if (choicesOf(item)[i]?.free || item.form?.multi) setForm(t, next);
  else advanceForm(t, list, next);
}

export function promptCursor(dir: 1 | -1) {
  const c = promptCtx();
  if (c) setForm(c.t, moveCursor(c.form, c.list, dir));
}

export function promptFree(itemId: number, text: string) {
  const c = promptCtx();
  if (c) setForm(c.t, typeFree(c.form, c.list, itemId, text));
}

export function promptTypeOther(ch: string) {
  const c = promptCtx();
  if (c) setForm(c.t, typeOther(c.form, c.list, ch));
}

export function promptFreeConfirm() {
  const c = promptCtx();
  if (!c?.item) return;
  if (!(c.form.answers[c.item.id]?.free ?? "").trim()) {
    setForm(c.t, c.form, NEED_TEXT);
    return;
  }
  advanceForm(c.t, c.list, c.form);
}

export function promptLeaveField(up: boolean, down = false) {
  const c = promptCtx();
  document.getElementById("prompt")?.focus();
  if (!c?.item || !(up || down)) return;
  const other = choicesOf(c.item).findIndex((x) => x.free);
  if (up && other > 0) setForm(c.t, setCursor(c.form, c.item, other - 1));
  if (down && other >= 0) setForm(c.t, moveCursor(c.form, c.list, 1));
}

export function promptReviewMove(dir: 1 | -1) {
  const c = promptCtx();
  if (c) setForm(c.t, moveReview(c.form, c.list.length, dir));
}

export function promptSubmit() {
  const c = promptCtx();
  if (!c) return;
  const { t, list, form } = c;
  if (form.idx >= list.length && form.rcur !== undefined) {
    setForm(t, goTo(form, list.length, form.rcur));
    return;
  }
  const gap = firstGap(list, form);
  if (gap === null) {
    void sendAnswers();
    return;
  }
  setForm(t, goTo(form, list.length, gap), "Answer this question first");
}

export function promptClamp() {
  const c = promptCtx();
  if (!c) return;
  const f = clampIdx(c.form, isLone(c.list) ? 0 : c.list.length);
  if (f !== c.form) setForm(c.t, f);
}

export async function sendAnswers() {
  const s = getState();
  const t = currentTopicId(s);
  if (t === null) return;
  const list = blockersOf(s, t);
  const form = formOf(t);
  const ready = readyAnswers(list, form);
  const forms = formSends(list, form);
  if (!ready.length && !forms.length) return;
  setForm(t, afterSend(form, [...ready.map((r) => r.item.id), ...forms.flatMap((f) => f.ids)]));
  const ids = [...forms.map((f) => f.parent), ...ready.map((r) => r.item.id)];
  setSending(ids, true);
  try {
    for (const f of forms) await commitForm(f);
    for (const r of ready) {
      await commitAnswer(r.item, { ans: r.choice.ans ?? "", label: r.choice.label, note: r.choice.free ? r.text : r.comment }, payloadFor(r.item, r));
    }
  } finally {
    setSending(ids, false);
  }
}

async function sendForm(t: number, parentId: number) {
  const f = formSends(blockersOf(getState(), t), formOf(t)).find((x) => x.parent === parentId);
  if (!f) return;
  setForm(t, afterSend(formOf(t), f.ids));
  await commitForm(f);
}

async function commitForm(f: ReturnType<typeof formSends>[number]) {
  const parent = getState().items.find((i) => i.id === f.parent);
  if (!parent) return;
  await commitAnswer(parent, { ans: "", label: Object.values(f.answers).join(" / "), note: "" }, { answers: f.answers });
}

export async function promptChat(item: Item) {
  const f = item.form;
  if (!f) return;
  const parent = getState().items.find((i) => i.id === f.parent);
  if (!parent) return;
  const t = currentTopicId(getState());
  if (t !== null) {
    const form = formOf(t);
    const ids = expandForms([parent]).map((p) => p.id);
    setForm(t, afterSend(form, ids));
  }
  await commitAnswer(parent, { ans: "", label: "Chat about this", note: "" }, { note: CHAT_TEXT });
  setTimeout(() => document.getElementById("msgbox")?.focus(), 0);
}

export function chooseMode(mode: PermMode) {
  const cur = currentThread(getState());
  if (cur) void applyMode(cur.thread.id, mode);
}

export function openPerms() {
  set({ modal: "perms" });
}

export async function removeRule(topic: number, rule: number): Promise<string | null> {
  try {
    const out = await api.removePermRule(topic, rule);
    return out.applies ?? null;
  } catch (e) {
    toast(`Rule not removed: ${fail(e)}`);
    return null;
  }
}

export async function askSide(thread: number, question: string) {
  set({ modal: "side", side: { thread, question } });
  try {
    const out = await api.askSide(thread, question);
    const cur = getState().side;
    if (cur && cur.question === question) set({ side: { ...cur, answer: out.answer } });
  } catch (e) {
    const cur = getState().side;
    if (cur && cur.question === question) set({ side: { ...cur, error: fail(e) } });
  }
}

function setSending(ids: number[], on: boolean) {
  set((s) => {
    const sending = { ...s.sending };
    for (const id of ids) {
      if (on) sending[id] = true;
      else delete sending[id];
    }
    return { sending };
  });
}

async function endedItemState(item: Item): Promise<string | undefined> {
  const ended = await api.closedItems(item.topic_id).catch(() => []);
  return ended.find((c) => c.id === item.id)?.state;
}

async function commitAnswer(item: Item, pick: Pick, payload?: ItemAnswerIn) {
  const body: ItemAnswerIn = payload ?? (pick.ans ? { choice: pick.ans, note: pick.note || undefined } : { note: pick.note });
  setSending([item.id], true);
  try {
    applyItem(await api.answerItem(item.id, body));
  } catch (e) {
    if (e instanceof api.ApiError && e.status === 409) {
      const what = item.kind === "question" ? "question" : "request";
      const state = await endedItemState(item);
      set((st) => ({ items: st.items.filter((i) => i.id !== item.id) }));
      const why = state === "dismissed" ? "was already dismissed" : state === "closed" ? "was already answered" : "is no longer open";
      toast(`This ${what} ${why}`);
    } else {
      toast(`Answer not sent: ${fail(e)}`);
    }
    return;
  } finally {
    setSending([item.id], false);
  }
  const after = getState().items.find((i) => i.id === item.id);
  if (!after || (after.closed && !after.closed.fail)) {
    set((st) => ({ items: st.items.filter((i) => i.id !== item.id) }));
  }
  const closed = { line: closedLine(item, pick), fail: false, blocking: item.blocking, log: [] as string[] };
  if (currentTopicId(getState()) === item.topic_id && (item.kind === "permission" || item.kind === "question")) {
    const ev = getState().events[item.thread_id] ?? [];
    if (!ev.some((e) => e.kind === "flow" && e.body.item_id === item.id)) {
      localEvent(item.thread_id, "flow", { item_id: item.id, line: closed.line, state: "sent" }, "system");
    }
  }
}

export async function pickItem(item: Item, choiceIndex: number, note: string) {
  const c = rowChoices(item)[choiceIndex];
  if (!c) return;
  const pick = { ans: c.ans, label: c.label, note, pending: true };
  set((s) => ({ picks: setPick(s.picks, item.id, pick), openItemId: null, noteOpenId: null }));
  if (item.blocking) return;
  try {
    const done = await api.answerItem(item.id, { choice: c.ans, note: note || undefined });
    applyItem(done);
    resultToast(done);
  } catch (e) {
    set((s) => ({ picks: clearPick(s.picks, item.id) }));
    toast(`Answer not saved: ${fail(e)}`);
  }
}

export async function unpick(id: number) {
  const item = getState().items.find((i) => i.id === id);
  set((s) => ({ picks: clearPick(s.picks, id) }));
  if (item && item.state === "selected") {
    try {
      applyItem(await api.undoItem(id));
    } catch (e) {
      toast(`Could not undo: ${fail(e)}`);
    }
  }
}

async function commitPicks(sends: { item: Item; pick: Pick }[]) {
  for (const { item, pick } of sends) {
    set((s) => ({ picks: clearPick(s.picks, item.id) }));
    await commitAnswer(item, pick);
  }
}

export async function sendQueued(topic: number) {
  try {
    await api.sendTopicItems(topic);
  } catch (e) {
    toast(`Could not send: ${fail(e)}`);
  }
}

export async function sendTopic(topic: number) {
  const s = getState();
  await commitPicks(planSendBlocking(s.items, s.picks, topic));
}

export async function runScript(item: Item) {
  if (item.run) return;
  set((s) => ({ openItemId: null, itemNote: { ...s.itemNote, [item.id]: "" } }));
  try {
    applyItem(await api.runItem(item.id));
  } catch (e) {
    const status = e instanceof api.ApiError ? e.status : 0;
    const note = status === 409 && item.sudo ? "needs the system password dialog, not available yet" : fail(e);
    set((s) => ({ itemNote: { ...s.itemNote, [item.id]: note } }));
  }
}

export function dismissItem(id: number) {
  set((s) => ({ items: s.items.filter((i) => i.id !== id) }));
  void api.dismissItem(id).catch(() => undefined);
}

function flashItem(id: number) {
  set({ newItemId: id });
  setTimeout(() => {
    if (getState().newItemId === id) set({ newItemId: null });
  }, 7000);
}

function revealRow(id: number) {
  requestAnimationFrame(() => document.querySelector(`.ri[data-id="${id}"]`)?.scrollIntoView({ block: "center" }));
}

function showClosedItem(id: number) {
  set({ closedFocus: id, modal: "closed", switcherNeeds: false, assignSlot: null, rewindPick: null });
  flashItem(id);
}

function showOpenItem(item: Item) {
  const route = routeItem(item, currentTopicId(getState()));
  if (route === "closed") return showClosedItem(item.id);
  if (route === "wait") return openWaitItem(item);
  if (route === "agent") {
    if (item.topic_id !== currentTopicId(getState())) void openThread(item.thread_id);
    showSide("agents");
    toast(`Item #${item.id} is a to-do the agent keeps, under Tasks`);
    return;
  }
  if (route === "later") {
    const wrap = document.getElementById("laterWrap");
    const chip = document.getElementById("laterChip");
    if (wrap && wrap.offsetParent !== null && chip?.getAttribute("aria-expanded") !== "true") chip?.click();
  }
  set({ view: "chat", modal: null, openItemId: item.id, railCur: item.id, ...(route === "rail" && { rail: true }) });
  flashItem(item.id);
  revealRow(item.id);
}

/** Opens the item a message names: its row in the right column when open, the Closed list when closed. */
export async function openItemRef(id: number) {
  const known = getState().items.find((i) => i.id === id);
  if (known) return showOpenItem(known);
  try {
    const open = (await api.listItems()).find((i) => i.id === id);
    if (open) {
      set((s) => ({ items: [open].concat(s.items) }));
      return showOpenItem(open);
    }
    if ((await api.closedItems()).some((c) => c.id === id)) return showClosedItem(id);
  } catch (e) {
    toast(`Could not look up item #${id}: ${fail(e)}`);
    return;
  }
  toast(`Item #${id} not found`);
}

export function toggleOpenItem(id: number) {
  set((s) => ({ openItemId: s.openItemId === id ? null : id, railCur: id }));
}

export function triPick(i: number) {
  const s = getState();
  if (!s.triage) return;
  const item = s.items.find((t) => t.id === s.triage!.queue[s.triage!.i]);
  if (!item || item.kind === "script") return;
  pickItem(item, i, "");
  set((st) => ({ triage: st.triage ? advance(st.triage) : null }));
}

export function triSkip() {
  set((s) => ({ triage: s.triage ? advance(s.triage) : null }));
}

export function triBack() {
  set((s) => ({ triage: s.triage ? back(s.triage) : null }));
}

export async function triSend() {
  const s = getState();
  if (!s.triage || !pickedCount(s.triage, s.picks)) return;
  const sends = s.triage.queue
    .map((id) => s.items.find((t) => t.id === id))
    .filter((t): t is Item => !!t && !!s.picks[t.id])
    .map((item) => ({ item, pick: s.picks[item.id] }));
  set({ triage: null, modal: null });
  await commitPicks(sends);
}

export function triDismiss() {
  const s = getState();
  if (!s.triage) return;
  const id = s.triage.queue[s.triage.i];
  const item = s.items.find((t) => t.id === id);
  if (item) dismissItem(item.id);
  set((st) => ({ triage: st.triage ? advance(st.triage) : null }));
}

export async function triRun() {
  const s = getState();
  if (!s.triage) return;
  const item = s.items.find((t) => t.id === s.triage!.queue[s.triage!.i]);
  if (item) void runScript(item);
  set((st) => ({ triage: st.triage ? advance(st.triage) : null }));
}

export async function changeEngine(topicId: number, threadId: number, engine: string) {
  const patch = (value: string) => set((s) => ({ topics: s.topics.map((t) => (t.id === topicId ? { ...t, threads: t.threads.map((x) => (x.id === threadId ? { ...x, engine: value } : x)) } : t)) }));
  const before = findThread(getState().topics, threadId)?.thread.engine;
  if (before === undefined || before === engine) return;
  patch(engine);
  try {
    const r = await api.setEngine(threadId, engine);
    if (r.engine !== engine) patch(r.engine);
  } catch (e) {
    patch(before);
    toast(`Not changed: ${fail(e)}`);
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
