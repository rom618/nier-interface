import { describe, expect, it } from "vitest";
import type { Item } from "../api/types";
import { startWalk, waitingIn, walkNext, walkQueue, walkTo } from "./walk";

const mk = (id: number, topic: number, thread: number, created: number, over: Partial<Item> = {}): Item => ({ id, kind: "check", text: "t", short: "s", topic_id: topic, thread_id: thread, blocking: true, created, ...over });

const items = [mk(1, 1, 10, 500), mk(2, 2, 20, 100), mk(3, 3, 30, 200), mk(4, 2, 20, 300), mk(5, 4, 40, 400), mk(6, 5, 50, 50, { blocking: false })];

describe("walk", () => {
  it("lists one entry per conversation of the other topics, oldest first", () => {
    expect(walkQueue(items, 1).map((e) => [e.thread, e.item])).toEqual([
      [20, 2],
      [30, 3],
      [40, 5],
    ]);
  });

  it("leaves out running scripts, La Poste and what was closed", () => {
    const off = [mk(1, 2, 20, 1, { run: { state: "running", lines: [] } }), mk(2, 3, 30, 1, { laposte: { mid: "m" } as Item["laposte"] }), mk(3, 4, 40, 1, { closed: { line: "l", fail: false, blocking: true, log: [] } })];
    expect(walkQueue(off, 1)).toEqual([]);
    expect(startWalk(off, 1, 10)).toBeNull();
  });

  it("has no previous on the first and no next on the last", () => {
    const walk = startWalk(items, 1, 10)!;
    expect(walk).toMatchObject({ i: 0, from: 10 });
    expect(walkNext(walk, items, -1)).toBeNull();
    expect(walkNext(walk, items, 1)).toBe(1);
    expect(walkNext(walkTo(walk, 2), items, 1)).toBeNull();
  });

  it("has neither with a single conversation", () => {
    const walk = startWalk([items[1], items[3]], 1, null)!;
    expect(walk.queue).toHaveLength(1);
    expect(walkNext(walk, items, 1)).toBeNull();
    expect(walkNext(walk, items, -1)).toBeNull();
  });

  it("skips what was answered elsewhere before being reached, and keeps what was visited", () => {
    const walk = startWalk(items, 1, 10)!;
    const rest = items.filter((i) => i.id !== 3);
    expect(walkNext(walk, rest, 1)).toBe(2);
    const answered = rest.filter((i) => i.thread_id !== 20);
    const last = walkTo(walk, 2);
    expect(walkNext(last, answered, -1)).toBe(0);
    expect(last.queue).toHaveLength(3);
  });

  it("says a conversation waits as long as one of its items does", () => {
    const walk = startWalk(items, 1, 10)!;
    expect(waitingIn(items, walk.queue[0])?.id).toBe(2);
    expect(waitingIn(items.filter((i) => i.id !== 2), walk.queue[0])?.id).toBe(4);
    expect(waitingIn(items.filter((i) => i.thread_id !== 20), walk.queue[0])).toBeUndefined();
  });
});
