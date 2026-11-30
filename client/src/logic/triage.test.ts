import { describe, expect, it } from "vitest";
import type { Item } from "../api/types";
import { advance, back, pickedCount, startTriage } from "./triage";

const mk = (id: number, topic: number, created: number, blocking = true): Item => ({
  id,
  kind: "check",
  text: "t",
  short: "s",
  topic_id: topic,
  thread_id: topic,
  blocking,
  created,
});
const items = [mk(1, 1, 300), mk(2, 2, 100), mk(3, 3, 200), mk(4, 2, 50, false)];

describe("triage", () => {
  it("lists other topics' blocking items, oldest first", () => {
    const s = startTriage(items, 1)!;
    expect(s.queue).toEqual([2, 3]);
  });
  it("is null when nothing blocks elsewhere", () => {
    expect(startTriage([mk(1, 1, 0)], 1)).toBeNull();
  });
  it("goes to review after the last item and back from it", () => {
    let s = startTriage(items, 1)!;
    s = advance(s);
    expect(s.review).toBe(false);
    s = advance(s);
    expect(s.review).toBe(true);
    s = back(s);
    expect(s).toMatchObject({ review: false, i: 1 });
  });
  it("counts the picked items for Send", () => {
    const s = startTriage(items, 1)!;
    expect(pickedCount(s, { 2: { ans: "Yes", label: "Yes", note: "" } })).toBe(1);
  });
});
