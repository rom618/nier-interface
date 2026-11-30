import * as api from "../api/client";
import { adaptEvent, adaptPending } from "../api/adapt";
import * as pr from "../api/pending-routes";
import { openStream } from "../api/stream";
import type {
  AnswerIn,
  ConversationEvent,
  Item,
  PermMode,
  StreamMessage,
  WorkerState,
  Thread,
  Topic,
} from "../api/types";
import { mergeEvent } from "../logic/events";
import {
  type Pick,
  clearPick,
  closedLine,
  planSendBlocking,
  planSendQueued,
  rowChoices,
  setPick,
} from "../logic/outbox";
import {
  afterSend,
  clampIdx,
  go,
  goTo,
  initialForm,
  moveCursor,
  payloadFor,
  readyAnswers,
  select,
  setFree,
} from "../logic/promptForm";
import { ensureSlot, moveToFree, normalize, pin, swap, unpin } from "../logic/slots";
import { defaultThread, findThread, workerTurnUpdate } from "../logic/threads";
import { advance, back, pickedCount, startTriage } from "../logic/triage";
import { blockersOf, currentThread, currentTopicId } from "./selectors";
import { type Modal, type ThemeChoice, getState, loadLocal, saveLocal, set } from "./store";

const PERM_MODES: PermMode[] = ["default", "accept edits", "plan", "auto"];
let localId = -1;
let stream: { close(): void } | null = null;

function fail(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

export function toast(text: string) {
  const key = Date.now();
  set({ toast: { text, key } });
  setTimeout(() => {
    if (getState().toast?.key === key) set({ toast: null });
  }, 4200);
}

async function loadItems(): Promise<Item[]> {
  const topics = getState().topics;
  const topicOf = (thread: number) => topics.find((t) => t.threads.some((x) => x.id === thread))?.id ?? null;
  const out: Item[] = [];
  try {
    for (const p of await api.listPending()) {
      const item = adaptPending(p, topicOf);
      if (item) out.push(item);
    }
  } catch {
    return out;
  }
  try {
    for (const i of await pr.getItems()) if (!out.some((o) => o.id === i.id)) out.push(i);
  } catch {
    return out;
  }
  return out;
}

async function loadWorkers() {
  try {
    const snap = await pr.getWorkers();
    const workers: Record<number, WorkerState> = {};
    const turn: Record<number, boolean> = {};
    for (const [id, w] of Object.entries(snap)) {
      workers[Number(id)] = w.state;
      turn[Number(id)] = w.turn;
    }
    set({ workers, turn });
  } catch {
    return;
  }
}

export async function init() {
  try {
    const topics = await api.listTopics();
    set({ topics });
    const items = await loadItems();
    set({ items });
    await loadWorkers();
    let slots = normalize([]);
    try {
      slots = normalize((await pr.getSlots()).slots);
    } catch {
      topics.filter((t) => t.state === "active").slice(0, 20).forEach((t) => (slots = ensureSlot(slots, t.id)));
    }
    const blocked = new Set(items.filter((i) => i.blocking && !i.closed).map((i) => i.topic_id));
    blocked.forEach((id) => (slots = ensureSlot(slots, id)));
    set({ slots });
    pr.getUsage().then((usage) => set({ usage })).catch(() => undefined);
    pr.getStats().then((stats) => set({ stats })).catch(() => undefined);
    const first = pickStart(topics, slots);
    set({ loaded: true, loadError: null, rail: !window.matchMedia("(max-width:767px)").matches });
    if (first !== null) await openThread(first);
  } catch (e) {
    set({ loaded: true, loadError: fail(e) });
  }
  stream?.close();
  stream = openStream(handleStream, (live) => {
    const was = getState().live;
    set({ live });
    if (live && !was) void refresh();
  });
}

function pickStart(topics: Topic[], slots: (number | null)[]): number | null {
  const saved = Number(loadLocal("nier-thread"));
  if (saved && findThread(topics, saved)) return saved;
  const first = topics.find((t) => t.id === slots[0]) ?? topics.find((t) => t.state === "active") ?? topics[0];
  return first ? defaultThread(first, undefined) : null;
}

export async function refresh() {
  try {
    const topics = await api.listTopics();
    set({ topics });
    set({ items: await loadItems() });
    await loadWorkers();
    const cur = getState().current;
    if (cur !== null) await loadThread(cur, true);
  } catch {
    return;
  }
}

export function stopStream() {
  stream?.close();
  stream = null;
}

async function loadThread(id: number, force = false) {
  const s = getState();
  if (force || !s.events[id]) {
    try {
      const events = await api.listEvents(id);
      set((st) => ({ events: { ...st.events, [id]: events.slice().sort((a, b) => a.seq - b.seq) } }));
    } catch (e) {
      toast(`Could not load the conversation: ${fail(e)}`);
    }
  }
  pr.getActivity(id)
    .then((a) => set((st) => ({ activity: { ...st.activity, [id]: a } })))
    .catch(() => undefined);
  pr.getSubAgents(id)
    .then((agents) => set((st) => ({ subagents: { ...st.subagents, [id]: agents } })))
    .catch(() => undefined);
}

export async function openThread(id: number) {
  const f = findThread(getState().topics, id);
  if (!f) return;
  saveLocal("nier-thread", String(id));
  set((s) => ({
    turn: { ...s.turn, [id]: false },
    current: id,
    view: "chat",
    agSel: null,
    modal: null,
    lastThread: { ...s.lastThread, [f.topic.id]: id },
    forms: { ...s.forms, [f.topic.id]: { ...(s.forms[f.topic.id] ?? initialForm()), idx: 0 } },
  }));
  await loadThread(id);
}

export function openTopic(topicId: number) {
  const s = getState();
  const topic = s.topics.find((t) => t.id === topicId);
  if (!topic) return;
  const id = defaultThread(topic, s.lastThread[topicId]);
  if (id !== null) void openThread(id);
}

export function openSlot(index: number) {
  const t = getState().slots[index];
  if (t) openTopic(t);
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
    const prev = (s.events[ev.thread_id] ?? []).filter(
      (e) => !(ev.kind === "flow" && e.kind === "flow" && e.id < 0 && e.body.item_id === ev.body.item_id),
    );
    return { events: { ...s.events, [ev.thread_id]: mergeEvent(prev, ev) } };
  });
  if (ev.kind === "assistant_text") setLastLine(ev.thread_id, ev.body.text);
}

export function applyItem(item: Item) {
  const s = getState();
  const isCurrent = currentTopicId(s) === item.topic_id;
  const known = s.items.some((i) => i.id === item.id);
  if (item.closed && isCurrent && !item.closed.fail) {
    set({ items: s.items.filter((i) => i.id !== item.id) });
    return;
  }
  const items = known ? s.items.map((i) => (i.id === item.id ? item : i)) : [item].concat(s.items);
  let slots = s.slots;
  if (!known && item.blocking && !item.closed) slots = ensureSlot(slots, item.topic_id);
  set({ items, slots });
  if (slots !== s.slots) void pr.putSlots(slots).catch(() => undefined);
  if (!known && !item.closed && !isCurrent) announceNew(item);
  if (item.closed && !item.closed.fail) {
    setTimeout(() => set((st) => ({ items: st.items.filter((i) => i.id !== item.id || !i.closed) })), 10000);
  }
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

async function refreshPending() {
  const real = await loadItems();
  let fresh: Item[] = [];
  const before = getState().slots;
  set((s) => {
    const extra = s.items.filter((i) => i.kind !== "permission" && i.kind !== "question");
    const keep = real.filter((r) => !extra.some((e) => e.id === r.id));
    const closedKeep = s.items.filter((i) => i.closed && !keep.some((k) => k.id === i.id) && !extra.some((e) => e.id === i.id));
    const merged = keep.concat(extra, closedKeep);
    const known = new Set(s.items.map((i) => i.id));
    fresh = merged.filter((i) => !known.has(i.id) && !i.closed);
    let slots = s.slots;
    fresh.filter((i) => i.blocking).forEach((i) => (slots = ensureSlot(slots, i.topic_id)));
    return { items: merged, slots };
  });
  const after = getState();
  if (after.slots !== before) void pr.putSlots(after.slots).catch(() => undefined);
  const other = fresh.find((i) => i.topic_id !== currentTopicId(after));
  if (other) announceNew(other);
}

export function handleStream(m: StreamMessage) {
  switch (m.type) {
    case "event": {
      const ev = adaptEvent(m.data.event);
      if (ev) applyEvent(ev);
      break;
    }
    case "pending":
      void refreshPending();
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
      set((s) => ({ subagents: { ...s.subagents, [m.data.thread_id]: m.data.agents } }));
      break;
    case "slots":
      set({ slots: normalize(m.data.slots) });
      break;
    case "usage":
      set({ usage: m.data });
      break;
    case "worker":
      set((s) => ({
        workers: { ...s.workers, [m.data.thread_id]: m.data.state },
        turn: workerTurnUpdate(s.workers[m.data.thread_id], m.data.state, s.turn, m.data.thread_id),
      }));
      break;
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

export async function sendComposer(text: string, shell: boolean): Promise<boolean> {
  const s = getState();
  const cur = currentThread(s);
  if (!cur) return false;
  const v = text.trim();
  if (!v) return false;
  const topicId = cur.topic.id;
  if (v.startsWith("/") && !shell) return runSlash(v, cur.thread.id);
  await sendQueued(topicId);
  try {
    const out = await api.sendMessage(cur.thread.id, { text: shell ? `!${v}` : v });
    const list = getState().events[cur.thread.id] ?? [];
    const act = getState().activity[cur.thread.id];
    const seq = (list.length ? list[list.length - 1].seq : 0) + 1;
    applyEvent({
      id: out.event_id,
      thread_id: cur.thread.id,
      seq,
      ts: Date.now(),
      kind: "user_text",
      role: "user",
      body: { text: v, shell, queued: !!act?.running },
    });
    set((st) => ({ turn: { ...st.turn, [cur.thread.id]: false } }));
    return true;
  } catch (e) {
    toast(`Message not sent: ${fail(e)}`);
    return false;
  }
}

async function runSlash(v: string, thread: number): Promise<boolean> {
  const [cmd, ...rest] = v.slice(1).split(/\s+/);
  const arg = rest.join(" ").trim().toLowerCase();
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

async function applyMode(thread: number, mode: PermMode) {
  const f = findThread(getState().topics, thread);
  if (!f) return;
  set((s) => ({ topics: s.topics.map((t) => (t.id === f.topic.id ? { ...t, perm_mode: mode } : t)) }));
  try {
    await pr.setPermMode(thread, mode);
  } catch {
    return;
  }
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
  if (!cur || !s.activity[cur.thread.id]?.running) return false;
  void api.interruptThread(cur.thread.id).catch((e) => toast(`Interrupt failed: ${fail(e)}`));
  return true;
}

export function backgroundIt() {
  const cur = currentThread(getState());
  if (cur) void pr.backgroundRunning(cur.thread.id).catch(() => undefined);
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
    let slots = getState().slots;
    if (allDone) {
      const i = slots.indexOf(cur.topic.id);
      if (i >= 0) slots = unpin(slots, i);
    } else slots = ensureSlot(slots, cur.topic.id);
    commitSlots(slots);
  } catch (e) {
    toast(`Could not change state: ${fail(e)}`);
  }
}

export function commitSlots(slots: (number | null)[]) {
  set({ slots });
  void pr.putSlots(slots).catch(() => undefined);
}

export const pinTopic = (id: number) => commitSlots(pin(getState().slots, id));
export const moveTopic = (id: number) => commitSlots(moveToFree(getState().slots, id));
export const unpinSlot = (i: number) => commitSlots(unpin(getState().slots, i));
export const swapSlots = (a: number, b: number) => commitSlots(swap(getState().slots, a, b));

export function setModal(modal: Modal, needs = false) {
  set({ modal, switcherNeeds: needs });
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
  set({ agMode: "open", agPhone: true });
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
}

export function toggleDetail() {
  set((s) => ({ detail: !s.detail }));
}

export function showStats(on: boolean) {
  set({ view: on ? "stats" : "chat" });
}

function formOf(topic: number) {
  return getState().forms[topic] ?? initialForm();
}

function setForm(topic: number, f: ReturnType<typeof initialForm>) {
  set((s) => ({ forms: { ...s.forms, [topic]: f } }));
}

export function promptGo(delta: number) {
  const s = getState();
  const t = currentTopicId(s);
  if (t === null) return;
  setForm(t, go(formOf(t), blockersOf(s, t).length, delta));
}

export function promptTab(idx: number) {
  const s = getState();
  const t = currentTopicId(s);
  if (t === null) return;
  setForm(t, goTo(formOf(t), blockersOf(s, t).length, idx));
}

export function promptSelect(i: number) {
  const s = getState();
  const t = currentTopicId(s);
  if (t === null) return;
  setForm(t, select(formOf(t), blockersOf(s, t), i));
}

export function promptCursor(dir: 1 | -1) {
  const s = getState();
  const t = currentTopicId(s);
  if (t === null) return;
  setForm(t, moveCursor(formOf(t), blockersOf(s, t), dir));
}

export function promptFree(itemId: number, text: string) {
  const t = currentTopicId(getState());
  if (t !== null) setForm(t, setFree(formOf(t), itemId, text));
}

export function promptClamp() {
  const s = getState();
  const t = currentTopicId(s);
  if (t === null) return;
  const f = formOf(t);
  const c = clampIdx(f, blockersOf(s, t).length);
  if (c !== f) setForm(t, c);
}

export async function sendAnswers() {
  const s = getState();
  const t = currentTopicId(s);
  if (t === null) return;
  const list = blockersOf(s, t);
  const form = formOf(t);
  const ready = readyAnswers(list, form);
  if (!ready.length) return;
  setForm(t, afterSend(form, ready.map((r) => r.item.id)));
  for (const r of ready) {
    await commitAnswer(r.item, { ans: r.text, label: r.choice.label, note: "" }, payloadFor(r.item, r));
  }
}

async function commitAnswer(item: Item, pick: Pick, payload?: AnswerIn) {
  const s = getState();
  const isCurrent = currentTopicId(s) === item.topic_id;
  const closed = { line: closedLine(item, pick), fail: false, blocking: item.blocking, log: [] as string[] };
  try {
    if (item.kind === "permission" || item.kind === "question") {
      const body =
        payload ??
        (item.kind === "permission"
          ? { allow: pick.label !== "Deny", choice: pick.ans }
          : { choice: pick.ans, text: pick.note || undefined });
      await api.answerPending(item.id, body);
    } else {
      await pr.answerItem(item.id, { choice: pick.ans, note: pick.note || undefined });
    }
  } catch (e) {
    toast(`Answer not sent: ${fail(e)}`);
    return;
  }
  if (isCurrent) {
    set((st) => ({ items: st.items.filter((i) => i.id !== item.id) }));
    const ev = getState().events[item.thread_id] ?? [];
    if (!ev.some((e) => e.kind === "flow" && e.body.item_id === item.id)) {
      localEvent(item.thread_id, "flow", { item_id: item.id, line: closed.line, state: "sent" }, "system");
    }
  } else {
    applyItem({ ...item, closed });
  }
}

export function pickItem(item: Item, choiceIndex: number, note: string) {
  const c = rowChoices(item)[choiceIndex];
  if (!c) return;
  set((s) => ({
    picks: setPick(s.picks, item.id, { ans: c.ans, label: c.label, note }),
    openItemId: null,
  }));
}

export function unpick(id: number) {
  set((s) => ({ picks: clearPick(s.picks, id) }));
}

async function commitPicks(sends: { item: Item; pick: Pick }[]) {
  for (const { item, pick } of sends) {
    set((s) => ({ picks: clearPick(s.picks, item.id) }));
    await commitAnswer(item, pick);
  }
}

export async function sendQueued(topic: number) {
  const s = getState();
  await commitPicks(planSendQueued(s.items, s.picks, topic));
}

export async function sendTopic(topic: number) {
  const s = getState();
  await commitPicks(planSendBlocking(s.items, s.picks, topic));
}

export async function runScript(item: Item) {
  if (item.run) return;
  set((s) => ({
    openItemId: null,
    items: s.items.map((i) =>
      i.id === item.id ? { ...i, run: { lines: item.sudo ? ["waiting for the system password dialog"] : [], state: "running" } } : i,
    ),
  }));
  try {
    await pr.runItem(item.id);
  } catch (e) {
    toast(`Could not run the script: ${fail(e)}`);
    set((s) => ({ items: s.items.map((i) => (i.id === item.id ? { ...i, run: null } : i)) }));
  }
}

export function dismissItem(id: number) {
  set((s) => ({ items: s.items.filter((i) => i.id !== id) }));
  void pr.dismissItem(id).catch(() => undefined);
}

export async function undoFlow(itemId: number, thread: number) {
  try {
    await pr.undoItem(itemId);
  } catch (e) {
    toast(`Could not undo: ${fail(e)}`);
    return;
  }
  set((s) => ({
    events: { ...s.events, [thread]: (s.events[thread] ?? []).filter((e) => !(e.kind === "flow" && e.body.item_id === itemId)) },
  }));
  void refresh();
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

export async function triRun() {
  const s = getState();
  if (!s.triage) return;
  const item = s.items.find((t) => t.id === s.triage!.queue[s.triage!.i]);
  if (item) void runScript(item);
  set((st) => ({ triage: st.triage ? advance(st.triage) : null }));
}
