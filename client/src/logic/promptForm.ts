import type { AskOption, Item, ItemAnswerIn } from "../api/types";
import { rowChoices } from "./outbox";

export interface Choice {
  label: string;
  ans?: string;
  free?: boolean;
  next?: boolean;
  desc?: string;
  preview?: string;
}

export interface Answer {
  sel?: number;
  cur?: number;
  free?: string;
  multi?: number[];
}

export interface FormState {
  idx: number;
  answers: Record<number, Answer>;
  msg?: string;
  rcur?: number;
}

export const initialForm = (): FormState => ({ idx: 0, answers: {} });

export function formId(parent: number, index: number): number {
  return -(parent * 1000 + index + 1);
}

export function expandForms(items: Item[]): Item[] {
  return items.flatMap((item) => {
    const qs = item.kind === "question" ? item.questions : null;
    if (!qs || !qs.length) return [item];
    return qs.map((q, index) => ({
      ...item,
      id: formId(item.id, index),
      text: q.question,
      short: q.header || q.question,
      choices: [],
      allow_other: true,
      form: {
        parent: item.id,
        index,
        count: qs.length,
        question: q.question,
        header: q.header || `Q${index + 1}`,
        multi: !!q.multiSelect,
        options: (q.options || []).map((o: AskOption) => ({ label: o.label, description: o.description, preview: o.preview })),
      },
    }));
  });
}

export function choicesOf(item: Item): Choice[] {
  if (item.kind === "script") return [];
  if (item.form) {
    const opts = item.form.options.map((o): Choice => ({ label: o.label, ans: o.label, desc: o.description, preview: o.preview }));
    const other: Choice = { label: opts.length ? "Other" : "Answer", free: true };
    return item.form.multi && opts.length ? [...opts, other, { label: "Next", next: true }] : [...opts, other];
  }
  const base: Choice[] = rowChoices(item).map((c) => ({ label: c.label, ans: c.ans }));
  if (item.kind === "permission" || item.allow_other === false) return base;
  if (item.kind !== "question") return base.concat([{ label: "Comment", free: true }]);
  return base.concat([{ label: base.length ? "Other" : "Answer", free: true }]);
}

export function loneFree(item: Item): boolean {
  const cs = choicesOf(item);
  return cs.length === 1 && !!cs[0].free && item.kind !== "permission";
}

export function isAnswered(item: Item, form: FormState): boolean {
  if (item.kind === "script") return false;
  const a = form.answers[item.id];
  if (loneFree(item)) return !!(a?.free ?? "").trim();
  if (item.form?.multi) {
    const cs = choicesOf(item);
    const picked = (a?.multi ?? []).filter((i) => cs[i]);
    if (!picked.length) return false;
    return picked.every((i) => !cs[i].free || !!(a?.free ?? "").trim());
  }
  if (!a || a.sel === undefined) return false;
  const c = choicesOf(item)[a.sel];
  return !!c && (!c.free || !!(a.free ?? "").trim());
}

export function answerText(item: Item, form: FormState): string {
  const a = form.answers[item.id];
  if (loneFree(item)) return (a?.free ?? "").trim();
  if (item.form?.multi) {
    const cs = choicesOf(item);
    return (a?.multi ?? [])
      .filter((i) => cs[i])
      .sort((x, y) => x - y)
      .map((i) => (cs[i].free ? (a?.free ?? "").trim() : cs[i].label))
      .filter(Boolean)
      .join(", ");
  }
  const c = choicesOf(item)[a?.sel ?? -1];
  if (!c) return "";
  return c.free ? (a.free ?? "").trim() : c.label;
}

export function go(form: FormState, count: number, delta: number): FormState {
  return { ...form, idx: Math.max(0, Math.min(count, form.idx + delta)), rcur: undefined };
}

export function goTo(form: FormState, count: number, idx: number): FormState {
  return { ...form, idx: Math.max(0, Math.min(count, idx)), rcur: undefined };
}

export function select(form: FormState, items: Item[], i: number): FormState {
  const item = items[form.idx];
  if (!item || item.kind === "script") return form;
  if (choicesOf(item)[i]?.next) return form;
  const prev = form.answers[item.id] ?? {};
  if (item.form?.multi) {
    const cur = prev.multi ?? [];
    const multi = cur.includes(i) ? cur.filter((x) => x !== i) : [...cur, i];
    return { ...form, answers: { ...form.answers, [item.id]: { ...prev, sel: i, cur: i, multi } } };
  }
  return { ...form, answers: { ...form.answers, [item.id]: { ...prev, sel: i, cur: i } } };
}

export function clearAnswer(form: FormState, itemId: number): FormState {
  if (!form.answers[itemId]) return form;
  const answers = { ...form.answers };
  delete answers[itemId];
  return { ...form, answers };
}

export function isPicked(item: Item, form: FormState, i: number): boolean {
  const a = form.answers[item.id];
  return item.form?.multi ? !!a?.multi?.includes(i) : a?.sel === i;
}

export function wantsFree(item: Item, form: FormState): boolean {
  const a = form.answers[item.id];
  const cs = choicesOf(item);
  if (loneFree(item)) return true;
  if (item.form?.multi) return (a?.multi ?? []).some((i) => cs[i]?.free);
  return a?.sel !== undefined && !!cs[a.sel]?.free;
}

export function showsFree(item: Item, form: FormState): boolean {
  return wantsFree(item, form) || !!choicesOf(item)[cursorOf(form, item)]?.free;
}

export function typeOther(form: FormState, items: Item[], ch: string): FormState {
  const item = items[form.idx];
  if (!item || !(item.form || item.kind === "question")) return form;
  const other = choicesOf(item).findIndex((c) => c.free);
  if (other < 0) return form;
  const picked = isPicked(item, form, other) ? form : select(form, items, other);
  return setFree(setCursor(picked, item, other), item.id, (form.answers[item.id]?.free ?? "") + ch);
}

export interface FormSend {
  parent: number;
  ids: number[];
  answers: Record<string, string>;
}

export function formSends(items: Item[], form: FormState): FormSend[] {
  const groups = new Map<number, Item[]>();
  for (const it of items) {
    if (!it.form) continue;
    groups.set(it.form.parent, [...(groups.get(it.form.parent) ?? []), it]);
  }
  const out: FormSend[] = [];
  for (const [parent, parts] of groups) {
    if (parts.length !== parts[0].form!.count || !parts.every((p) => isAnswered(p, form))) continue;
    const answers: Record<string, string> = {};
    for (const p of parts) answers[p.form!.question] = answerText(p, form);
    out.push({ parent, ids: parts.map((p) => p.id), answers });
  }
  return out;
}

export function setFree(form: FormState, itemId: number, text: string): FormState {
  const prev = form.answers[itemId] ?? {};
  return { ...form, answers: { ...form.answers, [itemId]: { ...prev, free: text } } };
}

export function typeFree(form: FormState, items: Item[], itemId: number, text: string): FormState {
  const next = setFree(form, itemId, text);
  const item = items[form.idx];
  if (!item || item.id !== itemId || !text.trim()) return next;
  const other = choicesOf(item).findIndex((c) => c.free);
  return other < 0 || isPicked(item, next, other) ? next : select(next, items, other);
}

export function moveCursor(form: FormState, items: Item[], dir: 1 | -1): FormState {
  const item = items[form.idx];
  if (!item || item.kind === "script") return form;
  const len = choicesOf(item).length + (chatOffered(item) ? 1 : 0);
  if (!len) return form;
  return setCursor(form, item, (cursorOf(form, item) + (dir === 1 ? 1 : len - 1)) % len);
}

export function setCursor(form: FormState, item: Item, cur: number): FormState {
  const a = form.answers[item.id] ?? {};
  return { ...form, answers: { ...form.answers, [item.id]: { ...a, cur } } };
}

export function moveReview(form: FormState, count: number, dir: 1 | -1): FormState {
  if (!count) return form;
  const r = form.rcur === undefined ? (dir === 1 ? 0 : count - 1) : (form.rcur + (dir === 1 ? 1 : count - 1)) % count;
  return { ...form, rcur: r };
}

export function firstGap(items: Item[], form: FormState): number | null {
  const started = new Set(items.filter((i) => i.form && isAnswered(i, form)).map((i) => i.form!.parent));
  const inStarted = items.findIndex((i) => i.form && started.has(i.form.parent) && !isAnswered(i, form));
  if (inStarted >= 0) return inStarted;
  if (readyAnswers(items, form).length || formSends(items, form).length) return null;
  const any = items.findIndex((i) => i.kind !== "script" && !isAnswered(i, form));
  return any >= 0 ? any : null;
}

export const sendsAlone = (item: Item): boolean => !!item.form && item.form.count === 1 && !item.form.multi;

export function cursorOf(form: FormState, item: Item): number {
  const a = form.answers[item.id];
  return a?.cur ?? a?.sel ?? 0;
}

export interface ReadyAnswer {
  item: Item;
  text: string;
  choice: Choice;
  comment: string;
}

export function readyAnswers(items: Item[], form: FormState): ReadyAnswer[] {
  return items
    .filter((i) => !i.form && isAnswered(i, form))
    .map((item) => ({
      item,
      text: answerText(item, form),
      choice: choicesOf(item)[loneFree(item) ? 0 : form.answers[item.id]!.sel!],
      comment: takesComment(item) ? (form.answers[item.id]?.free ?? "").trim() : "",
    }));
}

export function afterSend(form: FormState, sent: number[]): FormState {
  const answers = { ...form.answers };
  for (const id of sent) delete answers[id];
  return { idx: 0, answers };
}

export function clampIdx(form: FormState, count: number): FormState {
  return form.idx > count ? { ...form, idx: count } : form;
}

export function payloadFor(_item: Item, ready: ReadyAnswer): ItemAnswerIn {
  if (ready.choice.free) return { note: ready.text };
  if (ready.comment) return { choice: ready.choice.ans, note: ready.comment };
  return { choice: ready.choice.ans };
}

export const CHAT_TEXT = "The user wants to talk about these questions in the chat first.";

export const refuseIndex = (item: Item): number => choicesOf(item).findIndex((c) => c.ans === "deny" || c.ans === "keep_planning");

export const isPlan = (item: Item): boolean => item.kind === "permission" && item.tool?.name === "ExitPlanMode";

export function prefaceOf(item: Item): string | null {
  return item.kind === "question" && item.preface?.trim() ? item.preface : null;
}

export function planOf(item: Item): string | null {
  if (!isPlan(item)) return null;
  const fromTool = item.tool?.input?.plan;
  const text = item.plan ?? (typeof fromTool === "string" ? fromTool : null);
  return text && text.trim() ? text : null;
}

export const takesComment = (item: Item): boolean => item.kind === "permission";

export const chatOffered = (item: Item): boolean => !!item.form && !item.form.multi;
