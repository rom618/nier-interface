const PREFIX = "nier.pending.";
const DELAYS = [1000, 2000, 5000];
const STEADY = 10000;
export const LEASE_MS = 30000;
export const WINDOW = crypto.randomUUID();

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
  add(thread: number, u: Unsent): void;
  remove(thread: number, clientId: string): void;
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
  const write = (thread: number, list: Unsent[]) => {
    try {
      if (list.length) storage?.setItem(PREFIX + thread, JSON.stringify(list));
      else storage?.removeItem(PREFIX + thread);
    } catch {
      return;
    }
  };
  return {
    add(thread, u) {
      const list = read(thread).filter((x) => x.clientId !== u.clientId);
      write(thread, [...list, u]);
    },
    remove(thread, clientId) {
      write(thread, read(thread).filter((x) => x.clientId !== clientId));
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
