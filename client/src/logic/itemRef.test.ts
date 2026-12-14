import { describe, expect, it } from "vitest";
import type { Item } from "../api/types";
import { routeItem } from "./itemRef";
import { splitText } from "./markdown";

const ids = (text: string) => splitText(text, null).flatMap((g) => (g.kind === "item" ? [g.id] : []));
const rebuilt = (text: string) => splitText(text, null).map((g) => ("text" in g ? g.text : "")).join("");

describe("item references in text", () => {
  it("links #N after item, élément, question, check or todo, in either language and any case", () => {
    for (const w of ["item", "Item", "ITEM", "items", "l'item", "élément", "Élément", "elements", "question", "Questions", "check", "Check", "todo", "to-do", "To-do", "(item"]) {
      expect(ids(`voir ${w} #125 ici`)).toEqual([125]);
    }
  });

  it("keeps the text around the link", () => {
    const g = splitText("J'ai ouvert l'item #125, il attend.", null);
    expect(g).toEqual([
      { kind: "text", text: "J'ai ouvert l'item " },
      { kind: "item", text: "#125", id: 125 },
      { kind: "text", text: ", il attend." },
    ]);
    expect(rebuilt("items #1, #2 et #3 :")).toBe("items #1, #2 et #3 :");
  });

  it("links every number of a list after the word", () => {
    expect(ids("items #12, #13 et #14")).toEqual([12, 13, 14]);
    expect(ids("questions #1 and #2")).toEqual([1, 2]);
    expect(ids("item #7 or #8, then #9")).toEqual([7, 8]);
  });

  it("does not link a bare number, a merge request or an issue", () => {
    expect(ids("#125")).toEqual([]);
    expect(ids("voir MR !18 et !19")).toEqual([]);
    expect(ids("l'issue #12 de GitLab")).toEqual([]);
    expect(ids("#12 de GitLab")).toEqual([]);
    expect(ids("PR #34 merged")).toEqual([]);
    expect(ids("merge request #5")).toEqual([]);
  });

  it("does not link when the word is only part of another word or a path", () => {
    expect(ids("checklist #5")).toEqual([]);
    expect(ids("subitem #5")).toEqual([]);
    expect(ids("questionnaire #5")).toEqual([]);
    expect(ids("the-item #5")).toEqual([]);
    expect(ids("docs/item #5")).toEqual([]);
    expect(ids("https://example.com/item #5")).toEqual([]);
  });

  it("does not link a number glued to letters or another #", () => {
    expect(ids("item #12abc")).toEqual([]);
    expect(ids("item #12#3")).toEqual([]);
    expect(ids("item # 12")).toEqual([]);
    expect(ids("item 12")).toEqual([]);
  });

  it("leaves the owner/repo#N issue links alone", () => {
    const g = splitText("item owner/repo#12", null);
    expect(g.some((x) => x.kind === "item")).toBe(false);
    expect(g.some((x) => x.kind === "issue")).toBe(true);
  });
});

const item = (o: Partial<Item>): Item => ({ id: 1, kind: "later", text: "x", short: "x", topic_id: 1, thread_id: 1, blocking: false, created: 1, ...o });

describe("where an item reference leads", () => {
  it("blocking items open the thread they wait in", () => {
    expect(routeItem(item({ blocking: true }), 1)).toBe("wait");
    expect(routeItem(item({ blocking: true, topic_id: 2 }), 1)).toBe("wait");
    expect(routeItem(item({ kind: "route" }), 1)).toBe("wait");
  });
  it("a later item of the current topic is in the later list, one of another topic in the rail", () => {
    expect(routeItem(item({}), 1)).toBe("later");
    expect(routeItem(item({ topic_id: 2 }), 1)).toBe("rail");
    expect(routeItem(item({}), null)).toBe("rail");
  });
  it("an item just closed goes to the Closed list", () => {
    expect(routeItem(item({ blocking: true, closed: { line: "done", fail: false, blocking: true, log: [] } }), 1)).toBe("closed");
  });
  it("an item the agent keeps goes to the agent tasks", () => {
    expect(routeItem(item({ owner: "agent" }), 1)).toBe("agent");
  });
});
