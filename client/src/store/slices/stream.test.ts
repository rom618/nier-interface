import { beforeEach, describe, expect, it, vi } from "vitest";
import type { Thread, Topic } from "../../api/types";

const { withdrawMessage } = vi.hoisted(() => ({ withdrawMessage: vi.fn() }));
vi.mock("../../api/client", async (orig) => ({ ...(await orig<object>()), withdrawMessage }));

const store = await import("../store");
const { editFailed } = await import("./stream");
const { drafts } = await import("../../logic/drafts");

const topic = { id: 7, name: "t", state: "active", goal: "", threads: [{ id: 99, topic_id: 7, title: "t", state: "idle", engine: "claude-code" } as Thread] } as unknown as Topic;
const bubble = { id: 5, kind: "user_text", body: { text: "words" } };

beforeEach(() => {
  const mem = new Map<string, string>();
  vi.stubGlobal("localStorage", { getItem: (k: string) => mem.get(k) ?? null, setItem: (k: string, v: string) => void mem.set(k, v) });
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
});
