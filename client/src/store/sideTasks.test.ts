import { beforeEach, describe, expect, it, vi } from "vitest";
import type { Topic } from "../api/types";

const store = await import("./store");
const side = await import("./slices/side");

const topic = (engine: string) => ({ id: 7, name: "t", threads: [{ id: 7, topic_id: 7, engine }] }) as unknown as Topic;

beforeEach(() => {
  vi.stubGlobal("window", { matchMedia: () => ({ matches: false }) });
  store.set({ current: 7, sideViews: { 7: "files" }, agPhone: false });
});

describe("Alt+T opens the tasks panel for every engine", () => {
  it.each(["claude-code", "agy", "pi", "codex"])("%s", (engine) => {
    store.set({ topics: [topic(engine)] });
    side.showTasks();
    expect(store.getState().sideViews[7]).toBeUndefined();
  });
});
