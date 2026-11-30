import type {
  Activity,
  WorkerState,
  Item,
  PermMode,
  StatsAccount,
  SubAgent,
  SubAgentStep,
  TaskLine,
  UsageAccount,
} from "./types";
import { request } from "./client";

export const getItems = () => request<Item[]>("GET", "/api/items");

export const answerItem = (id: number, body: { choice?: string; note?: string }) =>
  request<{ answered: boolean }>("POST", `/api/items/${id}/answer`, body);

export const runItem = (id: number) => request<{ started: boolean }>("POST", `/api/items/${id}/run`);

export const dismissItem = (id: number) => request<void>("POST", `/api/items/${id}/dismiss`);

export const undoItem = (id: number) => request<void>("POST", `/api/items/${id}/undo`);

export const getSlots = () => request<{ slots: (number | null)[] }>("GET", "/api/slots");

export const putSlots = (slots: (number | null)[]) =>
  request<{ slots: (number | null)[] }>("PUT", "/api/slots", { slots });

export const getUsage = () => request<UsageAccount[]>("GET", "/api/usage");

export const getStats = () => request<StatsAccount[]>("GET", "/api/stats");

export const getActivity = (thread: number) =>
  request<Activity | null>("GET", `/api/threads/${thread}/activity`);

export const backgroundRunning = (thread: number) =>
  request<void>("POST", `/api/threads/${thread}/background`);

export const setPermMode = (thread: number, mode: PermMode) =>
  request<{ mode: PermMode }>("POST", `/api/threads/${thread}/mode`, { mode });

export const getTasks = (thread: number) =>
  request<TaskLine[]>("GET", `/api/threads/${thread}/tasks`);

export const getSubAgents = (thread: number) =>
  request<SubAgent[]>("GET", `/api/threads/${thread}/subagents`);

export const getSubAgentTranscript = (id: string) =>
  request<SubAgentStep[]>("GET", `/api/subagents/${encodeURIComponent(id)}/transcript`);

export const listFiles = (topic: number, q: string) =>
  request<string[]>("GET", `/api/topics/${topic}/files?q=${encodeURIComponent(q)}`);

export const setEngine = (topic: number, engine: string) =>
  request<{ engine: string }>("POST", `/api/topics/${topic}/engine`, { engine });

export interface WorkerSnapshot {
  state: WorkerState;
  turn: boolean;
}

export const getWorkers = () => request<Record<number, WorkerSnapshot>>("GET", "/api/workers");
