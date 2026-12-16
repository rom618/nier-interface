import { type Prefs, GLASS, TEXT_PX, parsePrefs } from "../../logic/prefs";
import {
  type ConversationEvent,
  type Item,
  type AllHit,
  type Delivery,
  type ItemAnswerIn,
  type SlotsView,
  type PermMode,
} from "../../api/types";
import { type Pick, closedLine } from "../../logic/outbox";
import { type FormState, goTo, initialForm } from "../../logic/promptForm";
import {
  normalizePinned,
  firstFree,
  moveToFree,
  normalize,
  place,
  reopenIndex,
  slotOf,
  swap,
  unpin,
} from "../../logic/slots";
import {
  type WaitTarget,
  defaultThread,
  findThread,
  nextWait,
  touchThread,
  turnThread,
  waitTargets,
} from "../../logic/threads";
import { type SideTab, withSideView } from "../../logic/sideView";
import { type Jump, jumpOf } from "../../logic/searchAll";
import * as api from "../../api/client";
import { forPerson } from "../../logic/closed";
import { routeItem } from "../../logic/itemRef";
import { matchLocalSend, mergeEvent, mergeLoaded, replaceLocal, setDelivery } from "../../logic/events";
import { isPendingId } from "../../logic/pending";
import { blockersOf, currentCaps, currentThread, currentTopicId } from "../selectors";
import { rt } from "../runtime";
import { attachmentName } from "../../logic/attach";
import { Modal, ThemeChoice, ToastAction, getState, loadLocal, saveLocal, set } from "../store";

export const PERM_MODES: PermMode[] = ["default", "accept edits", "plan", "auto"];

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

export async function openWait(t: WaitTarget) {
  rt.waitLast = t.key;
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

export function applySlots(v: SlotsView) {
  set({ slots: normalize(v.slots), pinned: normalizePinned(v.pinned) });
}

export async function loadSlots() {
  try {
    applySlots(await api.getSlots());
  } catch {
    return;
  }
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

export function patchDelivery(thread: number, eventId: number, state: Delivery, error?: string | null) {
  set((s) => {
    const list = s.events[thread];
    if (!list) return {};
    const next = setDelivery(list, eventId, state, error);
    return next === list ? {} : { events: { ...s.events, [thread]: next } };
  });
}

export async function applyMode(thread: number, mode: PermMode) {
  const f = findThread(getState().topics, thread);
  if (!f) return;
  set((s) => ({ topics: s.topics.map((t) => (t.id === f.topic.id ? { ...t, perm_mode: mode } : t)) }));
  try {
    await api.setPermMode(thread, mode);
  } catch {
    return;
  }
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

export async function closeSlot(i: number) {
  const s = getState();
  const topic = s.slots[i];
  if (topic == null) return;
  rt.closedSlots.push({ topic, index: i, pinned: !!s.pinned[i] });
  if (rt.closedSlots.length > 20) rt.closedSlots.shift();
  await unpinSlot(i);
}

export function reopenClosedSlot(): boolean {
  const s = getState();
  while (rt.closedSlots.length) {
    const c = rt.closedSlots.pop()!;
    const t = s.topics.find((x) => x.id === c.topic);
    if (!t || t.state === "archived") continue;
    const at = reopenIndex(s.slots, c.topic, c.index);
    if (at < 0) {
      toast("No free slot to reopen it in");
      rt.closedSlots.push(c);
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

export function focusComposer() {
  setTimeout(() => document.getElementById("msgbox")?.focus(), 0);
}

export function showSort() {
  set({ view: "sort", modal: null, sortTab: "proposals" });
}

export function showApplied() {
  set({ view: "sort", modal: null, sortTab: "applied" });
}

export function saveLastThreads() {
  const last = Object.fromEntries(Object.entries(getState().lastThread).filter(([k, v]) => Number(k) > 0 && v > 0));
  saveLocal("nier-last-thread", JSON.stringify(last));
}

export function loadPreview(id: number) {
  if (getState().previews[id] !== undefined) return;
  api
    .previewItem(id)
    .then((p) => set((s) => ({ previews: { ...s.previews, [id]: p.summary } })))
    .catch(() => undefined);
}

export function formOf(topic: number) {
  return getState().forms[topic] ?? initialForm();
}

export function setForm(topic: number, f: FormState, msg?: string) {
  set((s) => ({ forms: { ...s.forms, [topic]: { ...f, msg } } }));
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

export function setSending(ids: number[], on: boolean) {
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

export async function commitAnswer(item: Item, pick: Pick, payload?: ItemAnswerIn) {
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

