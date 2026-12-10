import { beforeEach, describe, expect, it, vi } from "vitest";
import type { ConversationEvent } from "../api/types";

const T = 1_700_000_000_000;
const ev = (seq: number, thread = 6): ConversationEvent => ({ id: 100 + seq, thread_id: thread, seq, ts: T + seq, kind: "assistant_text", role: "assistant", body: { text: `line ${seq}` } }) as ConversationEvent;
const history = [1, 2, 3, 4, 5].map((n) => ev(n));

const { listEvents } = vi.hoisted(() => ({ listEvents: vi.fn() }));
vi.mock("../api/client", async (orig) => ({ ...(await orig<object>()), listEvents, getActivity: () => Promise.resolve(null), threadHistory: () => Promise.resolve([]), listHeld: () => Promise.resolve([]), getTasks: () => Promise.resolve([]), getCommands: () => Promise.resolve([]) }));

const store = await import("./store");
const actions = await import("./actions");

const seqs = (id: number) => (store.getState().events[id] ?? []).map((e) => e.seq);

beforeEach(() => {
  listEvents.mockReset();
  listEvents.mockResolvedValue(history);
  store.set({ events: {}, fetched: {} });
});

describe("thread cache", () => {
  it("a live event for an unopened thread does not stand in for its history", async () => {
    store.set({ events: { 6: [ev(5)] } });
    await actions.loadThread(6);
    expect(listEvents).toHaveBeenCalledTimes(1);
    expect(seqs(6)).toEqual([1, 2, 3, 4, 5]);
    expect(store.getState().fetched[6]).toBe(true);
  });

  it("keeps a live event newer than the download, in order", async () => {
    store.set({ events: { 6: [ev(6)] } });
    await actions.loadThread(6);
    expect(seqs(6)).toEqual([1, 2, 3, 4, 5, 6]);
  });

  it("does not download a loaded thread again", async () => {
    await actions.loadThread(6);
    await actions.loadThread(6);
    expect(listEvents).toHaveBeenCalledTimes(1);
  });

  it("downloads again after the flags are cleared on reconnect", async () => {
    await actions.loadThread(6);
    store.set({ fetched: {} });
    await actions.loadThread(6);
    expect(listEvents).toHaveBeenCalledTimes(2);
  });
});
