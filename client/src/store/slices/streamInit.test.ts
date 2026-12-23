import { afterEach, describe, expect, it, vi } from "vitest";

const { getEngines } = vi.hoisted(() => ({ getEngines: vi.fn() }));
vi.mock("../../api/client", async (orig) => ({
  ...(await orig<object>()),
  getMe: vi.fn().mockResolvedValue({ read_only: false, mirror: false, as_of: null, host_label: null }),
  getUsage: vi.fn().mockResolvedValue(null),
  getThreadAccounts: vi.fn().mockResolvedValue([]),
  listTopics: vi.fn().mockResolvedValue([]),
  listItems: vi.fn().mockResolvedValue([]),
  getWorkers: vi.fn().mockResolvedValue({}),
  getStats: vi.fn().mockResolvedValue(null),
  getLaposte: vi.fn().mockResolvedValue(null),
  getEngines,
}));
vi.mock("../../api/stream", () => ({ openStream: vi.fn(() => ({ close: vi.fn() })) }));

const store = await import("../store");
const { init } = await import("./stream");

afterEach(() => {
  vi.unstubAllGlobals();
});

describe("the first screen", () => {
  it("shows the window while the engines request is still pending, then fills the engines", async () => {
    vi.stubGlobal("document", { body: { classList: { toggle: vi.fn() } } });
    let answer: (list: unknown[]) => void = () => undefined;
    getEngines.mockReturnValue(new Promise((resolve) => (answer = resolve)));
    await init();
    expect(store.getState().loaded).toBe(true);
    expect(store.getState().engines).toEqual({});
    answer([{ name: "pi", label: "pi", models: [] }]);
    await vi.waitFor(() => expect(Object.keys(store.getState().engines)).toEqual(["pi"]));
  });
});
