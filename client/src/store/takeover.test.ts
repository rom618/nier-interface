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
