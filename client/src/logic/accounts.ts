import type { WorkerMeta, WorkerState } from "../api/types";
import { minutesLeft } from "./format";
import { cacheLife, keptShort, toMs } from "./meta";

export type ThreadAccounts = Record<number, string | null>;

export interface AccountRow {
  thread_id: number;
  account?: string | null;
  next?: string | null;
  reason?: string | null;
  sticky_until?: number | null;
}

export interface ThreadRoute {
  next: string | null;
  reason: string | null;
}

export type ThreadRoutes = Record<number, ThreadRoute>;

export function accountsFromRows(rows: AccountRow[]): ThreadAccounts {
  const out: ThreadAccounts = {};
  for (const r of rows) out[r.thread_id] = r.account ?? null;
  return out;
}

export function routesFromRows(rows: AccountRow[]): ThreadRoutes {
  const out: ThreadRoutes = {};
  for (const r of rows) out[r.thread_id] = { next: r.next ?? null, reason: r.reason ?? null };
  return out;
}

export interface AccountMark {
  framed: string | null;
  frameTip: string;
  next: string | null;
  nextTip: string;
}

const RUNNING: WorkerState[] = ["starting", "warm", "working"];

export function cacheLeftMin(meta: WorkerMeta | undefined, state: WorkerState | undefined, now: number): number | null | undefined {
  const life = cacheLife(meta, now);
  if (life !== undefined) return life ? life.left : undefined;
  if (!meta || !meta.cache_warm) return undefined;
  const running = state !== undefined && RUNNING.includes(state);
  if (!meta.cache_expires_at) return running ? null : undefined;
  const left = toMs(meta.cache_expires_at) - now;
  if (left <= 0) return running ? null : undefined;
  return Math.max(1, Math.round(left / 60000));
}

export function nextTip(current: string, next: string, reason: string | null): string {
  if (reason === "current_limited") return `${current} is at its limit: next message goes to ${next}, cache starts cold`;
  if (reason === "sticky_expired") return `idle over an hour: next message goes to ${next}, cache starts cold`;
  return `next message goes to ${next}`;
}

export function accountMark(current: string | null, route: ThreadRoute | undefined, meta: WorkerMeta | undefined, state: WorkerState | undefined, now: number): AccountMark {
  const left = current ? cacheLeftMin(meta, state, now) : undefined;
  const life = current ? cacheLife(meta, now) : undefined;
  const warm = left !== undefined;
  const next = current && route?.next && route.next !== current ? route.next : null;
  return {
    framed: warm ? current : null,
    frameTip: warm && current ? `cache warm${left ? `, ${minutesLeft(left)}` : ""}${life ? keptShort(life) : ""}` : "",
    next,
    nextTip: next && current ? nextTip(current, next, route?.reason ?? null) : "",
  };
}
