import { describe, expect, it } from "vitest";
import type { ClosedItem, Item } from "../api/types";
import { agentTodos, closedMatches, closerLabel, forPerson } from "./closed";

const closed = (o: Partial<ClosedItem>): ClosedItem => ({
  id: 1,
  can_run_again: false,
  sudo: false,
  kind: "proposal",
  short: "set radis kind",
  text: "Set the kind of radis to area",
  topic_id: 3,
  state: "closed",
  line: "applied: set the kind of radis to area",
  fail: false,
  by: "person",
  owner: "person",
  at: 1,
  ...o,
});
const item = (o: Partial<Item>): Item => ({ id: 1, kind: "later", text: "x", short: "x", topic_id: 1, thread_id: 1, blocking: false, created: 1, ...o });

describe("closed history", () => {
  it("names who closed an item", () => {
    expect([closerLabel("person"), closerLabel("agent"), closerLabel("nier"), closerLabel(null)]).toEqual(["you", "the agent", "Nier", "unknown"]);
  });

  it("matches every word of the search in the item, its result, the closer or the topic", () => {
    const c = closed({});
    expect(closedMatches(c, "")).toBe(true);
    expect(closedMatches(c, "RADIS area")).toBe(true);
    expect(closedMatches(c, "applied")).toBe(true);
    expect(closedMatches(c, "you")).toBe(true);
    expect(closedMatches(closed({ by: "agent", line: "done by the agent: ok" }), "agent ok")).toBe(true);
    expect(closedMatches(c, "radis fun")).toBe(false);
    expect(closedMatches(c, "infra", "infra-collector")).toBe(true);
  });
});

describe("who an item is for", () => {
  it("keeps an agent's own to-do out of the person's lists and lists it with the topic's tasks", () => {
    const list = [
      item({ id: 1 }),
      item({ id: 2, owner: "agent" }),
      item({ id: 3, owner: "person" }),
      item({ id: 4, owner: "agent", topic_id: 2 }),
      item({ id: 5, owner: "agent", closed: { line: "done", fail: false, blocking: false, log: [] } }),
    ];
    expect(list.filter(forPerson).map((i) => i.id)).toEqual([1, 3]);
    expect(agentTodos(list, 1).map((i) => i.id)).toEqual([2]);
  });
});
