import { beforeEach, describe, expect, it, vi } from "vitest";
import type { Thread, Topic } from "../api/types";

const { markRead } = vi.hoisted(() => ({ markRead: vi.fn() }));
vi.mock("../api/client", async (orig) => ({
  ...(await orig<object>()),
  markRead,
  listEvents: vi.fn().mockResolvedValue([]),
  getCommands: vi.fn().mockResolvedValue([]),
}));

const store = await import("./store");
const actions = await import("./actions");

const th = (id: number, state: Thread["state"], last: number): Thread =>
  ({ id, topic_id: 69, parent_thread_id: null, title: `t${id}`, base: "active", state, last_line: "", depth: 0, archived: false, last_activity: last, engine: "claude-code" }) as Thread;
const topic = (threads: Thread[]) => ({ id: 69, name: "vertige", state: "active", goal: "", threads }) as unknown as Topic;

beforeEach(() => {
  markRead.mockReset().mockResolvedValue({ read_seq: 1 });
});

describe("opening a slot whose tag comes from a thread", () => {
  it("goes to the thread waiting on the person, not the one opened last, and marks it read", async () => {
    store.set({ topics: [topic([th(1, "idle", 10), th(2, "idle", 20)])], items: [], workers: {}, turn: { 2: true }, current: 1, lastThread: { 69: 1 } });
    actions.openTopic(69);
    await vi.waitFor(() => expect(store.getState().current).toBe(2));
    expect(markRead).toHaveBeenCalledWith(2);
    expect(store.getState().topics[0].threads.map((t) => t.state)).toEqual(["idle", "idle"]);
  });
  it("stays on the last opened thread when nothing waits", async () => {
    store.set({ topics: [topic([th(1, "idle", 10), th(2, "idle", 20)])], items: [], workers: {}, turn: {}, current: 2, lastThread: { 69: 1 } });
    actions.openTopic(69);
    await vi.waitFor(() => expect(store.getState().current).toBe(1));
  });
});
