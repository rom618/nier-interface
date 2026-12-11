import { beforeEach, describe, expect, it } from "vitest";
import type { Item, Topic } from "../api/types";
import { choicesOf } from "../logic/promptForm";

const store = await import("./store");
const actions = await import("./actions");
const selectors = await import("./selectors");

const ask: Item = {
  id: 7,
  kind: "question",
  text: "Ask",
  short: "ask",
  topic_id: 46,
  thread_id: 46,
  blocking: true,
  created: 1,
  state: "open",
  choices: [],
  questions: [
    { question: "A?", multiSelect: true, options: [{ label: "x" }, { label: "y" }] },
    { question: "B?", multiSelect: true, options: [{ label: "p" }, { label: "q" }] },
    { question: "C?", options: [{ label: "u" }, { label: "v" }] },
  ],
};
const topic = { id: 46, name: "t", threads: [{ id: 46, topic_id: 46 }] } as unknown as Topic;

const form = () => store.getState().forms[46];
const list = () => selectors.blockersOf(store.getState(), 46);
const cursorTo = (n: number) => {
  for (let i = 0; i < n; i++) actions.promptCursor(1);
};

beforeEach(() => {
  store.set({ topics: [topic], current: 46, items: [ask], forms: {}, sending: {}, toast: null });
});

describe("Enter in a multi-select question", () => {
  it("ends the choices of a multi-select question with a Next row only", () => {
    const [a, , c] = list();
    expect(choicesOf(a).map((x) => x.label)).toEqual(["x", "y", "Other", "Next"]);
    expect(choicesOf(a)[3].next).toBe(true);
    expect(choicesOf(c).map((x) => x.label)).toEqual(["u", "v", "Other"]);
  });

  it("toggles the option under the cursor and stays on the question", () => {
    actions.promptConfirm();
    expect(form().idx).toBe(0);
    expect(form().answers[list()[0].id].multi).toEqual([0]);
    actions.promptConfirm();
    expect(form().idx).toBe(0);
    expect(form().answers[list()[0].id].multi).toEqual([]);
  });

  it("moves on from the Next row, leaving the answers out of it", () => {
    actions.promptConfirm();
    cursorTo(3);
    actions.promptConfirm();
    expect(form().idx).toBe(1);
    expect(form().answers[list()[0].id].multi).toEqual([0]);
  });

  it("goes to the review from the Next row of the last question", () => {
    actions.promptTab(1);
    cursorTo(3);
    actions.promptConfirm();
    expect(form().idx).toBe(2);
  });

  it("a click on Next moves on and never ticks it", () => {
    actions.promptSelect(3);
    expect(form().idx).toBe(1);
    expect(form().answers[list()[0].id]?.multi ?? []).toEqual([]);
  });

  it("keeps Enter on a single-select question choosing and moving on", () => {
    actions.promptTab(2);
    actions.promptConfirm();
    expect(form().idx).toBe(3);
    expect(form().answers[list()[2].id].sel).toBe(0);
  });
});
