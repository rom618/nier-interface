import { describe, expect, it } from "vitest";
import type { Item } from "../api/types";
import {
  afterSend,
  answerText,
  chatOffered,
  expandForms,
  choicesOf,
  go,
  initialForm,
  isAnswered,
  loneFree,
  moveCursor,
  payloadFor,
  prefaceOf,
  readyAnswers,
  select,
  setFree,
  typeFree,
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
  it("UC-perm-2: a permission offers a comment that rides with Allow and with Deny", () => {
    let f = select(initialForm(), [perm], 0);
    f = setFree(f, perm.id, "  only in src  ");
    expect(payloadFor(perm, readyAnswers([perm], f)[0])).toEqual({ choice: "allow", note: "only in src" });
    f = select(f, [perm], 2);
    expect(payloadFor(perm, readyAnswers([perm], f)[0])).toEqual({ choice: "deny", note: "only in src" });
    expect(isAnswered(perm, f)).toBe(true);
  });
  it("UC-ask-2: Chat about this is offered on single-select questions only", () => {
    const ask: Item = {
      ...q,
      questions: [
        { question: "A?", options: [{ label: "x" }, { label: "y" }] },
        { question: "B?", multiSelect: true, options: [{ label: "x" }, { label: "y" }] },
      ],
    };
    const [one, two] = expandForms([ask]);
    expect(chatOffered(one)).toBe(true);
    expect(chatOffered(two)).toBe(false);
    expect(chatOffered(perm)).toBe(false);
  });
});

describe("a question with no options", () => {
  const bare: Item = { ...q, id: 9, choices: [], allow_other: true };
  const check: Item = { ...bare, id: 10, kind: "check" };

  it("offers one free choice labelled Answer, and Other only next to real choices", () => {
    expect(choicesOf(bare)).toEqual([{ label: "Answer", free: true }]);
    expect(choicesOf(q).map((c) => c.label)).toEqual(["04:30", "02:00", "Other"]);
    expect(choicesOf(check).map((c) => c.label).slice(-1)).toEqual(["Comment"]);
  });

  it("is a lone free choice, selected as soon as text is typed", () => {
    expect(loneFree(bare)).toBe(true);
    expect(loneFree(q)).toBe(false);
    expect(loneFree(perm)).toBe(false);
    expect(isAnswered(bare, initialForm())).toBe(false);
    const typed = typeFree(initialForm(), [bare], bare.id, "yes it works");
    expect(isAnswered(bare, typed)).toBe(true);
    expect(answerText(bare, typed)).toBe("yes it works");
    expect(isAnswered(bare, setFree(initialForm(), bare.id, "  "))).toBe(false);
  });

  it("answers as a note", () => {
    const f = setFree(initialForm(), bare.id, "ok");
    const ready = readyAnswers([bare], f);
    expect(ready).toHaveLength(1);
    expect(payloadFor(bare, ready[0])).toEqual({ note: "ok" });
  });

  it("a form question with no options is the same", () => {
    const form: Item = { ...q, id: 11, questions: [{ question: "Why?", header: "Why", options: [] }] };
    const [part] = expandForms([form]);
    expect(choicesOf(part).map((c) => c.label)).toEqual(["Answer"]);
    expect(isAnswered(part, setFree(initialForm(), part.id, "because"))).toBe(true);
  });
});

describe("the text above a question", () => {
  it("is the preface of a question and of each question of a form", () => {
    const asked: Item = { ...q, preface: "Two proposals.\n\n- first\n- second", questions: [{ question: "A?", header: "A", options: [] }, { question: "B?", header: "B", options: [] }] };
    expect(prefaceOf(q)).toBeNull();
    expect(prefaceOf({ ...q, preface: "  " })).toBeNull();
    expect(expandForms([asked]).map(prefaceOf)).toEqual([asked.preface, asked.preface]);
    expect(prefaceOf({ ...perm, preface: "text" })).toBeNull();
  });
});
