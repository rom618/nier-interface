import { adaptEvent, adaptThread, adaptTopic } from "./adapt";
import type {
  AnswerIn,
  AnswerOut,
  ConversationEvent,
  HealthOut,
  NewTopicIn,
  PendingView,
  RawEvent,
  SearchHit,
  SendMessageIn,
  SendMessageOut,
  Thread,
  ThreadRow,
  Topic,
  TopicView,
} from "./types";

export const DESKTOP_BASE = "http://127.0.0.1:7340";

export class ApiError extends Error {
  status: number;
  constructor(status: number, message: string) {
    super(message);
    this.status = status;
  }
}

export const isDesktop = () => typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

export const apiBase = () => (isDesktop() ? DESKTOP_BASE : "");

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
  const f = await transport();
  const headers = { ...(await authHeaders()), ...((init.headers as Record<string, string>) ?? {}) };
  return f(apiBase() + path, { ...init, headers, credentials: "include" });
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
      msg = (await res.text()) || msg;
    } catch {
      msg = res.statusText;
    }
    throw new ApiError(res.status, msg);
  }
  if (res.status === 204) return undefined as T;
  const text = await res.text();
  return (text ? JSON.parse(text) : undefined) as T;
}

export const health = () => request<HealthOut>("GET", "/api/health");

export const listTopics = async (): Promise<Topic[]> => (await request<TopicView[]>("GET", "/api/topics")).map(adaptTopic);

export const createTopic = async (body: NewTopicIn): Promise<Topic> => adaptTopic(await request<TopicView>("POST", "/api/topics", body));

export async function listEvents(thread: number, before_seq?: number, limit = 200): Promise<ConversationEvent[]> {
  const q = new URLSearchParams({ limit: String(limit) });
  if (before_seq !== undefined) q.set("before_seq", String(before_seq));
  const raw = await request<RawEvent[]>("GET", `/api/threads/${thread}/events?${q}`);
  return raw.flatMap((e) => adaptEvent(e) ?? []);
}

export const sendMessage = (thread: number, body: SendMessageIn) =>
  request<SendMessageOut>("POST", `/api/threads/${thread}/messages`, body);

const threadAction = (action: "pause" | "resume" | "done") => async (thread: number): Promise<Thread> =>
  adaptThread(await request<ThreadRow>("POST", `/api/threads/${thread}/${action}`));

export const pauseThread = threadAction("pause");
export const resumeThread = threadAction("resume");
export const doneThread = threadAction("done");

export const interruptThread = (thread: number) => request<void>("POST", `/api/threads/${thread}/interrupt`);

export const listPending = () => request<PendingView[]>("GET", "/api/pending");

export const answerPending = (id: number, body: AnswerIn) =>
  request<AnswerOut>("POST", `/api/pending/${id}/answer`, body);

export const search = (q: string, limit = 20) =>
  request<SearchHit[]>("GET", `/api/search?q=${encodeURIComponent(q)}&limit=${limit}`);
