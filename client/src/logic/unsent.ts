const PREFIX = "nier.pending.";
const DELAYS = [1000, 2000, 5000];
const STEADY = 10000;
export const LEASE_MS = 30000;
const WINDOW_KEY = "nier.window";

export function windowId(storage: Pick<Storage, "getItem" | "setItem"> | null): string {
  const kept = storage?.getItem(WINDOW_KEY);
  if (kept) return kept;
  const fresh = crypto.randomUUID();
  storage?.setItem(WINDOW_KEY, fresh);
  return fresh;
}

function sessionStore(): Storage | null {
  try {
    return window.sessionStorage;
  } catch {
    return null;
  }
}

export const WINDOW = windowId(sessionStore());

export interface Unsent {
  clientId: string;
  text: string;
  shell: boolean;
  now: boolean;
  created: number;
  owner: string;
  lease: number;
}

export interface UnsentStore {
  add(thread: number, u: Unsent): boolean;
  remove(thread: number, clientId: string): boolean;
  list(thread: number): Unsent[];
  claimable(thread: number, now: number): Unsent[];
  threads(): number[];
}

export const retryDelay = (attempt: number): number => DELAYS[attempt] ?? STEADY;

const isUnsent = (v: unknown): v is Unsent => {
  const u = v as Unsent;
  return !!u && typeof u.clientId === "string" && typeof u.text === "string" && typeof u.shell === "boolean" && typeof u.now === "boolean" && typeof u.created === "number" && typeof u.owner === "string" && typeof u.lease === "number";
};

type Storage_ = Pick<Storage, "getItem" | "setItem" | "removeItem" | "key" | "length">;

export function createUnsent(storage: Storage_ | null): UnsentStore {
  const read = (thread: number): Unsent[] => {
    try {
      const raw = storage?.getItem(PREFIX + thread);
      const v = raw ? (JSON.parse(raw) as unknown) : [];
      return Array.isArray(v) ? v.filter(isUnsent) : [];
    } catch {
      return [];
    }
  };
  const write = (thread: number, list: Unsent[]): boolean => {
    try {
      if (list.length) storage?.setItem(PREFIX + thread, JSON.stringify(list));
      else storage?.removeItem(PREFIX + thread);
      return true;
    } catch {
      return false;
    }
  };
  return {
    add(thread, u) {
      const list = read(thread).filter((x) => x.clientId !== u.clientId);
      return write(thread, [...list, u]);
    },
    remove(thread, clientId) {
      return write(thread, read(thread).filter((x) => x.clientId !== clientId));
    },
    list: read,
    claimable: (thread, now) => read(thread).filter((u) => u.owner === WINDOW || u.lease < now),
    threads() {
      if (!storage) return [];
      const keys = Array.from({ length: storage.length }, (_, i) => storage.key(i) ?? "");
      return keys.filter((k) => k.startsWith(PREFIX)).map((k) => Number(k.slice(PREFIX.length))).filter((n) => Number.isInteger(n) && n > 0 && read(n).length > 0);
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

export const unsent = createUnsent(browserStorage());
