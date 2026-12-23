import { beforeEach, describe, expect, it, vi } from "vitest";
import type { Topic } from "../api/types";

const { sendMessage, listEvents, storage } = vi.hoisted(() => {
  const data = new Map<string, string>();
  const storage = {
    getItem: (k: string) => data.get(k) ?? null,
    setItem: (k: string, v: string) => void data.set(k, v),
    removeItem: (k: string) => void data.delete(k),
    key: (i: number) => [...data.keys()][i] ?? null,
    clear: () => data.clear(),
    get length() {
      return data.size;
    },
  };
  vi.stubGlobal("window", Object.assign(new EventTarget(), { localStorage: storage }));
  return { sendMessage: vi.fn(), listEvents: vi.fn().mockResolvedValue([]), storage };
});
vi.mock("../api/client", async (orig) => ({ ...(await orig<object>()), sendMessage, listEvents }));

const store = await import("./store");
const actions = await import("./actions");
const apiClient = await import("../api/client");
const { drafts } = await import("../logic/drafts");
const { unsent } = await import("../logic/unsent");
const { rt } = await import("./runtime");

const topic = { id: 46, name: "radis", threads: [{ id: 46, topic_id: 46, engine: "claude-code" }] } as unknown as Topic;
const flush = () => new Promise((r) => setTimeout(r, 0));
const mine = () => (store.getState().events[46] ?? []).filter((e) => e.kind === "user_text");

beforeEach(() => {
  vi.useRealTimers();
  storage.clear();
  rt.inFlight.clear();
  rt.retries.clear();
  sendMessage.mockReset();
  store.set({ topics: [topic], current: 46, items: [], events: {}, forms: {}, sending: {}, toast: null });
});

describe("a message is not lost when the send fails", () => {
  it("keeps the text pending through a network error and delivers it once with the same client id", async () => {
    vi.useFakeTimers();
    sendMessage.mockRejectedValueOnce(new TypeError("fetch failed")).mockResolvedValueOnce({ event_id: 9 });
    actions.sendComposer("my last message", false, false, true);
    await vi.advanceTimersByTimeAsync(0);
    expect(unsent.list(46).map((u) => u.text)).toEqual(["my last message"]);
    expect(mine()[0].kind === "user_text" && mine()[0].body.error).toBe("not sent yet, retrying");
    expect(drafts.cleared(46)).not.toContain("my last message");
    await vi.advanceTimersByTimeAsync(1000);
    expect(sendMessage).toHaveBeenCalledTimes(2);
    expect(sendMessage.mock.calls[1][1].client_id).toBe(sendMessage.mock.calls[0][1].client_id);
    expect(unsent.list(46)).toEqual([]);
    expect(drafts.cleared(46)).toContain("my last message");
    expect(mine().map((e) => e.id)).toEqual([9]);
  });

  it("retries a 5xx too, and again on a reconnect without waiting", async () => {
    vi.useFakeTimers();
    sendMessage.mockRejectedValueOnce(new apiClient.ApiError(502, "bad gateway")).mockRejectedValueOnce(new apiClient.ApiError(502, "bad gateway")).mockResolvedValueOnce({ event_id: 4 });
    actions.sendComposer("hello", false, false, true);
    await vi.advanceTimersByTimeAsync(0);
    await vi.advanceTimersByTimeAsync(1000);
    expect(sendMessage).toHaveBeenCalledTimes(2);
    actions.retryUnsentNow();
    await vi.advanceTimersByTimeAsync(0);
    expect(sendMessage).toHaveBeenCalledTimes(3);
    expect(unsent.list(46)).toEqual([]);
    expect(drafts.cleared(46)).toContain("hello");
  });

  it("puts the text back in the box with the error on a 4xx, and does not retry", async () => {
    vi.useFakeTimers();
    const filled: string[] = [];
    window.addEventListener("nier-fill-composer", (e) => filled.push((e as CustomEvent<string>).detail));
    sendMessage.mockRejectedValue(new apiClient.ApiError(409, "thread done or paused"));
    actions.sendComposer("too late", false, false, true);
    await vi.advanceTimersByTimeAsync(0);
    expect(filled).toEqual(["too late"]);
    expect(store.getState().toast?.text).toContain("thread done or paused");
    expect(unsent.list(46)).toEqual([]);
    expect(mine()).toEqual([]);
    expect(drafts.cleared(46)).not.toContain("too late");
    await vi.advanceTimersByTimeAsync(60000);
    expect(sendMessage).toHaveBeenCalledTimes(1);
  });

  it("sends again, after a reload, what was still pending", async () => {
    unsent.add(46, { clientId: "left-over", text: "from before the restart", shell: false, now: false, created: 1, owner: "closed-window", lease: 0 });
    sendMessage.mockResolvedValue({ event_id: 12 });
    actions.resumeUnsent();
    await flush();
    await flush();
    expect(sendMessage).toHaveBeenCalledWith(46, expect.objectContaining({ text: "from before the restart", client_id: "left-over" }));
    expect(unsent.list(46)).toEqual([]);
  });

  it("shows the bubble of what another window is sending, without sending it", async () => {
    unsent.add(46, { clientId: "theirs2", text: "theirs shown", shell: false, now: false, created: 1, owner: "other-window", lease: Date.now() + 20000 });
    actions.resumeUnsent();
    await flush();
    await flush();
    expect(mine().map((e) => e.kind === "user_text" && e.body.text)).toEqual(["theirs shown"]);
    expect(sendMessage).not.toHaveBeenCalled();
  });

  it("drops the bubble of another window's message when its stored entry disappears", async () => {
    unsent.add(46, { clientId: "gone", text: "refused over there", shell: false, now: false, created: 1, owner: "other-window", lease: Date.now() + 20000 });
    actions.resumeUnsent();
    await flush();
    await flush();
    expect(mine()).toHaveLength(1);
    unsent.remove(46, "gone");
    window.dispatchEvent(new Event("storage"));
    expect(mine()).toHaveLength(0);
  });

  it("does not retry a 500, it brings the text back like a 4xx", async () => {
    vi.useFakeTimers();
    const filled: string[] = [];
    window.addEventListener("nier-fill-composer", (e) => filled.push((e as CustomEvent<string>).detail));
    sendMessage.mockRejectedValue(new apiClient.ApiError(500, "internal error"));
    actions.sendComposer("plain 500", false, false, true);
    await vi.advanceTimersByTimeAsync(0);
    expect(filled).toContain("plain 500");
    await vi.advanceTimersByTimeAsync(60000);
    expect(sendMessage).toHaveBeenCalledTimes(1);
  });

  it("says so when the browser refuses to keep the message", async () => {
    vi.useFakeTimers();
    const set = storage.setItem;
    storage.setItem = () => {
      throw new Error("quota");
    };
    sendMessage.mockReturnValue(new Promise(() => {}));
    actions.sendComposer("no room", false, false, true);
    await vi.advanceTimersByTimeAsync(0);
    storage.setItem = set;
    expect(store.getState().toast?.text).toContain("Could not save the unsent message");
  });

  it("leaves alone what another open window is still sending", async () => {
    unsent.add(46, { clientId: "theirs", text: "in flight elsewhere", shell: false, now: false, created: 1, owner: "other-window", lease: Date.now() + 20000 });
    actions.resumeUnsent();
    await flush();
    await flush();
    expect(sendMessage).not.toHaveBeenCalled();
    expect(unsent.list(46)).toHaveLength(1);
  });

  it("shows the bubble of a resumed message even when the thread was not loaded yet", async () => {
    unsent.add(46, { clientId: "cold", text: "shown at once", shell: false, now: false, created: 1, owner: "closed-window", lease: 0 });
    sendMessage.mockReturnValue(new Promise(() => {}));
    actions.resumeUnsent();
    await flush();
    await flush();
    expect(mine().map((e) => e.kind === "user_text" && e.body.text)).toEqual(["shown at once"]);
  });

  it("stops retrying and forgets the text when the person edits it", async () => {
    vi.useFakeTimers();
    sendMessage.mockRejectedValue(new TypeError("fetch failed"));
    actions.sendComposer("edit me", false, false, true);
    await vi.advanceTimersByTimeAsync(0);
    const id = mine()[0].id;
    actions.editFailed(46, id);
    await vi.advanceTimersByTimeAsync(60000);
    expect(sendMessage).toHaveBeenCalledTimes(1);
    expect(unsent.list(46)).toEqual([]);
  });
});
