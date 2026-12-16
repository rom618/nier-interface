import { describe, expect, it } from "vitest";
import type { Item } from "../api/types";
import { answerText, choicesOf, cursorOf, expandForms, firstGap, formSends, go, initialForm, isAnswered, isPlan, planOf, moveCursor, moveReview, readyAnswers, select, sendsAlone, setFree, showsFree, typeFree, typeOther, wantsFree } from "./promptForm";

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

  it("the cursor starts on option 1 and stops on Chat about this last, on single-select only", () => {
    const list = expandForms([ask]);
    expect(cursorOf(initialForm(), list[0])).toBe(0);
    let f = moveCursor(initialForm(), list, -1);
    expect(cursorOf(f, list[0])).toBe(3);
    f = moveCursor(f, list, 1);
    expect(cursorOf(f, list[0])).toBe(0);
    const g = moveCursor({ ...initialForm(), idx: 1 }, list, -1);
    expect(cursorOf(g, list[1])).toBe(4);
  });

  it("only a form of one single-select question sends without the review", () => {
    const [one] = expandForms([{ ...ask, questions: [ask.questions![0]] }]);
    const [multi] = expandForms([{ ...ask, questions: [ask.questions![1]] }]);
    expect(sendsAlone(one)).toBe(true);
    expect(sendsAlone(multi)).toBe(false);
    expect(expandForms([ask]).some(sendsAlone)).toBe(false);
    expect(sendsAlone(plain)).toBe(false);
  });

  it("the first gap is the unanswered question of a started form, else nothing when something can go", () => {
    const list = expandForms([ask, plain]);
    expect(firstGap(list, initialForm())).toBe(0);
    let f = select(initialForm(), list, 0);
    expect(firstGap(list, f)).toBe(1);
    f = select({ ...initialForm(), idx: 2 }, list, 0);
    expect(firstGap(list, f)).toBe(null);
  });

  it("the review cursor wraps over the rows and resets when leaving the review", () => {
    let f = { ...initialForm(), idx: 3 };
    f = moveReview(f, 3, 1);
    expect(f.rcur).toBe(0);
    f = moveReview(f, 3, -1);
    expect(f.rcur).toBe(2);
    expect(go(f, 3, -1).rcur).toBe(undefined);
  });
});

describe("typing into Other", () => {
  const q = { question: "Which?", header: "Db", options: [{ label: "A" }, { label: "B" }] };
  const list = () => expandForms([{ id: 7, kind: "question", questions: [q] } as never]);

  it("typeOther moves to Other, selects it and starts the text", () => {
    const l = list();
    const f = typeOther(initialForm(), l, "x");
    expect(cursorOf(f, l[0])).toBe(2);
    expect(wantsFree(l[0], f)).toBe(true);
    expect(f.answers[l[0].id]?.free).toBe("x");
    expect(isAnswered(l[0], f)).toBe(true);
  });

  it("cursor on Other shows the field without selecting it", () => {
    const l = list();
    expect(showsFree(l[0], initialForm())).toBe(false);
    const g = moveCursor(moveCursor(initialForm(), l, 1), l, 1);
    expect(showsFree(l[0], g)).toBe(true);
    expect(wantsFree(l[0], g)).toBe(false);
  });

  it("typeFree selects Other once there is text", () => {
    const l = list();
    expect(typeFree(initialForm(), l, l[0].id, "  ").answers[l[0].id]?.sel).toBeUndefined();
    expect(typeFree(initialForm(), l, l[0].id, "hi").answers[l[0].id]?.sel).toBe(2);
  });
});

describe("plan approval items", () => {
  const plan = (extra: object) => ({ id: 1, kind: "permission", text: "x", short: "x", tool: { name: "ExitPlanMode", input: { plan: "# P" } }, ...extra }) as unknown as Item;
  it("reads the plan from the item, then from the tool input", () => {
    expect(isPlan(plan({}))).toBe(true);
    expect(planOf(plan({ plan: "# From server" }))).toBe("# From server");
    expect(planOf(plan({}))).toBe("# P");
    expect(planOf(plan({ plan: " ", tool: { name: "ExitPlanMode", input: {} } }))).toBeNull();
    expect(planOf({ ...plan({}), tool: { name: "Bash", input: { plan: "x" } } } as unknown as Item)).toBeNull();
  });
});
