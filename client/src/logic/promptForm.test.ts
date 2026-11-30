import { describe, expect, it } from "vitest";
import type { Item } from "../api/types";
import {
  afterSend,
  choicesOf,
  go,
  initialForm,
  isAnswered,
  moveCursor,
  payloadFor,
  readyAnswers,
  select,
  setFree,
} from "./promptForm";

const q: Item = {
  id: 1,
  kind: "question",
  text: "When?",
  short: "when",
  topic_id: 1,
  thread_id: 1,
  blocking: true,
  created: 0,
  choices: [{ id: "a", label: "04:30" }, { id: "b", label: "02:00" }],
};
const perm: Item = { ...q, id: 2, kind: "permission", cmd: "ls", choices: undefined };
const script: Item = { ...q, id: 3, kind: "script", name: "x.sh" };
const items = [q, perm, script];

describe("prompt form", () => {
  it("adds Other to questions and Comment to checks", () => {
    expect(choicesOf(q).map((c) => c.label)).toEqual(["04:30", "02:00", "Other"]);
    expect(choicesOf({ ...q, kind: "check", choices: undefined }).map((c) => c.label)).toEqual(["Yes", "No", "Comment"]);
    expect(choicesOf(script)).toEqual([]);
  });
  it("selecting does not send, it only marks the answer", () => {
    const f = select(initialForm(), items, 1);
    expect(isAnswered(q, f)).toBe(true);
    expect(readyAnswers(items, f)).toHaveLength(1);
  });
  it("a free-text choice needs text before it counts", () => {
    let f = select(initialForm(), items, 2);
    expect(isAnswered(q, f)).toBe(false);
    f = setFree(f, 1, "  noon ");
    expect(isAnswered(q, f)).toBe(true);
    expect(readyAnswers(items, f)[0].text).toBe("noon");
    expect(payloadFor(q, readyAnswers(items, f)[0])).toEqual({ note: "noon" });
  });
  it("navigates between questions then Review, clamped", () => {
    let f = initialForm();
    f = go(f, 3, 1);
    f = go(f, 3, 1);
    f = go(f, 3, 1);
    expect(f.idx).toBe(3);
    f = go(f, 3, 1);
    expect(f.idx).toBe(3);
    expect(go(initialForm(), 3, -1).idx).toBe(0);
  });
  it("the cursor wraps around the choices", () => {
    let f = moveCursor(initialForm(), items, -1);
    expect(f.answers[1].cur).toBe(2);
    f = moveCursor(f, items, 1);
    expect(f.answers[1].cur).toBe(0);
  });
  it("permission answers are allow or deny, and a choice answers by id", () => {
    let f = initialForm();
    f = select(f, [perm], 2);
    expect(payloadFor(perm, readyAnswers([perm], f)[0])).toEqual({ choice: "deny" });
    f = select(f, [perm], 1);
    expect(payloadFor(perm, readyAnswers([perm], f)[0])).toEqual({ choice: "allow_always" });
    f = select(f, [perm], 0);
    expect(payloadFor(perm, readyAnswers([perm], f)[0])).toEqual({ choice: "allow" });
    expect(choicesOf(perm).map((c) => c.label)).toEqual(["Allow", "Allow always", "Deny"]);
  });
  it("Other only shows when the item allows it", () => {
    expect(choicesOf({ ...q, allow_other: false }).map((c) => c.label)).toEqual(["04:30", "02:00"]);
  });
  it("afterSend clears sent answers and goes back to the first question", () => {
    let f = select(initialForm(), items, 0);
    f = afterSend(f, [1]);
    expect(f.idx).toBe(0);
    expect(isAnswered(q, f)).toBe(false);
  });
});
