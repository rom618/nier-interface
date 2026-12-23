import { beforeEach, describe, expect, it } from "vitest";
import type { Topic } from "../api/types";

const store = await import("./store");
const actions = await import("./actions");
const { rt } = await import("./runtime");

const topic = { id: 46, name: "radis", threads: [{ id: 46, topic_id: 46, engine: "claude-code" }] } as unknown as Topic;
const view = (name: string, capabilities: string[]) => ({ name, label: name, capabilities, models: [], models_error: null }) as never;
const flush = () => new Promise((r) => setTimeout(r, 0));

let finish: () => void = () => undefined;

beforeEach(() => {
  store.set({ topics: [topic], current: 46, events: {}, forms: {}, sending: {}, toast: null, modal: null, engines: {}, commands: {} });
  rt.enginesLoad = new Promise<void>((resolve) => (finish = resolve));
});

describe("before the engines have loaded", () => {
  it("a slash command waits for them instead of being refused", async () => {
    actions.sendComposer("/context", false);
    await flush();
    expect(store.getState().modal).toBe(null);
    expect(store.getState().events[46] ?? []).toEqual([]);
    store.set({ engines: { "claude-code": view("claude-code", ["models", "effort"]) } });
    finish();
    await flush();
    expect(store.getState().modal).toBe("meta");
    expect(JSON.stringify(store.getState().events[46] ?? [])).not.toContain("is not available");
  });

  it("a new thread takes the topic's default engine once the engines are known", async () => {
    let picked: string | null = null;
    void actions.startEngine("pi").then((name) => (picked = name));
    await flush();
    expect(picked).toBe(null);
    store.set({ engines: { "claude-code": view("claude-code", []), pi: view("pi", []) } });
    finish();
    await flush();
    expect(picked).toBe("pi");
  });
});
