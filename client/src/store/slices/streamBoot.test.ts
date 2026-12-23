import { afterEach, describe, expect, it, vi } from "vitest";
import type { BootHealthOut } from "../../api/types";

type OnState = (live: boolean, boot?: BootHealthOut) => void;

const { openStream } = vi.hoisted(() => ({ openStream: vi.fn() }));
vi.mock("../../api/stream", () => ({ openStream }));

const store = await import("../store");
const { init, stopStream } = await import("./stream");

const migrating: BootHealthOut = { ok: false, phase: "migrating", step: "migrate", since: 1, pid: 3, build: "b", api: 1, pending: [43], error: "the database is being updated" };

function server(health: object) {
  const state = { up: false, calls: [] as string[] };
  vi.stubGlobal("document", { body: { classList: { toggle: vi.fn() } } });
  vi.stubGlobal("fetch", async (path: string) => {
    state.calls.push(path);
    if (!state.up && path === "/api/health") return new Response(JSON.stringify(health), { status: 503 });
    if (!state.up) return new Response(JSON.stringify({ error: "the database is being updated" }), { status: 503 });
    if (path === "/api/me") return new Response(JSON.stringify({ read_only: false, mirror: false, as_of: null, host_label: "up" }));
    return new Response(JSON.stringify(path === "/api/workers" ? {} : []));
  });
  return state;
}

const streams = () => openStream.mock.results.map((r) => r.value as { close: ReturnType<typeof vi.fn> });

afterEach(() => {
  stopStream();
  openStream.mockReset();
  vi.unstubAllGlobals();
  store.set({ loaded: false, live: true, boot: null, loadError: null });
});

describe("a window opened while the server is migrating", () => {
  it("shows the database update, waits on the stream, then loads and opens the live stream", async () => {
    openStream.mockImplementation(() => ({ close: vi.fn() }));
    const s = server(migrating);
    const done = init();
    await vi.waitFor(() => expect(openStream).toHaveBeenCalledTimes(1));
    expect(store.getState().boot).toEqual(migrating);
    expect([store.getState().live, store.getState().loaded]).toEqual([false, false]);
    expect(s.calls).toEqual(["/api/me", "/api/health"]);

    const onState = openStream.mock.calls[0][1] as OnState;
    onState(false, { ...migrating, step: "startup" });
    expect(store.getState().boot?.step).toBe("startup");

    s.up = true;
    onState(true);
    await done;
    expect([store.getState().live, store.getState().boot, store.getState().loaded, store.getState().loadError]).toEqual([true, null, true, null]);
    expect(store.getState().hostLabel).toBe("up");
    expect(openStream).toHaveBeenCalledTimes(2);
    expect(streams()[0].close).toHaveBeenCalled();
    expect(streams()[1].close).not.toHaveBeenCalled();
  });

  it("does not wait when the 503 is not a database update", async () => {
    openStream.mockImplementation(() => ({ close: vi.fn() }));
    server({ ok: false, phase: "ready" });
    await init();
    expect([store.getState().loaded, store.getState().boot]).toEqual([true, null]);
    expect(store.getState().loadError).toContain("the database is being updated");
    expect(openStream).toHaveBeenCalledTimes(1);
  });
});
