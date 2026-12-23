import { describe, expect, it } from "vitest";
import { WINDOW, createUnsent, retryDelay, windowId } from "./unsent";

function memory() {
  const data: Record<string, string> = {};
  return {
    getItem: (k: string) => data[k] ?? null,
    setItem: (k: string, v: string) => void (data[k] = v),
    removeItem: (k: string) => void delete data[k],
    key: (i: number) => Object.keys(data)[i] ?? null,
    get length() {
      return Object.keys(data).length;
    },
  };
}

const u = (clientId: string, text = "hi", owner: string = WINDOW, lease = 0) => ({ clientId, text, shell: false, now: false, created: 1, owner, lease });

describe("unsent messages", () => {
  it("survive a reload and leave when removed", () => {
    const s = memory();
    createUnsent(s).add(7, u("a"));
    const again = createUnsent(s);
    expect(again.list(7).map((x) => x.clientId)).toEqual(["a"]);
    expect(again.threads()).toEqual([7]);
    again.remove(7, "a");
    expect(createUnsent(s).list(7)).toEqual([]);
    expect(createUnsent(s).threads()).toEqual([]);
  });
  it("adding the same client id twice keeps one entry", () => {
    const d = createUnsent(memory());
    d.add(7, u("a"));
    d.add(7, u("a", "edited"));
    expect(d.list(7)).toHaveLength(1);
  });
  it("a broken stored value is ignored", () => {
    const s = memory();
    s.setItem("nier.pending.3", "{nope");
    expect(createUnsent(s).list(3)).toEqual([]);
  });
  it("another window's entry is claimable only once its lease has run out", () => {
    const d = createUnsent(memory());
    d.add(7, u("mine"));
    d.add(7, u("theirs", "hi", "other-window", 5000));
    d.add(7, u("dead", "hi", "closed-window", 500));
    expect(d.claimable(7, 1000).map((x) => x.clientId)).toEqual(["mine", "dead"]);
  });
  it("a reload keeps its window id through session storage", () => {
    const s = memory();
    expect(windowId(s)).toBe(windowId(s));
    expect(windowId(memory())).not.toBe(windowId(s));
  });
  it("reports a refused write", () => {
    const s = memory();
    s.setItem = () => {
      throw new Error("quota");
    };
    expect(createUnsent(s).add(1, u("a"))).toBe(false);
  });
  it("retries after 1 s, 2 s, 5 s, then every 10 s", () => {
    expect([0, 1, 2, 3, 9].map(retryDelay)).toEqual([1000, 2000, 5000, 10000, 10000]);
  });
});
