import { beforeEach, describe, expect, it, vi } from "vitest";
import type { Item, Topic } from "../api/types";

const { sendMessage, answerItem, markRead, listEvents } = vi.hoisted(() => {
  vi.stubGlobal("window", new EventTarget());
  return { sendMessage: vi.fn(), answerItem: vi.fn(), markRead: vi.fn(), listEvents: vi.fn() };
});
vi.mock("../api/client", async (orig) => ({ ...(await orig<object>()), sendMessage, answerItem, markRead, listEvents }));

const store = await import("./store");
const actions = await import("./actions");
const selectors = await import("./selectors");
const apiClient = await import("../api/client");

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
    expect(blockers()).toEqual([4]);
  });

  it("keeps them closed when the server says it overtook them", async () => {
    sendMessage.mockResolvedValue({ event_id: 9, overtaken: [1, 2] });
    actions.sendComposer("use green", false);
    await flush();
    expect(blockers()).toEqual([4]);
  });

  it("brings them back, with a toast, when the send fails", async () => {
    sendMessage.mockRejectedValue(new apiClient.ApiError(400, "boom"));
    actions.sendComposer("use green", false);
    await flush();
    expect(blockers()).toEqual([1, 2, 4]);
    expect(store.getState().toast?.text).toContain("the form is back");
  });

  it("brings them back when the server closed none", async () => {
    sendMessage.mockResolvedValue({ event_id: 9 });
    actions.sendComposer("use green", false);
    await flush();
    expect(blockers()).toEqual([1, 2, 4]);
  });
});

describe("UC-takeover-4: the store holds a form that arrives while the person types", () => {
  it("hides it for 15 s after the last keystroke, then shows it and keeps it", () => {
    vi.useFakeTimers();
    vi.setSystemTime(100000);
    store.set({ items: [], typedAt: {}, formHold: {} });
    actions.noteTyping(46, "stop");
    actions.applyItem(item(7));
    expect(blockers()).toEqual([]);
    expect(store.getState().formHold).toEqual({ 7: 46 });
    vi.setSystemTime(100000 + 14999);
    actions.releaseHeldForms();
    expect(blockers()).toEqual([]);
    vi.setSystemTime(100000 + 15000);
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
    vi.setSystemTime(10000);
    actions.noteTyping(46, "ab");
    actions.applyItem(item(8));
    vi.setSystemTime(20000);
    actions.releaseHeldForms();
    expect(blockers()).toEqual([]);
    vi.setSystemTime(25000);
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

describe("UC-takeover-7: a form shows only in the thread that asked it", () => {
  const two = { id: 46, name: "radis", threads: [{ id: 46, topic_id: 46, engine: "claude-code" }, { id: 47, topic_id: 46, engine: "claude-code" }] } as unknown as Topic;
  const here = (thread: number) => selectors.blockersOf(store.getState(), thread).map((i) => i.id);

  beforeEach(() => {
    answerItem.mockReset();
    markRead.mockReset().mockResolvedValue(undefined);
    listEvents.mockReset().mockResolvedValue([]);
    store.set({ topics: [two], current: 46, items: [item(1), item(5, { thread_id: 47 })], events: {}, forms: {}, sending: {}, toast: null });
  });

  it("shows an item of thread 47 only while thread 47 is current", () => {
    store.set({ items: [item(5, { thread_id: 47 })] });
    expect(here(46)).toEqual([]);
    store.set({ current: 47 });
    expect(here(47)).toEqual([5]);
  });

  it("keeps the form state of each thread apart", async () => {
    store.set({ forms: { 46: { idx: 0, answers: { 1: { sel: 0 } } } } });
    await actions.openThread(47);
    expect(store.getState().forms[47]).toEqual({ idx: 0, answers: {} });
    expect(store.getState().forms[46]).toEqual({ idx: 0, answers: { 1: { sel: 0 } } });
  });

  it("sends only the answers of the current thread", async () => {
    answerItem.mockResolvedValue(item(1, { state: "closed", closed: { line: "done", fail: false, blocking: true, log: [] } }));
    store.set({ forms: { 46: { idx: 0, answers: { 1: { sel: 0 } } }, 47: { idx: 0, answers: { 5: { sel: 0 } } } } });
    await actions.sendAnswers();
    expect(answerItem.mock.calls.map((c) => c[0])).toEqual([1]);
  });

  it("shows two items of the same thread, oldest first", () => {
    store.set({ items: [item(8, { created: 20 }), item(7, { created: 10 })] });
    expect(here(46)).toEqual([7, 8]);
  });
});

describe("UC-takeover-8: the other threads show where a question waits", () => {
  const three = {
    id: 46,
    name: "radis",
    threads: [46, 47, 48].map((id) => ({ id, topic_id: 46, engine: "claude-code" })),
  } as unknown as Topic;
  const other = { id: 9, name: "other", threads: [{ id: 90, topic_id: 9, engine: "claude-code" }] } as unknown as Topic;
  const elsewhere = () => selectors.formsElsewhere(store.getState()).map((i) => i.id);

  beforeEach(() => {
    store.set({ topics: [three, other], current: 46, items: [item(5, { thread_id: 47 })], sending: {}, formHold: {} });
  });

  it("lists an item waiting in another thread, and not once that thread is current", () => {
    expect(elsewhere()).toEqual([5]);
    store.set({ current: 47 });
    expect(elsewhere()).toEqual([]);
  });

  it("leaves out sending, closed, laposte and held items", () => {
    store.set({
      items: [
        item(5, { thread_id: 47 }),
        item(6, { thread_id: 47 }),
        item(7, { thread_id: 47, closed: { line: "done", fail: false, blocking: true, log: [] } }),
        item(8, { thread_id: 47, laposte: { mid: "m", short: "LP", stage: "triage", body: "", replies: [], attachments: [], transfer: false } as unknown as Item["laposte"] }),
        item(9, { thread_id: 47 }),
      ],
      sending: { 6: true },
      formHold: { 9: 46 },
    });
    expect(elsewhere()).toEqual([5]);
  });

  it("leaves out another topic's item", () => {
    store.set({ items: [item(5, { thread_id: 90, topic_id: 9 })] });
    expect(elsewhere()).toEqual([]);
  });

  it("lists several threads, oldest first", () => {
    store.set({ items: [item(6, { thread_id: 48, created: 20 }), item(5, { thread_id: 47, created: 10 })] });
    expect(elsewhere()).toEqual([5, 6]);
  });
});
