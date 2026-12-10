import { beforeEach, describe, expect, it, vi } from "vitest";
import type { Item, Topic } from "../api/types";

const { answerItem, closedItems } = vi.hoisted(() => ({ answerItem: vi.fn(), closedItems: vi.fn() }));
vi.mock("../api/client", async (orig) => ({ ...(await orig<object>()), answerItem, closedItems }));

const store = await import("./store");
const actions = await import("./actions");
const selectors = await import("./selectors");
const client = await import("../api/client");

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

const topic = { id: 46, name: "radis", threads: [{ id: 46, topic_id: 46 }] } as unknown as Topic;

const blockers = () => selectors.blockersOf(store.getState(), 46).map((i) => i.id);

beforeEach(() => {
  answerItem.mockReset();
  closedItems.mockReset();
  store.set({ topics: [topic], current: 46, items: [item(156), item(157)], forms: {}, sending: {}, toast: null });
});

describe("an item that left open or selected", () => {
  it("a dismissed item sent by the server leaves every list", () => {
    actions.applyItem(item(157, { state: "dismissed" }));
    expect(store.getState().items.map((i) => i.id)).toEqual([156]);
    expect(blockers()).toEqual([156]);
  });

  it("a dismissed item removed locally is not brought back by the live event", () => {
    actions.dismissItem(157);
    actions.applyItem(item(157, { state: "dismissed" }));
    expect(store.getState().items.map((i) => i.id)).toEqual([156]);
  });

  it("a dismissed item in another topic leaves too", () => {
    store.set({ items: [item(158, { topic_id: 7, thread_id: 7 })] });
    actions.applyItem(item(158, { topic_id: 7, thread_id: 7, state: "dismissed" }));
    expect(store.getState().items).toEqual([]);
  });

  it("a selected item stays", () => {
    actions.applyItem(item(157, { state: "selected", selected: { choice: "yes" } }));
    expect(store.getState().items.map((i) => i.id)).toEqual([156, 157]);
  });
});

describe("answers on their way", () => {
  const answered = () => store.set({ forms: { 46: { idx: 0, answers: { 156: { sel: 0 }, 157: { sel: 0 } } } } });

  it("the form hides the items it just sent until the server has answered each", async () => {
    answered();
    let release: (v: Item) => void = () => undefined;
    answerItem.mockImplementationOnce(() => new Promise<Item>((r) => (release = r)));
    answerItem.mockImplementationOnce(() => Promise.resolve(item(157, { state: "closed", closed: { line: "done", fail: false, blocking: true, log: [] } })));
    const sent = actions.sendAnswers();
    expect(blockers()).toEqual([]);
    release(item(156, { state: "closed", closed: { line: "done", fail: false, blocking: true, log: [] } }));
    await sent;
    expect(blockers()).toEqual([]);
    expect(store.getState().sending).toEqual({});
  });

  it("an item whose send failed comes back in the form", async () => {
    answered();
    answerItem.mockRejectedValue(new Error("down"));
    await actions.sendAnswers();
    expect(blockers()).toEqual([156, 157]);
    expect(store.getState().toast?.text).toBe("Answer not sent: down");
  });

  it("an answer that meets a dismissed item says so and the form drops it", async () => {
    answered();
    answerItem.mockResolvedValueOnce(item(156, { state: "closed", closed: { line: "done", fail: false, blocking: true, log: [] } }));
    answerItem.mockRejectedValueOnce(new client.ApiError(409, "item is not open; undo it first"));
    closedItems.mockResolvedValue([{ id: 157, kind: "question", short: "q", text: "q", topic_id: 46, state: "dismissed", line: "dismissed", fail: false, by: "person", owner: "person", at: 1 }]);
    await actions.sendAnswers();
    expect(store.getState().toast?.text).toBe("This question was already dismissed");
    expect(blockers()).toEqual([]);
    expect(store.getState().items.map((i) => i.id)).toEqual([]);
  });

  it("an answer that meets an already answered item says so", async () => {
    store.set({ items: [item(157)], forms: { 46: { idx: 0, answers: { 157: { sel: 0 } } } } });
    answerItem.mockRejectedValueOnce(new client.ApiError(409, "item is not open; undo it first"));
    closedItems.mockResolvedValue([{ id: 157, kind: "question", short: "q", text: "q", topic_id: 46, state: "closed", line: "x", fail: false, by: "person", owner: "person", at: 1 }]);
    await actions.sendAnswers();
    expect(store.getState().toast?.text).toBe("This question was already answered");
    expect(blockers()).toEqual([]);
  });
});
