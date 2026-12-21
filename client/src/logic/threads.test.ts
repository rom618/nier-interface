import { describe, expect, it } from "vitest";
import type { ConversationEvent, Item, Thread, Topic, WorkerState } from "../api/types";
import { byActivity, byWaiting, defaultThread, deriveStates, flat, groupOf, markLabel, markOf, nextWait, topicSubtitle, topicState, touchThread, turnThread, waitTargets, waitingSince, workerTurnUpdate } from "./threads";

const th = (id: number, base: Thread["base"] = "active"): Thread => ({ id, topic_id: 1, parent_thread_id: null, title: "t", base, state: "idle", last_line: "", depth: 0, archived: false, last_activity: 0, engine: "claude-code" });
const topic = (threads: Thread[], state: Topic["state"] = "active"): Topic => ({ id: 1, name: "a", kind: "area", state, folder: "", perm_mode: "auto", goal: "", doc_page: "", notes: "", open_items: 0, needs_you: false, started: true, default_engine: "claude-code", last_activity: 0, threads });
const blocking: Item = { id: 1, kind: "permission", text: "", short: "", topic_id: 1, thread_id: 1, blocking: true, created: 0 };

describe("thread state derivation", () => {
  it("blocked beats working beats your turn", () => {
    const t = [topic([th(1), th(2), th(3), th(4)])];
    const out = deriveStates(t, [blocking], { 1: "working", 2: "working" }, { 3: true }, {});
    expect(out[0].threads.map((x) => x.state)).toEqual(["needs-you", "working", "your-turn", "idle"]);
  });
  it("keeps paused and done", () => {
    const out = deriveStates([topic([th(1, "paused"), th(2, "done")])], [blocking], {}, {}, {});
    expect(out[0].threads.map((x) => x.state)).toEqual(["paused", "done"]);
  });
  it("returns the same objects when nothing changed", () => {
    const t = [topic([th(1)])];
    expect(deriveStates(t, [], {}, {}, {})).toBe(t);
  });
  it("a worker leaving working does not guess the unread mark (the server knows the read position); a new turn clears it", () => {
    expect(workerTurnUpdate("working", "warm", {}, 7)[7]).toBeUndefined();
    expect(workerTurnUpdate("warm", "working", { 7: true }, 7)[7]).toBe(false);
  });
  it("groups topics by state", () => {
    expect(groupOf(topic([th(1, "paused")]), [])).toBe("paused");
    expect(groupOf(topic([th(1)], "done"), [])).toBe("done");
    expect(groupOf(topic([th(1)]), [blocking])).toBe("needs");
    expect(groupOf(topic([th(1)]), [])).toBe("recent");
    expect(groupOf(topic([{ ...th(1), state: "your-turn" }]), [])).toBe("turn");
    expect(groupOf(topic([{ ...th(1), state: "your-turn" }, { ...th(2), state: "working" }]), [])).toBe("working");
    expect(groupOf(topic([{ ...th(1), state: "your-turn" }]), [blocking])).toBe("needs");
  });
});

describe("waiting age and slot subtitle", () => {
  const turnThread = (id: number, title = "t"): Thread => ({ ...th(id), title, state: "your-turn" });
  const reply = (id: number, thread: number, ts: number): ConversationEvent => ({ id, thread_id: thread, seq: id, ts, kind: "assistant_text", role: "assistant", body: { text: "x" } });
  it("a needs-you topic waits since its oldest open blocking item", () => {
    const items: Item[] = [{ ...blocking, id: 2, created: 500 }, { ...blocking, id: 3, created: 200 }, { ...blocking, id: 4, created: 100, closed: { line: "", fail: false, blocking: true, log: [] } }];
    expect(waitingSince(topic([th(1)]), items, {})).toBe(200);
  });
  it("an unread reply waits since the last assistant line of the store, else the topic's last activity", () => {
    const t = { ...topic([turnThread(1), turnThread(2)]), last_activity: 900 };
    const local: ConversationEvent = { ...reply(-1, 1, 9999) };
    expect(waitingSince(t, [], { 1: [reply(10, 1, 300), reply(11, 1, 400), local] })).toBe(400);
    expect(waitingSince({ ...t, threads: [turnThread(2)] }, [], {})).toBe(900);
    expect(waitingSince({ ...t, last_activity: 0, threads: [turnThread(2)] }, [], {})).toBeNull();
  });
  it("a working or idle topic has no waiting age", () => {
    expect(waitingSince(topic([{ ...th(1), state: "working" }, turnThread(2)]), [], {})).toBeNull();
    expect(waitingSince(topic([th(1)]), [], {})).toBeNull();
  });
  it("the subtitle is the open thread's title, or the goal when the title repeats the name", () => {
    const t = { ...topic([{ ...th(1), title: "a" }, { ...th(2), title: "backup timer" }]), goal: "keep the NAS safe" };
    expect(topicSubtitle(t, 2)).toBe("backup timer");
    expect(topicSubtitle(t, 1)).toBe("keep the NAS safe");
    expect(topicSubtitle(t, undefined)).toBe("keep the NAS safe");
    expect(topicSubtitle({ ...t, goal: "" }, 1)).toBe("");
  });
});

describe("your turn order", () => {
  it("puts the topic waiting longest first", () => {
    const turn = (id: number, name: string, last: number): Topic => ({ ...topic([{ ...th(id * 10), topic_id: id, state: "your-turn" }]), id, name, last_activity: last });
    const list = [turn(1, "new", 900), turn(2, "old", 100), turn(3, "mid", 500)];
    expect(byWaiting(list, [], {}).map((t) => t.name)).toEqual(["old", "mid", "new"]);
    const reply: ConversationEvent = { id: 5, thread_id: 10, seq: 1, ts: 50, kind: "assistant_text", role: "assistant", body: { text: "x" } };
    expect(byWaiting(list, [], { 10: [reply] }).map((t) => t.name)).toEqual(["new", "old", "mid"]);
  });
});

describe("thread order and archive", () => {
  const at = (id: number, last_activity: number, archived = false): Thread => ({ ...th(id), title: `t${id}`, last_activity, archived });
  it("puts the most recently active thread first, ties by id", () => {
    expect(byActivity([at(1, 10), at(2, 30), at(3, 20), at(4, 20)]).map((t) => t.id)).toEqual([2, 3, 4, 1]);
  });
  it("lists archived threads apart and keeps a child under its shown parent", () => {
    const child = { ...at(3, 40), parent_thread_id: 1 };
    const t = topic([at(2, 50), at(1, 10), child, at(4, 60, true)]);
    expect(flat(t).map((x) => [x.thread.id, x.depth])).toEqual([[2, 0], [1, 0], [3, 1]]);
    expect(flat(t, true).map((x) => x.thread.id)).toEqual([4]);
    expect(flat({ ...t, threads: [{ ...at(1, 10), archived: true }, child] }).map((x) => [x.thread.id, x.depth])).toEqual([[3, 0]]);
  });
  it("opens the most recent thread by default, an archived one only when nothing else is left", () => {
    expect(defaultThread(topic(byActivity([at(1, 10), at(2, 30)])), undefined)).toBe(2);
    expect(defaultThread(topic([at(1, 10, true)]), undefined)).toBe(1);
  });
  it("a new visible message moves its thread to the top; other events and older ones do not", () => {
    const topics = [topic([at(2, 50), at(1, 10)])];
    const ev = (kind: ConversationEvent["kind"], ts: number, id = 9): ConversationEvent => ({ id, thread_id: 1, seq: 1, ts, kind, role: "assistant", body: { text: "x" } }) as ConversationEvent;
    expect(touchThread(topics, ev("assistant_text", 60))[0].threads.map((t) => t.id)).toEqual([1, 2]);
    expect(touchThread(topics, ev("tool_call", 60))).toBe(topics);
    expect(touchThread(topics, ev("assistant_text", 5))).toBe(topics);
    expect(touchThread(topics, ev("user_text", 60, -1))).toBe(topics);
  });
});

describe("what waits on the person", () => {
  const it2 = (id: number, thread: number, created: number, extra: Partial<Item> = {}): Item => ({ ...blocking, id, thread_id: thread, created, ...extra });
  it("lists open blocking items oldest first with their thread, skipping answered, closed and non-blocking ones", () => {
    const t = topic([th(1), th(2), th(3)]);
    const items = [it2(1, 1, 30), it2(2, 2, 10), it2(3, 3, 5), it2(4, 3, 1, { blocking: false }), it2(5, 3, 2, { closed: { blocking: true } as Item["closed"] }), { ...it2(6, 1, 3), topic_id: 9 }];
    expect(waitTargets(t, items, { 3: {} }).map((x) => [x.item, x.thread])).toEqual([[2, 2], [1, 1]]);
  });
  it("adds a needs-you thread with nothing left to answer after the items", () => {
    const t = topic([{ ...th(1), state: "needs-you" }, { ...th(2), state: "needs-you" }]);
    expect(waitTargets(t, [it2(1, 2, 5)], {}).map((x) => x.key)).toEqual(["i1", "t1"]);
  });
  it("opens the oldest, then the next while the last one is on screen, and wraps", () => {
    const list = waitTargets(topic([th(1), th(2)]), [it2(1, 1, 1), it2(2, 2, 2)], {});
    expect(nextWait(list, null, 9)?.key).toBe("i1");
    expect(nextWait(list, "i1", 1)?.key).toBe("i2");
    expect(nextWait(list, "i2", 2)?.key).toBe("i1");
    expect(nextWait(list, "i1", 2)?.key).toBe("i1");
    expect(nextWait([], null, 1)).toBeNull();
  });
});

describe("the thread a your-turn tag points to", () => {
  const turn = (id: number, last: number, extra: Partial<Thread> = {}): Thread => ({ ...th(id), state: "your-turn", last_activity: last, ...extra });
  it("is the one waiting longest, not the thread last opened", () => {
    expect(turnThread(topic([th(1), turn(2, 50), turn(3, 10)]))).toBe(3);
    expect(defaultThread(topic([th(1), turn(2, 50)]), 1)).toBe(1);
  });
  it("is none when no thread waits, and an archived thread never raises the tag", () => {
    expect(turnThread(topic([th(1)]))).toBeNull();
    const t = topic([turn(1, 5, { archived: true })]);
    expect(turnThread(t)).toBeNull();
    expect(topicState(t, []).turn).toBe(false);
    expect(topicState(topic([turn(1, 5)]), []).turn).toBe(true);
  });
});

describe("a La Poste card waiting in a topic", () => {
  const card: Item = { id: 7, kind: "later", text: "La Poste", short: "backup is fine", topic_id: 1, thread_id: 1, blocking: true, created: 5, lane: "soon" };
  it("marks the topic and its thread as needing the person until the card closes", () => {
    const t = topic([th(1)]);
    expect(markOf(topicState(t, [card]))).toBe("needs");
    expect(deriveStates([t], [card], {}, {}, {})[0].threads[0].state).toBe("needs-you");
    const done = { ...card, closed: { line: "dismissed", fail: false, blocking: true, log: [] } } as Item;
    expect(markOf(topicState(t, [done]))).toBe("none");
  });
});

describe("work running in the background", () => {
  const state = (workers: Record<number, WorkerState>, turn: Record<number, boolean>, bg: Record<number, number>, items: Item[] = []) => {
    const t = deriveStates([topic([th(1)])], items, workers, turn, bg)[0];
    return { t, s: topicState(t, items) };
  };
  it("a warm worker with 2 agents running is in the background, not working", () => {
    const { t, s } = state({ 1: "warm" }, {}, { 1: 2 });
    expect(t.threads[0].bg).toBe(2);
    expect(s.background).toBe(2);
    expect(markOf(s)).toBe("none");
    expect(markLabel(markOf(s), s.background)).toBe("in background");
    expect(groupOf(t, [])).toBe("working");
  });
  it("your turn and background show together", () => {
    const { t, s } = state({ 1: "warm" }, { 1: true }, { 1: 2 });
    expect(markOf(s)).toBe("turn");
    expect(markLabel(markOf(s), s.background)).toBe("your turn, 2 in background");
    expect(groupOf(t, [])).toBe("turn");
  });
  it("a working thread does not count its agents as background", () => {
    const { s } = state({ 1: "working" }, {}, { 1: 2 });
    expect(s.background).toBe(0);
    expect(markOf(s)).toBe("working");
  });
  it("needs you stays needs you", () => {
    const { t, s } = state({ 1: "warm" }, {}, { 1: 2 }, [blocking]);
    expect(markOf(s)).toBe("needs");
    expect(groupOf(t, [blocking])).toBe("needs");
  });
  it("a thread changes when only its background count changes", () => {
    const t = deriveStates([topic([th(1)])], [], {}, {}, { 1: 1 });
    expect(deriveStates(t, [], {}, {}, { 1: 1 })).toBe(t);
    expect(deriveStates(t, [], {}, {}, { 1: 0 })).not.toBe(t);
  });
});
