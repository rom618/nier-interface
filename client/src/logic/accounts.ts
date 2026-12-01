export type ThreadAccounts = Record<number, string | null>;

export function accountsFromRows(rows: { thread_id: number; account?: string | null }[]): ThreadAccounts {
  const out: ThreadAccounts = {};
  for (const r of rows) out[r.thread_id] = r.account ?? null;
  return out;
}
