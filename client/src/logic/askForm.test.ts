import { describe, expect, it } from "vitest";
import type { Item } from "../api/types";
import { answerText, choicesOf, expandForms, formSends, initialForm, isAnswered, readyAnswers, select, setFree, wantsFree } from "./promptForm";

const ask: Item = {
  id: 7,
  kind: "question",
  text: "2 questions: Color, Fruit",
  short: "",
  topic_id: 1,
  thread_id: 1,
  blocking: true,
  created: 0,
  questions: [
    { question: "Pick a color?", header: "Color", options: [{ label: "Red", description: "warm" }, { label: "Blue", preview: "B" }], multiSelect: false },
    { question: "Fruits?", header: "Fruit", options: [{ label: "Apple" }, { label: "Pear" }, { label: "Plum" }], multiSelect: true },
  ],
};
const plain: Item = { ...ask, id: 8, text: "When?", questions: null, choices: [{ id: "a", label: "now" }] };

describe("AskUserQuestion forms", () => {
  it("expands one tab per question with header, options, descriptions and Other", () => {
    const list = expandForms([ask, plain]);
    expect(list.map((i) => i.form?.header ?? i.text)).toEqual(["Color", "Fruit", "When?"]);
    expect(new Set(list.map((i) => i.id)).size).toBe(3);
    const cs = choicesOf(list[0]);
    expect(cs.map((c) => c.label)).toEqual(["Red", "Blue", "Other"]);
    expect(cs[0].desc).toBe("warm");
    expect(cs[1].preview).toBe("B");
  });

  it("toggles several options on a multiSelect question and joins them in order", () => {
    const list = expandForms([ask]);
    let f = { ...initialForm(), idx: 1 };
    f = select(f, list, 2);
    f = select(f, list, 0);
    expect(isAnswered(list[1], f)).toBe(true);
    expect(answerText(list[1], f)).toBe("Apple, Plum");
    f = select(f, list, 2);
    expect(answerText(list[1], f)).toBe("Apple");
    f = select(f, list, 3);
    expect(wantsFree(list[1], f)).toBe(true);
    expect(isAnswered(list[1], f)).toBe(false);
    f = setFree(f, list[1].id, "Kiwi");
    expect(answerText(list[1], f)).toBe("Apple, Kiwi");
  });

  it("sends one answer map per form, only when every question is answered", () => {
    const list = expandForms([ask, plain]);
    let f = select(initialForm(), list, 1);
    expect(formSends(list, f)).toEqual([]);
    f = select({ ...f, idx: 1 }, list, 1);
    expect(formSends(list, f)).toEqual([{ parent: 7, ids: [list[0].id, list[1].id], answers: { "Pick a color?": "Blue", "Fruits?": "Pear" } }]);
    expect(readyAnswers(list, f)).toEqual([]);
  });
});
