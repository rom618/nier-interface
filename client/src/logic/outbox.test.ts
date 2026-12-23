import { describe, expect, it } from "vitest";
import type { Item } from "../api/types";
import { answeredThereOnly, chipText, clearPick, closedLine, planSendBlocking, planSendQueued, queued, rowChoices, setPick, sortLater, syncPicks } from "./outbox";

const base: Item = { id: 1, kind: "later", text: "t", short: "did it", topic_id: 1, thread_id: 1, blocking: false, created: 100 };
const items: Item[] = [
  base,
  { ...base, id: 2, kind: "decision", short: "keep fallback", created: 50 },
  { ...base, id: 3, kind: "check", blocking: true, topic_id: 1, short: "run ok" },
  { ...base, id: 4, topic_id: 2 },
];

describe("batching outbox", () => {
  it("holds non-blocking picks per topic until the next message", () => {
    let picks = setPick({}, 1, { ans: "done", label: "Done", note: "" });
    picks = setPick(picks, 4, { ans: "done", label: "Done", note: "" });
    expect(queued(items, picks, 1).map((i) => i.id)).toEqual([1]);
    expect(planSendQueued(items, picks, 2).map((s) => s.item.id)).toEqual([4]);
  });
  it("blocking picks are held apart and sent with Send", () => {
    const picks = setPick({}, 3, { ans: "Yes", label: "Yes", note: "" });
    expect(queued(items, picks, 1)).toEqual([]);
    expect(planSendBlocking(items, picks, 1).map((s) => s.item.id)).toEqual([3]);
  });
  it("undo removes a held pick", () => {
    const picks = clearPick(setPick({}, 1, { ans: "done", label: "Done", note: "" }), 1);
    expect(queued(items, picks, 1)).toEqual([]);
  });
  it("closed items are never queued", () => {
    const closed = [{ ...base, closed: { line: "x", fail: false, blocking: false, log: [] } }];
    expect(queued(closed, { 1: { ans: "done", label: "Done", note: "" } }, 1)).toEqual([]);
  });
  it("chip text carries label, note and the short text", () => {
    expect(chipText(items[1], { ans: "Yes", label: "Yes", note: "only once" })).toBe("Yes (only once): keep fallback");
  });
  it("row choices per kind", () => {
    expect(rowChoices(items[0]).map((c) => c.label)).toEqual(["Done"]);
    expect(rowChoices(items[1]).map((c) => c.label)).toEqual(["Yes", "No"]);
    expect(rowChoices({ ...base, kind: "permission" }).map((c) => c.label)).toEqual(["Allow", "Allow always", "Deny"]);
  });
  it("later items sort after the rest, oldest first", () => {
    expect(sortLater(items.slice(0, 2)).map((i) => i.id)).toEqual([2, 1]);
  });
  it("closed line text", () => {
    expect(closedLine(items[1], { ans: "yes", label: "Yes", note: "n" })).toBe("Yes: keep fallback (n)");
  });
  it("server choices win over the defaults and answer by id", () => {
    const withChoices = { ...items[0], choices: [{ id: "x", label: "Ex" }] };
    expect(rowChoices(withChoices)).toEqual([{ label: "Ex", ans: "x" }]);
  });
  it("picks come from the server's selected items and local blocking picks survive", () => {
    const sel = { ...items[0], state: "selected", selected: { choice: "done", note: null } };
    const local = { 3: { ans: "yes", label: "Yes", note: "" }, 4: { ans: "done", label: "Done", note: "" } };
    const out = syncPicks([sel, items[2]], local);
    expect(out[1]).toMatchObject({ label: "Done" });
    expect(out[3]).toBeDefined();
    expect(out[4]).toBeUndefined();
    expect(syncPicks([items[2]], { 3: local[3] })[3]).toBeDefined();
  });
});

describe("answeredThereOnly", () => {
  it("is a question with no choices for its row, and nothing else", () => {
    expect(answeredThereOnly({ ...base, kind: "question", choices: [] })).toBe(true);
    expect(answeredThereOnly({ ...base, kind: "question", choices: [{ id: "a", label: "A" }] })).toBe(false);
    expect(answeredThereOnly({ ...base, kind: "permission" })).toBe(false);
    expect(answeredThereOnly({ ...base, kind: "decision" })).toBe(false);
  });
});
