import type { Item } from "../api/types";

export interface Choice {
  label: string;
  ans?: string;
  free?: boolean;
}

export interface Answer {
  sel?: number;
  cur?: number;
  free?: string;
  kb?: boolean;
}

export interface FormState {
  idx: number;
  answers: Record<number, Answer>;
}

export const initialForm = (): FormState => ({ idx: 0, answers: {} });

export function choicesOf(item: Item): Choice[] {
  if (item.kind === "question") {
    const base: Choice[] = (item.choices ?? []).map((c) => ({ label: c, ans: c }));
    return base.concat([{ label: "Other", free: true }]);
  }
  if (item.kind === "permission") {
    return [
      { label: "Allow", ans: "Allowed once" },
      { label: "Allow always", ans: "Allowed always" },
      { label: "Deny", ans: "Denied" },
    ];
  }
  if (item.kind === "script") return [];
  return [
    { label: "Yes", ans: "Yes" },
    { label: "No", ans: "No" },
    { label: "Comment", free: true },
  ];
}

export function isAnswered(item: Item, form: FormState): boolean {
  if (item.kind === "script") return false;
  const a = form.answers[item.id];
  if (!a || a.sel === undefined) return false;
  const c = choicesOf(item)[a.sel];
  return !!c && (!c.free || !!(a.free ?? "").trim());
}

export function answerText(item: Item, form: FormState): string {
  const a = form.answers[item.id];
  const c = choicesOf(item)[a?.sel ?? -1];
  if (!c) return "";
  return c.free ? (a.free ?? "").trim() : (c.ans ?? c.label);
}

export function go(form: FormState, count: number, delta: number): FormState {
  return { ...form, idx: Math.max(0, Math.min(count, form.idx + delta)) };
}

export function goTo(form: FormState, count: number, idx: number): FormState {
  return { ...form, idx: Math.max(0, Math.min(count, idx)) };
}

export function select(form: FormState, items: Item[], i: number): FormState {
  const item = items[form.idx];
  if (!item || item.kind === "script") return form;
  const prev = form.answers[item.id] ?? {};
  return { ...form, answers: { ...form.answers, [item.id]: { ...prev, sel: i, cur: i } } };
}

export function setFree(form: FormState, itemId: number, text: string): FormState {
  const prev = form.answers[itemId] ?? {};
  return { ...form, answers: { ...form.answers, [itemId]: { ...prev, free: text } } };
}

export function moveCursor(form: FormState, items: Item[], dir: 1 | -1): FormState {
  const item = items[form.idx];
  if (!item || item.kind === "script") return form;
  const len = choicesOf(item).length;
  if (!len) return form;
  const a = form.answers[item.id] ?? {};
  const cur = a.cur ?? a.sel ?? 0;
  const next = (cur + (dir === 1 ? 1 : len - 1)) % len;
  return { ...form, answers: { ...form.answers, [item.id]: { ...a, cur: next, kb: true } } };
}

export function cursorOf(form: FormState, item: Item): number {
  const a = form.answers[item.id];
  return a?.cur ?? a?.sel ?? 0;
}

export interface ReadyAnswer {
  item: Item;
  text: string;
  choice: Choice;
}

export function readyAnswers(items: Item[], form: FormState): ReadyAnswer[] {
  return items
    .filter((i) => isAnswered(i, form))
    .map((item) => ({ item, text: answerText(item, form), choice: choicesOf(item)[form.answers[item.id]!.sel!] }));
}

export function afterSend(form: FormState, sent: number[]): FormState {
  const answers = { ...form.answers };
  for (const id of sent) delete answers[id];
  return { idx: 0, answers };
}

export function clampIdx(form: FormState, count: number): FormState {
  return form.idx > count ? { ...form, idx: count } : form;
}

export type AnswerPayload = { allow?: boolean; choice?: string; text?: string };

export function payloadFor(item: Item, ready: ReadyAnswer): AnswerPayload {
  if (item.kind === "permission") return { allow: ready.choice.label !== "Deny", choice: ready.text };
  if (ready.choice.free) return { text: ready.text };
  return { choice: ready.text };
}
