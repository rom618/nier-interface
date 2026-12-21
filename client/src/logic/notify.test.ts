import { describe, expect, it } from "vitest";
import type { Item, Thread, Topic } from "../api/types";
import { dueNotes, emptyMemo } from "./notify";
import { parsePrefs } from "./prefs";

const th = (id: number, state: Thread["state"] = "idle"): Thread => ({ id, topic_id: id, parent_thread_id: null, title: "t", base: "active", state, last_line: "the reply", depth: 0, archived: false, last_activity: 0, engine: "claude-code" });
const topic = (id: number, threads: Thread[], last = 0): Topic => ({ id, name: `t${id}`, kind: "task", state: "active", folder: "", perm_mode: "auto", goal: "", doc_page: "", notes: "", open_items: 0, needs_you: false, started: true, default_engine: "claude-code", last_activity: last, threads });
const block = (id: number, topic: number, created = 0): Item => ({ id, kind: "question", text: "Which one?", short: "Which one?", topic_id: topic, thread_id: topic, blocking: true, created });
const MIN = 60000;

describe("desktop notifications", () => {
  it("tells once when a topic becomes needs you, and again after it was cleared", () => {
    const memo = emptyMemo();
    const topics = [topic(1, [th(1)])];
    expect(dueNotes(topics, [], {}, 0, 10, null, memo)).toEqual([]);
    expect(dueNotes(topics, [block(5, 1)], {}, 0, 10, null, memo)).toEqual([{ topic: 1, title: "t1 needs you", body: "Which one?" }]);
    expect(dueNotes(topics, [block(5, 1), block(6, 1)], {}, 0, 10, null, memo)).toEqual([]);
    dueNotes(topics, [], {}, 0, 10, null, memo);
    expect(dueNotes(topics, [block(7, 1)], {}, 0, 10, null, memo)).toHaveLength(1);
  });
  it("tells when a La Poste card waits to be sorted in Chat", () => {
    const chat = { ...topic(3, [th(3)]), name: "Chat", kind: "chat" as const };
    const card: Item = { id: 9, kind: "later", text: "La Poste · Paul (laptop)", short: "can you look at R3 stock?", topic_id: 3, thread_id: 3, blocking: true, created: 0, laposte: { mid: "m", short: "LP-R3DQ", stage: "triage", body: "", replies: [], attachments: [], transfer: false } as unknown as Item["laposte"] };
    expect(dueNotes([chat], [card], {}, 0, 10, null, emptyMemo())).toEqual([{ topic: 3, title: "Chat needs you", body: "can you look at R3 stock?" }]);
  });
  it("tells about an unread reply once it waited the chosen minutes, once per reply", () => {
    const memo = emptyMemo();
    const topics = [topic(2, [th(2, "your-turn")], 1000)];
    expect(dueNotes(topics, [], {}, 1000 + 9 * MIN, 10, null, memo)).toEqual([]);
    expect(dueNotes(topics, [], {}, 1000 + 10 * MIN, 10, null, memo)).toEqual([{ topic: 2, title: "t2: reply unread for 10m", body: "the reply" }]);
    expect(dueNotes(topics, [], {}, 1000 + 30 * MIN, 10, null, memo)).toEqual([]);
    const newer = [topic(2, [th(2, "your-turn")], 2000)];
    expect(dueNotes(newer, [], {}, 2000 + 11 * MIN, 10, null, memo)).toHaveLength(1);
  });
  it("never tells about the focused topic, and does not tell later what it saw while focused", () => {
    const memo = emptyMemo();
    const topics = [topic(1, [th(1)]), topic(2, [th(2, "your-turn")], 1)];
    expect(dueNotes(topics, [block(5, 1)], {}, 20 * MIN, 10, 1, memo).map((n) => n.topic)).toEqual([2]);
    expect(dueNotes(topics, [block(5, 1)], {}, 20 * MIN, 10, null, memo)).toEqual([]);
  });
  it("a reply unread still notifies while sub-agents run in the background", () => {
    const bgTurn = topic(2, [{ ...th(2, "your-turn"), bg: 2 }], 1);
    expect(dueNotes([bgTurn], [], {}, 60 * MIN, 10, null, emptyMemo())).toHaveLength(1);
  });
  it("skips working and paused topics", () => {
    const memo = emptyMemo();
    const working = topic(3, [th(3, "your-turn"), { ...th(4), state: "working" }]);
    const paused = { ...topic(4, [th(5)]), state: "paused" as const };
    expect(dueNotes([working, paused], [block(9, 4)], {}, 60 * MIN, 10, null, memo)).toEqual([]);
  });
});

describe("notification settings", () => {
  it("are on with a 10 minute reminder by default and keep only known values", () => {
    expect(parsePrefs(null)).toMatchObject({ notify: true, notifyAfter: 10 });
    expect(parsePrefs('{"notify": false, "notifyAfter": 30}')).toMatchObject({ notify: false, notifyAfter: 30 });
    expect(parsePrefs('{"notifyAfter": 7}').notifyAfter).toBe(10);
  });
});
