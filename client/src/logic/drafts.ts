const KEY = "nier.drafts";
const CLEARED_KEY = "nier.drafts.cleared";
const STASH_KEY = "nier.drafts.stash";
export const CLEARED_MAX = 20;

export interface DraftStore {
  get(threadId: number | null): string;
  set(threadId: number | null, text: string): void;
  pushCleared(threadId: number | null, text: string): void;
  cleared(threadId: number | null): string[];
  stash(threadId: number | null, text: string): void;
  stashed(threadId: number | null): string;
  takeStash(threadId: number | null): string;
}

export function returnedDraft(current: string, text: string): string {
  return current.trim() ? `${text}\n\n${current}` : text;
}

export function recallList(history: string[], cleared: string[]): string[] {
  const all = [...history, ...cleared];
  return all.filter((t, i) => all.lastIndexOf(t) === i);
}

function readMap<T>(storage: Pick<Storage, "getItem"> | null, key: string, ok: (v: unknown) => v is T): Map<number, T> {
  const map = new Map<number, T>();
  try {
    const raw = storage?.getItem(key);
    if (raw) for (const [k, v] of Object.entries(JSON.parse(raw) as Record<string, unknown>)) if (ok(v)) map.set(Number(k), v);
  } catch {
    map.clear();
  }
  return map;
}

const isText = (v: unknown): v is string => typeof v === "string" && v.length > 0;
const isTexts = (v: unknown): v is string[] => Array.isArray(v) && v.every((x) => typeof x === "string");

export function createDrafts(storage: Pick<Storage, "getItem" | "setItem"> | null): DraftStore {
  const map = new Map<number, string>();
  try {
    const raw = storage?.getItem(KEY);
    if (raw) for (const [k, v] of Object.entries(JSON.parse(raw) as Record<string, unknown>)) if (typeof v === "string" && v) map.set(Number(k), v);
  } catch {
    map.clear();
  }
  const clearedMap = readMap(storage, CLEARED_KEY, isTexts);
  const stashMap = readMap(storage, STASH_KEY, isText);
  const save = (key: string, map: Map<number, unknown>) => {
    try {
      storage?.setItem(key, JSON.stringify(Object.fromEntries(map)));
    } catch {
      return;
    }
  };
  return {
    pushCleared(id, text) {
      if (id === null || !text.trim()) return;
      const ring = (clearedMap.get(id) ?? []).filter((t) => t !== text);
      ring.push(text);
      clearedMap.set(id, ring.slice(-CLEARED_MAX));
      save(CLEARED_KEY, clearedMap);
    },
    cleared: (id) => (id === null ? [] : (clearedMap.get(id) ?? []).slice()),
    stash(id, text) {
      if (id === null || !text) return;
      stashMap.set(id, text);
      save(STASH_KEY, stashMap);
    },
    stashed: (id) => (id === null ? "" : (stashMap.get(id) ?? "")),
    takeStash(id) {
      if (id === null) return "";
      const text = stashMap.get(id) ?? "";
      if (text) {
        stashMap.delete(id);
        save(STASH_KEY, stashMap);
      }
      return text;
    },
    get: (id) => (id === null ? "" : (map.get(id) ?? "")),
    set(id, text) {
      if (id === null) return;
      if (text) map.set(id, text);
      else map.delete(id);
      try {
        storage?.setItem(KEY, JSON.stringify(Object.fromEntries(map)));
      } catch {
        return;
      }
    },
  };
}

function browserStorage(): Storage | null {
  try {
    return window.localStorage;
  } catch {
    return null;
  }
}

export const drafts = createDrafts(browserStorage());
