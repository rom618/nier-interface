import { beforeEach, describe, expect, it, vi } from "vitest";
import type { Item, Topic } from "../api/types";

const { sendMessage } = vi.hoisted(() => ({ sendMessage: vi.fn() }));
vi.mock("../api/client", async (orig) => ({ ...(await orig<object>()), sendMessage }));

const store = await import("./store");
const actions = await import("./actions");
const selectors = await import("./selectors");

const item = (id: number, over: Partial<Item> = {}): Item => ({
  id,
  kind: "question",
  text: `Question ${id}`,
  short: `Question ${id}`,
  topic_id: 46,
  thread_id: 46,
  blocking: true,
  created: id,
  state: "open",
  choices: [{ id: "yes", label: "Oui" }],
  allow_other: true,
  ...over,
});

const topic = { id: 46, name: "radis", threads: [{ id: 46, topic_id: 46, engine: "claude-code" }] } as unknown as Topic;
const blockers = () => selectors.blockersOf(store.getState(), 46).map((i) => i.id);
const flush = () => new Promise((r) => setTimeout(r, 0));

beforeEach(() => {
  sendMessage.mockReset();
  store.set({ topics: [topic], current: 46, items: [item(1), item(2, { kind: "permission" }), item(3, { thread_id: 47 }), item(4, { kind: "script" })], events: {}, forms: {}, sending: {}, toast: null });
});

describe("UC-takeover-3: sending closes the forms of the thread at once", () => {
  it("hides this thread's questions and permissions and leaves the rest", () => {
    sendMessage.mockReturnValue(new Promise(() => {}));
    actions.sendComposer("use green", false);
    expect(blockers()).toEqual([3, 4]);
  });

  it("keeps them closed when the server says it overtook them", async () => {
    sendMessage.mockResolvedValue({ event_id: 9, overtaken: [1, 2] });
    actions.sendComposer("use green", false);
    await flush();
    expect(blockers()).toEqual([3, 4]);
  });

  it("brings them back, with a toast, when the send fails", async () => {
    sendMessage.mockRejectedValue(new Error("boom"));
    actions.sendComposer("use green", false);
    await flush();
    expect(blockers()).toEqual([1, 2, 3, 4]);
    expect(store.getState().toast?.text).toContain("the form is back");
  });

  it("brings them back when the server closed none", async () => {
    sendMessage.mockResolvedValue({ event_id: 9 });
    actions.sendComposer("use green", false);
    await flush();
    expect(blockers()).toEqual([1, 2, 3, 4]);
  });
});

describe("UC-takeover-4: the store holds a form that arrives while the person types", () => {
  it("hides it for 20 s after the last keystroke, then shows it and keeps it", () => {
    vi.useFakeTimers();
    vi.setSystemTime(100000);
    store.set({ items: [], typedAt: {}, formHold: {} });
    actions.noteTyping(46, "stop");
    actions.applyItem(item(7));
    expect(blockers()).toEqual([]);
    expect(store.getState().formHold).toEqual({ 7: 46 });
    vi.setSystemTime(100000 + 19999);
    actions.releaseHeldForms();
    expect(blockers()).toEqual([]);
    vi.setSystemTime(100000 + 20000);
    actions.releaseHeldForms();
    expect(blockers()).toEqual([7]);
    actions.noteTyping(46, "stop again");
    expect(blockers()).toEqual([7]);
    vi.useRealTimers();
  });

  it("a keystroke keeps pushing the end, and a form arriving after a quiet pause shows at once", () => {
    vi.useFakeTimers();
    vi.setSystemTime(0);
    store.set({ items: [], typedAt: {}, formHold: {} });
    actions.noteTyping(46, "a");
    vi.setSystemTime(15000);
    actions.noteTyping(46, "ab");
    actions.applyItem(item(8));
    vi.setSystemTime(30000);
    actions.releaseHeldForms();
    expect(blockers()).toEqual([]);
    vi.setSystemTime(35000);
    actions.releaseHeldForms();
    expect(blockers()).toEqual([8]);
    actions.applyItem(item(9));
    expect(blockers()).toEqual([8, 9]);
    vi.useRealTimers();
  });

  it("emptying the box or sending ends the typing", () => {
    vi.useFakeTimers();
    vi.setSystemTime(1000);
    store.set({ items: [], typedAt: {}, formHold: {} });
    actions.noteTyping(46, "a");
    actions.noteTyping(46, "");
    actions.applyItem(item(10));
    expect(blockers()).toEqual([10]);
    vi.useRealTimers();
  });
});
