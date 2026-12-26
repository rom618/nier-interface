import { normalizeBase } from "../logic/base";
import { type Me, NOT_READ_ONLY, blocksWrite } from "../logic/readonly";
import { isRunTopic } from "../logic/topics";
import { adaptEvent, adaptThread, adaptTopic } from "./adapt";
import type {
  ClosedItem,
  EngineView,
  SplitOut,
  SplitPartIn,
  CommandOut,
  ModelOut,
  RewindOut,
  ReaderCommit,
  Roadmap,
  ReaderHit,
  ReaderIndex,
  ReaderPage,
  ReaderRefresh,
  ReaderRepo,
  CommandView,
  AcceptAllLine,
  AppliedView,
  ConversationEvent,
  FileEntry,
  FolderDir,
  HealthOut,
  BootHealthOut,
  UpdateStatus,
  HistoryEntry,
  InfoPatch,
  RunRow,
  Saved,
  UndoOut,
  WriteRow,
  Activity,
  Item,
  ItemAnswerIn,
  LapostePerson,
  LaposteSent,
  LaposteStatus,
  LaposteType,
  NewTopicIn,
  PermMode,
  PreviewOut,
  PermissionsView,
  ProposalView,
  RawEvent,
  SearchHit,
  AllHit,
  ChangeOut,
  ChatOut,
  Held,
  ItemPreview,
  SendMessageIn,
  SendMessageOut,
  SlotsView,
  TaskLine,
  StatsView,
  SubAgent,
  SubAgentStep,
  Thread,
  ThreadRow,
  Topic,
  TopicView,
  UsageView,
  WorkerSnapshot,
} from "./types";

export class ApiError extends Error {
  status: number;
  constructor(status: number, message: string) {
    super(message);
    this.status = status;
  }
}

export const isDesktop = () => typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

let base = "";
let basePromise: Promise<string> | null = null;

export function resolveBase(): Promise<string> {
  basePromise ??= (async () => {
    if (!isDesktop()) return "";
    try {
      const { invoke } = await import("@tauri-apps/api/core");
      base = normalizeBase(await invoke<string>("client_http"));
    } catch {
      base = normalizeBase(null);
    }
    return base;
  })();
  return basePromise;
}

export const apiBase = () => base;

let readOnly = false;
export const setReadOnly = (v: boolean) => {
  readOnly = v;
};

type Fetch = typeof fetch;
let cachedFetch: Fetch | null = null;
let cachedToken: string | null | undefined;

async function transport(): Promise<Fetch> {
  if (cachedFetch) return cachedFetch;
  if (isDesktop()) {
    const mod = await import("@tauri-apps/plugin-http");
    cachedFetch = mod.fetch as Fetch;
  } else {
    cachedFetch = (input, init) => fetch(input, init);
  }
  return cachedFetch;
}

async function token(): Promise<string | null> {
  if (cachedToken !== undefined) return cachedToken;
  if (!isDesktop()) {
    cachedToken = null;
    return null;
  }
  const { invoke } = await import("@tauri-apps/api/core");
  cachedToken = await invoke<string>("client_token");
  return cachedToken;
}

export async function authHeaders(): Promise<Record<string, string>> {
  const t = await token();
  return t ? { "X-Nier-Client": t } : {};
}

export async function rawFetch(path: string, init: RequestInit = {}): Promise<Response> {
  if (blocksWrite(readOnly, init.method ?? "GET", path)) throw new ApiError(403, "read-only (this view is read-only)");
  const f = await transport();
  await resolveBase();
  const headers = { ...(await authHeaders()), ...((init.headers as Record<string, string>) ?? {}) };
  return f(apiBase() + path, { ...init, headers, credentials: "include" });
}

function errorText(raw: string): string {
  try {
    const v = JSON.parse(raw) as { error?: unknown; hint?: unknown };
    if (typeof v.error === "string") return typeof v.hint === "string" && v.hint ? `${v.error} (${v.hint})` : v.error;
  } catch {
    return raw;
  }
  return raw;
}

export async function request<T>(method: string, path: string, body?: unknown): Promise<T> {
  const headers: Record<string, string> = {};
  if (body !== undefined) headers["Content-Type"] = "application/json";
  const res = await rawFetch(path, {
    method,
    headers,
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  if (!res.ok) {
    let msg = res.statusText;
    try {
      msg = errorText(await res.text()) || msg;
    } catch {
      msg = res.statusText;
    }
    throw new ApiError(res.status, msg);
  }
  if (res.status === 204) return undefined as T;
  const text = await res.text();
  return (text ? JSON.parse(text) : undefined) as T;
}

export async function health(): Promise<HealthOut | BootHealthOut> {
  const res = await rawFetch("/api/health", { method: "GET" });
  if (!res.ok && res.status !== 503) throw new ApiError(res.status, res.statusText);
  return JSON.parse(await res.text()) as HealthOut | BootHealthOut;
}

export const getUpdate = () => request<UpdateStatus>("GET", "/api/update");

export const startUpdate = () => request<{ started: boolean }>("POST", "/api/update");

export const getMe = async (): Promise<Me> => {
  try {
    return await request<Me>("GET", "/api/me");
  } catch (e) {
    if (e instanceof ApiError && e.status === 503) throw e;
    return NOT_READ_ONLY;
  }
};

export const listTopics = async (): Promise<Topic[]> => (await request<TopicView[]>("GET", "/api/topics")).map(adaptTopic).filter((t) => !isRunTopic(t));

export const createTopic = async (body: NewTopicIn): Promise<Topic> => adaptTopic(await request<TopicView>("POST", "/api/topics", body));

export async function listEvents(thread: number, before_seq?: number, limit = 200): Promise<ConversationEvent[]> {
  const q = new URLSearchParams({ limit: String(limit) });
  if (before_seq !== undefined) q.set("before_seq", String(before_seq));
  const raw = await request<RawEvent[]>("GET", `/api/threads/${thread}/events?${q}`);
  return raw.flatMap((e) => adaptEvent(e) ?? []);
}

export const sendMessage = (thread: number, body: SendMessageIn) =>
  request<SendMessageOut>("POST", `/api/threads/${thread}/messages`, body);

export const listHeld = (thread: number) => request<Held[]>("GET", `/api/threads/${thread}/held`);

export const takeBackHeld = (thread: number, heldId: number) =>
  request<{ text: string }>("DELETE", `/api/threads/${thread}/held/${heldId}`);

export const sendHeldNow = (thread: number) => request<{ event_id: number }>("POST", `/api/threads/${thread}/held/send`);

export const retryMessage = (thread: number, eventId: number) =>
  request<{ queued: boolean }>("POST", `/api/threads/${thread}/messages/${eventId}/retry`);

export const withdrawMessage = (thread: number, eventId: number) =>
  request<{ withdrawn: boolean }>("DELETE", `/api/threads/${thread}/messages/${eventId}`);

const threadAction = (action: "pause" | "resume" | "done") => async (thread: number): Promise<Thread> =>
  adaptThread(await request<ThreadRow>("POST", `/api/threads/${thread}/${action}`));

export const pauseThread = threadAction("pause");
export const resumeThread = threadAction("resume");
export const doneThread = threadAction("done");

export const interruptThread = (thread: number) => request<void>("POST", `/api/threads/${thread}/interrupt`);

export const rewindThread = (thread: number, event_id: number, dry_run: boolean) =>
  request<RewindOut>("POST", `/api/threads/${thread}/rewind`, { event_id, dry_run });

export const setModelEffort = (thread: number, body: { model?: string | null; effort?: string | null }) =>
  request<ModelOut>("POST", `/api/threads/${thread}/model`, body);

export const getTasks = (thread: number) => request<TaskLine[]>("GET", `/api/threads/${thread}/tasks`);

export const getPermissions = (topic: number) => request<PermissionsView>("GET", `/api/topics/${topic}/permissions`);

export const removePermRule = (topic: number, rule: number) =>
  request<{ removed: boolean; applies?: string }>("DELETE", `/api/topics/${topic}/permissions/${rule}`);

export const askSide = (thread: number, question: string) =>
  request<{ answer: string }>("POST", `/api/threads/${thread}/btw`, { question });

export const getEngines = (refresh?: boolean) => request<EngineView[]>("GET", refresh ? "/api/engines?refresh=true" : "/api/engines");

export const resumeFull = (thread: number) => request<{ ok: boolean }>("POST", `/api/threads/${thread}/resume-full`);

export const getCommands = (thread: number) => request<CommandView[]>("GET", `/api/threads/${thread}/commands`);

export const runCommand = (thread: number, name: string, arg?: string) =>
  request<CommandOut>("POST", `/api/threads/${thread}/command`, arg ? { name, arg } : { name });

export const backgroundThread = (thread: number) =>
  request<{ backgrounded: boolean }>("POST", `/api/threads/${thread}/background`);

export const search = (q: string, limit = 20) =>
  request<SearchHit[]>("GET", `/api/search?q=${encodeURIComponent(q)}&limit=${limit}`);

export const searchAll = (q: string, limit = 20) =>
  request<AllHit[]>("GET", `/api/search/all?q=${encodeURIComponent(q)}&limit=${limit}`);

export const listItems = (all = false) => request<Item[]>("GET", `/api/items${all ? "?all=true" : ""}`);

export const closedItems = (topic?: number) => request<ClosedItem[]>("GET", `/api/items/closed${topic === undefined ? "" : `?topic=${topic}`}`);

export const answerItem = (id: number, body: ItemAnswerIn) => request<Item>("POST", `/api/items/${id}/answer`, body);

export const runItem = (id: number) => request<Item>("POST", `/api/items/${id}/run`);

export const dismissItem = (id: number) => request<Item>("POST", `/api/items/${id}/dismiss`);

export const getChat = () => request<ChatOut>("GET", "/api/chat");

export const getLaposte = () => request<LaposteStatus>("GET", "/api/laposte");

export const lapostePeople = () => request<LapostePerson[]>("GET", "/api/laposte/people");

export const laposteSend = (topic: number, to: string, type: LaposteType, body: string) =>
  request<LaposteSent>("POST", `/api/topics/${topic}/laposte`, { to, type, body });

export const readerRepos = () => request<ReaderRepo[]>("GET", "/api/reader/repos");

export const readerIndex = (repo: string) => request<ReaderIndex>("GET", `/api/reader/${encodeURIComponent(repo)}/index`);

export const readerPage = (repo: string, path: string) => request<ReaderPage>("GET", `/api/reader/${encodeURIComponent(repo)}/page?path=${encodeURIComponent(path)}`);

export const readerSearch = (repo: string, q: string) => request<ReaderHit[]>("GET", `/api/reader/${encodeURIComponent(repo)}/search?q=${encodeURIComponent(q)}`);

export const readerLog = (repo: string) => request<ReaderCommit[]>("GET", `/api/reader/${encodeURIComponent(repo)}/log`);

export const readerRefresh = (repo: string) => request<ReaderRefresh>("POST", `/api/reader/${encodeURIComponent(repo)}/refresh`);

export const previewItem = (id: number) => request<ItemPreview>("GET", `/api/items/${id}/preview`);

export const splitTopic = (topic: number, parts: SplitPartIn[], dry_run: boolean) =>
  request<SplitOut>("POST", `/api/topics/${topic}/split`, { parts, dry_run });

export const moveThread = (thread: number, topic_id: number, dry_run: boolean) =>
  request<ChangeOut>("POST", `/api/threads/${thread}/move`, { topic_id, dry_run });

export const renameThread = (thread: number, title: string, dry_run: boolean) =>
  request<ChangeOut>("POST", `/api/threads/${thread}/rename`, { title, dry_run });

export const archiveThread = (thread: number, archived: boolean, dry_run: boolean) =>
  request<ChangeOut>("POST", `/api/threads/${thread}/${archived ? "archive" : "unarchive"}`, { dry_run });

export const undoItem = (id: number) => request<Item>("POST", `/api/items/${id}/undo`);

export const sendTopicItems = (topic: number) => request<{ sent: number }>("POST", `/api/topics/${topic}/items/send`);

export const getSlots = () => request<SlotsView>("GET", "/api/slots");

export const putSlots = (slots: (number | null)[]) => request<SlotsView>("PUT", "/api/slots", { slots });

export const pinSlot = (index: number, pinned: boolean) => request<SlotsView>("POST", `/api/slots/${index + 1}/pin`, { pinned });

export const getThreadAccounts = () => request<{ thread_id: number; account?: string | null; last_at?: number | null; next?: string | null; reason?: string | null; sticky_until?: number | null }[]>("GET", "/api/accounts/threads");
export const getUsage = () => request<UsageView>("GET", "/api/usage");

export const getStats = () => request<StatsView>("GET", "/api/stats");
export const getRoadmap = (topic?: number) => request<Roadmap>("GET", topic === undefined ? "/api/roadmap" : `/api/roadmap?topic=${topic}`);

export const getWorkers = () => request<Record<number, WorkerSnapshot>>("GET", "/api/workers");

export const listSubAgents = (thread: number) => request<SubAgent[]>("GET", `/api/threads/${thread}/subagents`);

export const getSubAgentTranscript = (id: string) =>
  request<SubAgentStep[]>("GET", `/api/subagents/${encodeURIComponent(id)}/transcript`);

export const listFiles = (topic: number, q: string) =>
  request<string[]>("GET", `/api/topics/${topic}/files?q=${encodeURIComponent(q)}`);

export const setPermMode = (thread: number, mode: PermMode) =>
  request<{ mode: PermMode; effective: PermMode }>("POST", `/api/threads/${thread}/mode`, { mode });

export const setEngine = (thread: number, engine: string) =>
  request<{ engine: string; applies: string; auto: boolean }>("POST", `/api/threads/${thread}/engine`, { engine });

export const setTopicEngine = (topic: number, engine: string) =>
  request<{ default_engine: string }>("POST", `/api/topics/${topic}/engine`, { engine });

export const getActivity = (thread: number) => request<Activity | null>("GET", `/api/threads/${thread}/activity`);

export const listProposals = (state = "pending") => request<ProposalView[]>("GET", `/api/sort/proposals?state=${state}`);

export const acceptProposal = (id: number, edits: { action?: string; target?: string | null }) =>
  request<ProposalView>("POST", `/api/sort/proposals/${id}/accept`, edits);

export const refuseProposal = (id: number) => request<ProposalView>("POST", `/api/sort/proposals/${id}/refuse`);

export const proposeSort = () => request<{ id: number; state: string }>("POST", "/api/sort/propose");

export const archiveTopic = async (topic: number): Promise<Topic> => adaptTopic(await request<TopicView>("POST", `/api/topics/${topic}/archive`));

export const setTopicKind = (topic: number, kind: "area" | "task") => request<unknown>("POST", `/api/topics/${topic}/kind`, { kind });

export const unarchiveTopic = async (topic: number): Promise<Topic> => adaptTopic(await request<TopicView>("POST", `/api/topics/${topic}/unarchive`));

export const listFolder = (topic: number, dir: FolderDir) => request<FileEntry[]>("GET", `/api/topics/${topic}/folder?dir=${dir}`);

export async function uploadFile(topic: number, name: string, data: ArrayBuffer, replace: boolean): Promise<Saved> {
  const res = await rawFetch(`/api/topics/${topic}/folder/in/${encodeURIComponent(name)}?replace=${replace}`, {
    method: "PUT",
    headers: { "Content-Type": "application/octet-stream" },
    body: data,
  });
  if (!res.ok) throw new ApiError(res.status, errorText(await res.text()) || res.statusText);
  return (await res.json()) as Saved;
}

export const openFolderFile = (topic: number, path: string) => request<{ opened: boolean }>("POST", `/api/topics/${topic}/folder/open`, { path });

export async function previewUrl(topic: number, path: string): Promise<string> {
  const out = await request<PreviewOut>("POST", `/api/topics/${topic}/folder/preview`, { path });
  await resolveBase();
  return apiBase() + out.url;
}

export async function fetchRaw(topic: number, path: string): Promise<Blob> {
  const res = await rawFetch(`/api/topics/${topic}/folder/raw?path=${encodeURIComponent(path)}`);
  if (!res.ok) throw new ApiError(res.status, errorText(await res.text()) || res.statusText);
  return res.blob();
}

export const patchTopic = async (topic: number, body: InfoPatch): Promise<Topic> => adaptTopic(await request<TopicView>("PATCH", `/api/topics/${topic}`, body));

export const threadHistory = (thread: number) => request<HistoryEntry[]>("GET", `/api/threads/${thread}/history`);

export async function transcriptEvents(id: number, after?: number, limit = 200): Promise<ConversationEvent[]> {
  const q = new URLSearchParams({ limit: String(limit) });
  if (after !== undefined) q.set("after", String(after));
  const raw = await request<RawEvent[]>("GET", `/api/transcripts/${id}/events?${q}`);
  return raw.flatMap((e) => adaptEvent(e) ?? []);
}

export const proposeSessions = () => request<RunRow>("POST", "/api/sort/sessions/propose");

export const acceptAll = (dry_run: boolean, run_id?: number) =>
  request<AcceptAllLine[]>("POST", "/api/sort/accept-all", run_id === undefined ? { dry_run } : { dry_run, run_id });

export const listApplied = (limit = 100) => request<AppliedView[]>("GET", `/api/sort/applied?limit=${limit}`);

export const undoApplied = (id: number, dry_run: boolean) => request<UndoOut>("POST", `/api/sort/applied/${id}/undo`, { dry_run });

export const markRead = (thread: number, seq?: number) => request<{ read_seq: number }>("POST", `/api/threads/${thread}/read`, seq === undefined ? {} : { seq });
export const listAgentWrites = (limit = 100) => request<WriteRow[]>("GET", `/api/agent-writes?limit=${limit}`);
