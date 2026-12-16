import { DEFAULT_PREFS, type Prefs } from "../logic/prefs";
import { useSyncExternalStore } from "react";
import {
  type Activity,
  type CommandView,
  type EngineView,
  type WorkerState,
  type ConversationEvent,
  type HistoryEntry,
  type ChangeOut,
  type Held,
  type Item,
  type LaposteStatus,
  type ReaderCommit,
  type ReaderHit,
  type ReaderIndex,
  type ReaderPage,
  type ReaderRepo,
  type StatsView,
  type TaskLine,
  type SubAgent,
  type Topic,
  type UsageView,
  type WorkerMeta,
  type DiskView,
} from "../api/types";
import { type ThreadAccounts, type ThreadRoutes } from "../logic/accounts";
import { type Picks, syncPicks } from "../logic/outbox";
import { type FormState } from "../logic/promptForm";
import { type Slots, emptySlots, normalizePinned } from "../logic/slots";
import { deriveStates } from "../logic/threads";
import { type SideTab, parseSideViews } from "../logic/sideView";
import { type Jump } from "../logic/searchAll";
import { TriageSlice, triageInitial } from "./slices/triage";

export type Modal = null | "switcher" | "help" | "triage" | "history" | "rewind" | "info" | "meta" | "move" | "perms" | "side" | "split" | "laposte" | "rename" | "closed";
export type ThemeChoice = "light" | "auto" | "dark";
export type { SideTab } from "../logic/sideView";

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

export type PickTarget = { thread: number } | { route: number; text?: string } | { laposte: number };

export interface SplitSheet {
  topic: number;
  range: { thread_id: number; from_event: number; label: string } | null;
}

export interface MoveSheet {
  thread: number;
  topicId: number;
  topicName: string;
  out: ChangeOut;
}

export interface State extends TriageSlice {
  loaded: boolean;
  live: boolean;
  loadError: string | null;
  topics: Topic[];
  items: Item[];
  slots: Slots;
  usage: UsageView;
  threadAccounts: ThreadAccounts;
  threadRoutes: ThreadRoutes;
  stats: StatsView | null;
  events: Record<number, ConversationEvent[]>;
  fetched: Record<number, boolean>;
  workers: Record<number, WorkerState>;
  turn: Record<number, boolean>;
  activity: Record<number, Activity | null>;
  itemNote: Record<number, string>;
  pinned: boolean[];
  subagents: Record<number, SubAgent[]>;
  tasks: Record<number, TaskLine[]>;
  meta: Record<number, WorkerMeta>;
  metaApplies: Record<number, string>;
  held: Record<number, Held[]>;
  hold: Record<number, boolean>;
  commands: Record<number, CommandView[]>;
  engines: Record<string, EngineView>;
  current: number | null;
  lastThread: Record<number, number>;
  picks: Picks;
  forms: Record<number, FormState>;
  sending: Record<number, true>;
  view: "chat" | "stats" | "sort" | "reader" | "settings";
  reader: ReaderState;
  modal: Modal;
  lightbox: { topic: number; paths: string[]; index: number } | null;
  rewindPick: number | null;
  side: { thread: number; question: string; answer?: string; error?: string } | null;
  switcherNeeds: boolean;
  jump: Jump | null;
  assignSlot: number | null;
  rail: boolean;
  agPhone: boolean;
  sideViews: Record<number, SideTab>;
  history: Record<number, HistoryEntry[]>;
  agSel: string | null;
  detail: boolean;
  shell: boolean;
  find: boolean;
  alt: boolean;
  theme: ThemeChoice;
  prefs: Prefs;
  newItemId: number | null;
  railCur: number | null;
  openItemId: number | null;
  closedFocus: number | null;
  noteOpenId: number | null;
  viewScriptId: number | null;
  toast: { text: string; key: number; action?: ToastAction } | null;
  previews: Record<number, string>;
  pickTarget: PickTarget | null;
  move: MoveSheet | null;
  split: SplitSheet | null;
  sortTab: "proposals" | "applied";
  obOpen: Record<number, boolean>;
  moreOpen: Record<string, boolean>;
  buttonNote: Record<number, string>;
  readOnly: boolean;
  mirror: boolean;
  asOf: number | null;
  hostLabel: string | null;
  laposte: LaposteStatus | null;
  serverApi: number | null;
  disk: DiskView | null;
  updateBanner: boolean;
  retryName: { kind: "topic" | "thread"; name: string } | null;
}

function buildInitial(): State {
  return {
    ...triageInitial(),
    loaded: false,
    live: true,
    loadError: null,
    topics: [],
    items: [],
    slots: emptySlots(),
    usage: { model: "none" },
    threadAccounts: {},
    threadRoutes: {},
    stats: null,
    events: {},
    fetched: {},
    workers: {},
    turn: {},
    activity: {},
    itemNote: {},
    pinned: normalizePinned([]),
    subagents: {},
    tasks: {},
    meta: {},
    metaApplies: {},
    held: {},
    hold: {},
    commands: {},
    engines: {},
    current: null,
    lastThread: loadLastThreads(),
    picks: {},
    forms: {},
    sending: {},
    view: "chat",
    reader: initialReader,
    modal: null,
    lightbox: null,
    rewindPick: null,
    side: null,
    switcherNeeds: false,
    jump: null,
    assignSlot: null,
    rail: false,
    agPhone: false,
    sideViews: parseSideViews(loadLocal("nier-side-view")),
    history: {},
    agSel: null,
    detail: false,
    shell: false,
    find: false,
    alt: false,
    theme: "auto",
    prefs: { ...DEFAULT_PREFS },
    newItemId: null,
    railCur: null,
    openItemId: null,
    closedFocus: null,
    noteOpenId: null,
    viewScriptId: null,
    toast: null,
    previews: {},
    pickTarget: null,
    move: null,
    split: null,
    sortTab: "proposals",
    obOpen: {},
    moreOpen: {},
    buttonNote: {},
    readOnly: false,
    mirror: false,
    asOf: null,
    hostLabel: null,
    laposte: null,
    serverApi: null,
    disk: null,
    updateBanner: false,
    retryName: null,
  };
}

let initialState: State | null = null;

function initial(): State {
  return (initialState ??= buildInitial());
}

let state: State | null = null;
const listeners = new Set<() => void>();

export function getState(): State {
  return (state ??= initial());
}

export function set(patch: Partial<State> | ((s: State) => Partial<State>)) {
  let next = getState();
  const p = typeof patch === "function" ? patch(next) : patch;
  next = { ...next, ...p };
  if ("items" in p) next = { ...next, picks: syncPicks(next.items, next.picks) };
  if ("topics" in p || "items" in p || "workers" in p || "turn" in p) {
    const topics = deriveStates(next.topics, next.items, next.workers, next.turn);
    if (topics !== next.topics) next = { ...next, topics };
  }
  state = next;
  listeners.forEach((l) => l());
}

export function resetStore() {
  state = { ...initial(), slots: emptySlots(), pinned: normalizePinned([]) };
  listeners.forEach((l) => l());
}

function subscribe(l: () => void) {
  listeners.add(l);
  return () => listeners.delete(l);
}

export function useStore<T>(selector: (s: State) => T): T {
  return useSyncExternalStore(subscribe, () => selector(getState()));
}

export function saveLocal(key: string, value: string) {
  try {
    localStorage.setItem(key, value);
  } catch {
    return;
  }
}

export function loadLastThreads(): Record<number, number> {
  try {
    const v = JSON.parse(loadLocal("nier-last-thread") ?? "{}") as Record<string, unknown>;
    const out: Record<number, number> = {};
    for (const [k, t] of Object.entries(v)) if (typeof t === "number") out[Number(k)] = t;
    return out;
  } catch {
    return {};
  }
}

export function loadLocal(key: string): string | null {
  try {
    return localStorage.getItem(key);
  } catch {
    return null;
  }
}
