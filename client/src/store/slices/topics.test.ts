import { beforeEach, describe, expect, it, vi } from "vitest";
import type { StreamMessage, Thread, Topic } from "../../api/types";

const { listTopics, setEngine } = vi.hoisted(() => ({ listTopics: vi.fn(), setEngine: vi.fn() }));
vi.mock("../../api/client", async (orig) => ({ ...(await orig<object>()), listTopics, setEngine }));

const store = await import("../store");
const { changeEngine } = await import("./topics");
const { handleStream } = await import("./stream");

const topic = (engine: string) =>
  ({ id: 7, name: "guidelines", state: "active", goal: "", threads: [{ id: 99, topic_id: 7, title: "t", state: "idle", engine } as Thread] }) as unknown as Topic;
const engineOf = () => store.getState().topics[0].threads[0].engine;

beforeEach(() => {
  listTopics.mockReset();
  setEngine.mockReset();
  store.set({ topics: [topic("claude-code")] });
});

describe("changing the engine of a thread", () => {
  it("ends on the new engine after a refusal followed by a success", async () => {
    setEngine.mockRejectedValueOnce(new Error("409")).mockResolvedValueOnce({ engine: "agy", applies: "next_start", auto: true });
    await changeEngine(7, 99, "agy");
    expect(engineOf()).toBe("claude-code");
    await changeEngine(7, 99, "agy");
    expect(engineOf()).toBe("agy");
  });
  it("ignores a topics list requested before the change", async () => {
    let release: (t: Topic[]) => void = () => undefined;
    listTopics.mockReturnValueOnce(new Promise<Topic[]>((r) => (release = r)));
    handleStream({ type: "topics" } as unknown as StreamMessage);
    setEngine.mockResolvedValue({ engine: "agy", applies: "next_start", auto: true });
    await changeEngine(7, 99, "agy");
    release([topic("claude-code")]);
    await new Promise((r) => setTimeout(r, 0));
    expect(engineOf()).toBe("agy");
  });
  it("applies the other topics of a refresh that was in flight during the change", async () => {
    const other = { ...topic("claude-code"), id: 8, name: "other" } as Topic;
    let release: (t: Topic[]) => void = () => undefined;
    listTopics.mockReturnValueOnce(new Promise<Topic[]>((r) => (release = r)));
    handleStream({ type: "topics" } as unknown as StreamMessage);
    setEngine.mockResolvedValue({ engine: "agy", applies: "next_start", auto: true });
    await changeEngine(7, 99, "agy");
    release([topic("claude-code"), other]);
    await new Promise((r) => setTimeout(r, 0));
    expect(store.getState().topics.map((t) => t.name)).toEqual(["guidelines", "other"]);
    expect(engineOf()).toBe("agy");
  });
  it("keeps the second choice when the first request fails after it", async () => {
    let fail: (e: Error) => void = () => undefined;
    setEngine.mockReturnValueOnce(new Promise((_, r) => (fail = r))).mockResolvedValueOnce({ engine: "codex", applies: "next_start", auto: true });
    listTopics.mockReturnValue(new Promise(() => undefined));
    const first = changeEngine(7, 99, "agy");
    await changeEngine(7, 99, "codex");
    fail(new Error("409"));
    await first;
    expect(engineOf()).toBe("codex");
  });
  it("reloads the topics when the request fails after the server wrote", async () => {
    setEngine.mockRejectedValue(new Error("network"));
    listTopics.mockResolvedValue([topic("agy")]);
    await changeEngine(7, 99, "agy");
    await vi.waitFor(() => expect(engineOf()).toBe("agy"));
  });
});
