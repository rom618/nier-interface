import type { Topic, UsageAccount } from "../api/types";
import { flat } from "./threads";

export type ThreadAccounts = Record<number, string | null>;

export function accountInitials(name: string): string {
  const words = name.trim().split(/\s+/).filter(Boolean);
  return words.map((w) => w[0].toUpperCase()).join("").slice(0, 2);
}

export function accountIndex(usage: UsageAccount[], name: string): number {
  const i = usage.findIndex((a) => a.name === name);
  return i < 0 ? Math.min(usage.length, 2) : Math.min(i, 2);
}

export function topicAccount(topic: Topic, accounts: ThreadAccounts, current: number | null): string | null {
  const list = flat(topic);
  const cur = list.find((x) => x.thread.id === current);
  if (cur && accounts[cur.thread.id]) return accounts[cur.thread.id];
  for (const x of list) if (accounts[x.thread.id]) return accounts[x.thread.id];
  return null;
}

export function accountsFromRows(rows: { thread_id: number; account?: string | null }[]): ThreadAccounts {
  const out: ThreadAccounts = {};
  for (const r of rows) out[r.thread_id] = r.account ?? null;
  return out;
}
