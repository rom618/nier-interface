import { describe, expect, it } from "vitest";
import type { Item } from "../api/types";
import { FORM_TYPING_QUIET_MS as Q, holdsOnArrival, released, visibleForms, withoutHeld } from "./formHold";

const form = (id: number, thread = 1, over: Partial<Item> = {}): Item => ({ id, kind: "question", text: "q", short: "q", topic_id: 1, thread_id: thread, blocking: true, created: id, state: "open", ...over }) as Item;

describe("UC-takeover-4: a form that arrives while the person types waits for a quiet moment", () => {
  it("the quiet time is 20 seconds", () => {
    expect(Q).toBe(20000);
  });

  it("a form arriving within 20 s of the last keystroke is held, later or without typing it is not", () => {
    expect(holdsOnArrival(form(1), 1000, 1000 + Q - 1)).toBe(true);
    expect(holdsOnArrival(form(1), 1000, 1000 + Q)).toBe(false);
    expect(holdsOnArrival(form(1), undefined, 5)).toBe(false);
    expect(holdsOnArrival(form(1, 1, { kind: "decision" }), 1000, 1001)).toBe(false);
    expect(holdsOnArrival(form(1, 1, { blocking: false }), 1000, 1001)).toBe(false);
  });

  it("a held form of the typed thread is hidden until the quiet time passes", () => {
    const items = [form(1), form(2), form(3, 2)];
    const held = { 2: 1 };
    expect(visibleForms(items, 1, 1000, held, 1000 + Q - 1).map((i) => i.id)).toEqual([1, 3]);
    expect(visibleForms(items, 1, 1000, held, 1000 + Q).map((i) => i.id)).toEqual([1, 2, 3]);
  });

  it("a form already on screen stays while the person types", () => {
    const items = [form(1), form(2)];
    expect(visibleForms(items, 1, 5000, { 2: 1 }, 5001).map((i) => i.id)).toEqual([1]);
    expect(visibleForms(items, 1, 5000, {}, 5001).map((i) => i.id)).toEqual([1, 2]);
  });

  it("no thread or no typing shows everything", () => {
    const items = [form(1)];
    expect(visibleForms(items, null, 1000, { 1: 1 }, 1001)).toEqual(items);
    expect(visibleForms(items, 1, undefined, { 1: 1 }, 1001)).toEqual(items);
  });

  it("released lists the held forms whose thread went quiet, and withoutHeld drops the rest", () => {
    const held = { 2: 1, 3: 2 };
    expect(released(held, { 1: 1000, 2: 1000 + Q }, 1000 + Q)).toEqual([2]);
    expect(withoutHeld([form(1), form(2), form(3, 2)], held).map((i) => i.id)).toEqual([1]);
  });
});
