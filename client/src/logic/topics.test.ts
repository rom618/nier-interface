import { describe, expect, it } from "vitest";
import type { Item, Topic } from "../api/types";
import { canAddThread, chatMissing, filterNeeds, isChatTopic, isRunTopic, kindTarget, listedTopics, needsArea, newTopicSlot, openCount, scriptLabel, sortTopics, sourceLabel, todoGroups, topicLabel } from "./topics";

const t = (id: number, last: number, started = true): Topic => ({
  id,
  name: `t${id}`,
  kind: "area",
  state: "active",
  folder: "",
  perm_mode: "auto",
  goal: "",
  doc_page: "",
  notes: "",
  open_items: 0,
  needs_you: false,
  started,
  last_activity: last,
  threads: [],
  default_engine: "claude-code",
});
const item = (id: number, topic: number, blocking: boolean, closed = false): Item => ({
  id,
  kind: blocking ? "question" : "later",
  text: "",
  short: "",
  topic_id: topic,
  thread_id: 0,
  blocking,
  created: 0,
  closed: closed ? { line: "", fail: false, blocking, log: [] } : null,
});

describe("topic list", () => {
  const items = [item(1, 2, true), item(2, 2, false), item(3, 3, false), item(4, 1, true, true)];
  it("counts open items per topic", () => {
    expect(openCount(t(2, 0), items)).toBe(2);
    expect(openCount(t(1, 0), items)).toBe(0);
  });
  it("sorts needs you first, then last activity", () => {
    expect(sortTopics([t(1, 900), t(2, 100), t(3, 500)], items).map((x) => x.id)).toEqual([2, 1, 3]);
  });
  it("filters to the topics that need you", () => {
    expect(filterNeeds([t(1, 1), t(2, 1), t(3, 1)], items, true).map((x) => x.id)).toEqual([2]);
    expect(filterNeeds([t(1, 1), t(2, 1)], items, false)).toHaveLength(2);
  });
  it("labels a topic with no session yet", () => {
    expect(topicLabel(t(1, 0, false))).toBe("not started");
    expect(topicLabel(t(1, 0))).toBeNull();
  });
  it("names the page an imported item came from", () => {
    expect(sourceLabel("topics/nier-interface.md")).toBe("nier-interface");
    expect(sourceLabel("TODO.md")).toBe("TODO");
    expect(sourceLabel("notes")).toBe("notes");
  });
  it("labels a script by its name and what, else by its text", () => {
    expect(scriptLabel({ name: "give-back.sh", what: "gives the folders back", text: "Give 32 folders back" })).toEqual({ name: "give-back.sh", what: "gives the folders back" });
    expect(scriptLabel({ name: null, what: null, text: "Give 32 folders back" })).toEqual({ name: "", what: "Give 32 folders back" });
  });
  it("splits the per-topic list into later and checks", () => {
    const g = todoGroups([item(1, 1, false), { ...item(2, 1, false), kind: "check" }, { ...item(3, 1, false), kind: "decision" }]);
    expect(g.map((x) => [x.label, x.items.length])).toEqual([["Later", 2], ["Checks", 1]]);
    expect(todoGroups([])).toEqual([]);
  });
});

describe("isRunTopic", () => {
  it("is true for the internal sort run topics only", () => {
    expect(isRunTopic({ ...t(1, 0), name: "sort-1764000000000" })).toBe(true);
    expect(isRunTopic({ ...t(2, 0), name: "sorting-notes" })).toBe(false);
    expect(isRunTopic({ ...t(3, 0), name: "sort-docs" })).toBe(false);
  });
});

describe("chat topic", () => {
  it("the chat topic is not in the switcher", () => {
    const chat = { ...t(9, 5), kind: "chat" as const, name: "Chat" };
    expect(isChatTopic(chat)).toBe(true);
    expect(isChatTopic(t(1, 1))).toBe(false);
    expect(listedTopics([t(1, 1), chat, t(2, 2)]).map((x) => x.id)).toEqual([1, 2]);
  });

  it("Chat shows as not available only once the topics are loaded without it", () => {
    const chat = { ...t(9, 5), kind: "chat" as const, name: "Chat" };
    expect(chatMissing([t(1, 1)], true)).toBe(true);
    expect(chatMissing([t(1, 1), chat], true)).toBe(false);
    expect(chatMissing([], false)).toBe(false);
  });
});

describe("kind proposal target", () => {
  it("a propose-kind card names the topic whose kind it changes", () => {
    const card = { ...item(5, 2, false), kind: "proposal" as const, name: "radis", body: JSON.stringify({ verb: "propose-kind", data: { kind: "area", topic: "radis" } }) };
    expect(kindTarget(card)).toEqual({ name: "radis", kind: "area" });
    expect(kindTarget({ ...card, body: JSON.stringify({ verb: "propose-topic", data: { name: "radis" } }) })).toBeNull();
    expect(kindTarget({ ...card, name: null })).toBeNull();
    expect(kindTarget({ ...card, kind: "later" })).toBeNull();
  });
});

describe("new topic entry", () => {
  const named = (name: string) => ({ ...(({ id: 1, name, kind: "task", threads: [] }) as unknown as Topic) });
  it("comes first when no topic has exactly the typed name, last otherwise", () => {
    expect(newTopicSlot([named("rabbit")], "rab")).toBe("first");
    expect(newTopicSlot([named("rabbit")], "Rabbit ")).toBe("last");
  });
  it("is last when the field is empty", () => {
    expect(newTopicSlot([named("rabbit")], "  ")).toBe("last");
  });
  it("threads are added to area and task topics, a task becomes an area first", () => {
    expect(canAddThread({ ...named("a"), kind: "area" })).toBe(true);
    expect(canAddThread({ ...named("a"), kind: "task" })).toBe(true);
    expect(canAddThread({ ...named("a"), kind: "general" })).toBe(false);
    expect(needsArea({ ...named("a"), kind: "task" })).toBe(true);
    expect(needsArea({ ...named("a"), kind: "area" })).toBe(false);
  });
});
