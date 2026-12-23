import { beforeEach, describe, expect, it, vi } from "vitest";
import type { ClosedItem, Item, Topic } from "../api/types";

const { listItems, closedItems } = vi.hoisted(() => ({ listItems: vi.fn(), closedItems: vi.fn() }));
vi.mock("../api/client", async (orig) => ({
  ...(await orig<object>()),
  listItems,
  closedItems,
  listEvents: () => Promise.resolve([]),
  getActivity: () => Promise.resolve(null),
  threadHistory: () => Promise.resolve([]),
  listHeld: () => Promise.resolve([]),
  getTasks: () => Promise.resolve([]),
  getCommands: () => Promise.resolve([]),
  markRead: () => Promise.resolve(),
}));

const store = await import("./store");
const actions = await import("./actions");

const item = (id: number, over: Partial<Item> = {}): Item => ({ id, kind: "later", text: `Item ${id}`, short: `Item ${id}`, topic_id: 46, thread_id: 46, blocking: false, created: id, state: "open", ...over });
const closedRow = (id: number): ClosedItem => ({ id, kind: "question", short: "q", text: "q", topic_id: 46, state: "closed", line: "replied", fail: false, can_run_again: false, sudo: false, by: "person", owner: "person", at: 1 });
const topics = [
  { id: 46, name: "radis", threads: [{ id: 46, topic_id: 46 }] },
  { id: 7, name: "other", threads: [{ id: 7, topic_id: 7 }] },
] as unknown as Topic[];

beforeEach(() => {
  vi.stubGlobal("document", { getElementById: () => null, querySelector: () => null });
  vi.stubGlobal("requestAnimationFrame", (f: () => void) => f());
  listItems.mockReset();
  closedItems.mockReset();
  listItems.mockResolvedValue([]);
  closedItems.mockResolvedValue([]);
  store.resetStore();
  store.set({ topics, current: 46, view: "stats", items: [item(10), item(11, { topic_id: 7, thread_id: 7 }), item(12, { blocking: true, topic_id: 7, thread_id: 7 })] });
});

describe("a clicked item reference", () => {
  it("highlights an open item of the current topic in the later list", async () => {
    await actions.openItemRef(10);
    const s = store.getState();
    expect(s.view).toBe("chat");
    expect(s.openItemId).toBe(10);
    expect(s.railCur).toBe(10);
    expect(s.newItemId).toBe(10);
    expect(s.rail).toBe(false);
    expect(listItems).not.toHaveBeenCalled();
  });

  it("opens the rail on an open item of another topic", async () => {
    await actions.openItemRef(11);
    const s = store.getState();
    expect(s.rail).toBe(true);
    expect(s.current).toBe(46);
    expect([s.openItemId, s.railCur, s.newItemId]).toEqual([11, 11, 11]);
  });

  it("switches to the thread a blocking item waits in", async () => {
    await actions.openItemRef(12);
    expect(store.getState().current).toBe(7);
  });

  it("fetches an open item the store does not hold", async () => {
    listItems.mockResolvedValue([item(99)]);
    await actions.openItemRef(99);
    expect(store.getState().items.map((i) => i.id)).toContain(99);
    expect(store.getState().openItemId).toBe(99);
    expect(closedItems).not.toHaveBeenCalled();
  });

  it("opens the Closed list on a closed item, highlighted", async () => {
    closedItems.mockResolvedValue([closedRow(77)]);
    await actions.openItemRef(77);
    const s = store.getState();
    expect(s.modal).toBe("closed");
    expect(s.closedFocus).toBe(77);
    expect(s.newItemId).toBe(77);
  });

  it("opens the Closed list on an item the store just saw close", async () => {
    store.set({ items: [item(10, { closed: { line: "done", fail: false, blocking: false, log: [] } })] });
    await actions.openItemRef(10);
    expect(store.getState().modal).toBe("closed");
    expect(store.getState().closedFocus).toBe(10);
    expect(closedItems).not.toHaveBeenCalled();
  });

  it("says so when the item does not exist", async () => {
    await actions.openItemRef(404);
    const s = store.getState();
    expect(s.toast?.text).toBe("Item #404 not found");
    expect(s.modal).toBeNull();
  });

  it("says so when the lookup fails", async () => {
    listItems.mockRejectedValue(new Error("down"));
    await actions.openItemRef(404);
    expect(store.getState().toast?.text).toMatch(/^Could not look up item #404/);
  });
});
