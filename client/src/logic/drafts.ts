const KEY = "nier.drafts";

export interface DraftStore {
  get(threadId: number | null): string;
  set(threadId: number | null, text: string): void;
}

export function createDrafts(storage: Pick<Storage, "getItem" | "setItem"> | null): DraftStore {
  const map = new Map<number, string>();
  try {
    const raw = storage?.getItem(KEY);
    if (raw) for (const [k, v] of Object.entries(JSON.parse(raw) as Record<string, unknown>)) if (typeof v === "string" && v) map.set(Number(k), v);
  } catch {
    map.clear();
  }
  return {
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
