import { beforeEach, describe, expect, it, vi } from "vitest";
import type { Thread, Topic } from "../../api/types";

const { withdrawMessage } = vi.hoisted(() => ({ withdrawMessage: vi.fn() }));
vi.mock("../../api/client", async (orig) => ({ ...(await orig<object>()), withdrawMessage }));

const store = await import("../store");
const { editFailed, handleStream } = await import("./stream");
const { drafts } = await import("../../logic/drafts");

const topic = { id: 7, name: "t", state: "active", goal: "", threads: [{ id: 99, topic_id: 7, title: "t", state: "idle", engine: "claude-code" } as Thread] } as unknown as Topic;
const bubble = { id: 5, kind: "user_text", body: { text: "words" } };

beforeEach(() => {
  const mem = new Map<string, string>();
  vi.stubGlobal("localStorage", {
    getItem: (k: string) => mem.get(k) ?? null,
    setItem: (k: string, v: string) => void mem.set(k, v),
    removeItem: (k: string) => void mem.delete(k),
    key: (i: number) => [...mem.keys()][i] ?? null,
    get length() {
      return mem.size;
    },
  });
  withdrawMessage.mockReset().mockResolvedValue(undefined);
  drafts.set(99, "");
  store.set({ topics: [topic], events: { 99: [bubble] } } as never);
});

describe("a message put back after an interrupted start", () => {
  it("fills the draft once even when a second tab sees the same message", () => {
    editFailed(99, 5, { auto: true });
    store.set({ events: { 99: [bubble] } } as never);
    editFailed(99, 5, { auto: true });
    expect(drafts.get(99)).toBe("words");
  });

  it("never puts a message the app wrote into the person's draft", () => {
    store.set({ events: { 99: [{ ...bubble, from_app: { kind: "app" } }] } } as never);
    editFailed(99, 5, { auto: true });
    expect(drafts.get(99)).toBe("");
    expect(withdrawMessage).not.toHaveBeenCalled();
    expect(store.getState().events[99]).toHaveLength(1);
  });

  it("forgets the marks older than 7 days and keeps the recent ones", () => {
    const day = 24 * 3600 * 1000;
    localStorage.setItem("nier.returned.1", String(Date.now() - 8 * day));
    localStorage.setItem("nier.returned.2", String(Date.now() - 6 * day));
    localStorage.setItem("nier-theme", "dark");
    editFailed(99, 5, { auto: true });
    expect(localStorage.getItem("nier.returned.1")).toBeNull();
    expect(localStorage.getItem("nier.returned.2")).not.toBeNull();
    expect(localStorage.getItem("nier-theme")).toBe("dark");
    expect(Number(localStorage.getItem("nier.returned.5"))).toBeGreaterThan(Date.now() - 1000);
  });
});

describe("the background count of a thread", () => {
  it("follows the running agents, and drops to 0 when the worker goes cold", () => {
    const agent = (id: string, state: string, background = true) => ({ id, state, background });
    handleStream({ type: "subagents", data: { thread_id: 99, agents: [agent("a", "running"), agent("b", "running"), agent("c", "done"), agent("d", "running", false)] } } as never);
    store.set({ workers: { 99: "warm" } } as never);
    expect(store.getState().topics[0].threads[0].bg).toBe(2);
    handleStream({ type: "worker", data: { thread_id: 99, state: "cold" } } as never);
    expect(store.getState().bg[99]).toBe(0);
    expect(store.getState().topics[0].threads[0].bg).toBe(0);
  });
});
