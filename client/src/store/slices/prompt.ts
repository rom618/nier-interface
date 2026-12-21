import { type Item } from "../../api/types";
import {
  type FormState,
  CHAT_TEXT,
  afterSend,
  choicesOf,
  clampIdx,
  clearAnswer,
  cursorOf,
  expandForms,
  firstGap,
  formSends,
  go,
  goTo,
  isAnswered,
  moveCursor,
  moveReview,
  payloadFor,
  readyAnswers,
  refuseIndex,
  select,
  sendsAlone,
  setCursor,
  wantsFree,
  typeFree,
  typeOther,
} from "../../logic/promptForm";
import { blockersOf } from "../selectors";
import { getState } from "../store";
import { formOf, setForm } from "./nav";
import { commitAnswer, dismissItem, setSending } from "./items";

export interface PromptSlice {
  forms: Record<number, FormState>;
}

export function promptInitial(): PromptSlice {
  return {
    forms: {},
  };
}

function promptCtx() {
  const s = getState();
  const th = s.current;
  if (th === null) return null;
  const list = blockersOf(s, th);
  const form = formOf(th);
  return { th, list, form, item: list[form.idx] as Item | undefined };
}

const NEED_TEXT = "Type your answer first, or pick an option";

function advanceForm(th: number, list: Item[], next: FormState) {
  const item = list[next.idx];
  if (item && !isAnswered(item, next) && wantsFree(item, next)) {
    setForm(th, next, NEED_TEXT);
    return;
  }
  if (item?.form && sendsAlone(item)) {
    setForm(th, next);
    void sendForm(th, item.form.parent);
    return;
  }
  if (isLone(list) && item && isAnswered(item, next)) {
    setForm(th, next);
    void sendAnswers();
    return;
  }
  if (isLone(list)) {
    setForm(th, next);
    return;
  }
  setForm(th, go(next, list.length, 1));
}

const isLone = (list: Item[]): boolean => list.length === 1 && !list[0].form?.multi;

export function promptGo(delta: number) {
  const c = promptCtx();
  if (c && !isLone(c.list)) setForm(c.th, go(c.form, c.list.length, delta));
}

export function promptCommentEnter() {
  const c = promptCtx();
  if (!c) return;
  if (!isLone(c.list)) {
    promptGo(1);
    return;
  }
  if (c.item && isAnswered(c.item, c.form)) void sendAnswers();
  else setForm(c.th, c.form, "Pick an option first");
}

export function promptTab(idx: number) {
  const c = promptCtx();
  if (c) setForm(c.th, goTo(c.form, c.list.length, idx));
}

export function promptSelect(i: number) {
  const c = promptCtx();
  if (!c?.item || i >= choicesOf(c.item).length) return;
  if (choicesOf(c.item)[i].next) {
    advanceForm(c.th, c.list, c.form);
    return;
  }
  setForm(c.th, select(c.form, c.list, i));
}

export function promptConfirm() {
  const c = promptCtx();
  if (!c?.item || c.item.kind === "script") return;
  const { th, list, form, item } = c;
  const cs = choicesOf(item);
  const i = cursorOf(form, item);
  if (i >= cs.length) {
    void promptChat(item);
    return;
  }
  const text = !!(form.answers[item.id]?.free ?? "").trim();
  if (item.form?.multi) {
    if (cs[i].next) advanceForm(th, list, form);
    else setForm(th, select(form, list, i));
    return;
  }
  const next = select(form, list, i);
  if (cs[i].free && !text) setForm(th, next);
  else advanceForm(th, list, next);
}

export function promptPick(i: number) {
  const c = promptCtx();
  if (!c?.item || c.item.kind === "script") return;
  const { th, list, form, item } = c;
  if (choicesOf(item)[i]?.next) {
    advanceForm(th, list, form);
    return;
  }
  const next = select(form, list, i);
  if (choicesOf(item)[i]?.free || item.form?.multi) setForm(th, next);
  else advanceForm(th, list, next);
}

export function promptCursor(dir: 1 | -1) {
  const c = promptCtx();
  if (c) setForm(c.th, moveCursor(c.form, c.list, dir));
}

export function promptFree(itemId: number, text: string) {
  const c = promptCtx();
  if (c) setForm(c.th, typeFree(c.form, c.list, itemId, text));
}

export function promptTypeOther(ch: string) {
  const c = promptCtx();
  if (c) setForm(c.th, typeOther(c.form, c.list, ch));
}

export function promptFreeConfirm() {
  const c = promptCtx();
  if (!c?.item) return;
  if (!(c.form.answers[c.item.id]?.free ?? "").trim()) {
    setForm(c.th, c.form, NEED_TEXT);
    return;
  }
  advanceForm(c.th, c.list, c.form);
}

export function promptLeaveField(up: boolean, down = false) {
  const c = promptCtx();
  document.getElementById("prompt")?.focus();
  if (!c?.item || !(up || down)) return;
  const other = choicesOf(c.item).findIndex((x) => x.free);
  if (up && other > 0) setForm(c.th, setCursor(c.form, c.item, other - 1));
  if (down && other >= 0) setForm(c.th, moveCursor(c.form, c.list, 1));
}

export function promptReviewMove(dir: 1 | -1) {
  const c = promptCtx();
  if (c) setForm(c.th, moveReview(c.form, c.list.length, dir));
}

export function promptSubmit() {
  const c = promptCtx();
  if (!c) return;
  const { th, list, form } = c;
  if (form.idx >= list.length && form.rcur !== undefined) {
    setForm(th, goTo(form, list.length, form.rcur));
    return;
  }
  const gap = firstGap(list, form);
  if (gap === null) {
    void sendAnswers();
    return;
  }
  setForm(th, goTo(form, list.length, gap), "Answer this question first");
}

export function promptClamp() {
  const c = promptCtx();
  if (!c) return;
  const f = clampIdx(c.form, isLone(c.list) ? 0 : c.list.length);
  if (f !== c.form) setForm(c.th, f);
}

export async function sendAnswers() {
  const s = getState();
  const th = s.current;
  if (th === null) return;
  const list = blockersOf(s, th);
  const form = formOf(th);
  const ready = readyAnswers(list, form);
  const forms = formSends(list, form);
  if (!ready.length && !forms.length) return;
  setForm(th, afterSend(form, [...ready.map((r) => r.item.id), ...forms.flatMap((f) => f.ids)]));
  const ids = [...forms.map((f) => f.parent), ...ready.map((r) => r.item.id)];
  setSending(ids, true);
  try {
    for (const f of forms) await commitForm(f);
    for (const r of ready) {
      await commitAnswer(r.item, { ans: r.choice.ans ?? "", label: r.choice.label, note: r.choice.free ? r.text : r.comment }, payloadFor(r.item, r));
    }
  } finally {
    setSending(ids, false);
  }
}

async function sendForm(th: number, parentId: number) {
  const f = formSends(blockersOf(getState(), th), formOf(th)).find((x) => x.parent === parentId);
  if (!f) return;
  setForm(th, afterSend(formOf(th), f.ids));
  await commitForm(f);
}

async function commitForm(f: ReturnType<typeof formSends>[number]) {
  const parent = getState().items.find((i) => i.id === f.parent);
  if (!parent) return;
  await commitAnswer(parent, { ans: "", label: Object.values(f.answers).join(" / "), note: "" }, { answers: f.answers });
}

export async function promptChat(item: Item) {
  const f = item.form;
  if (!f) return;
  const parent = getState().items.find((i) => i.id === f.parent);
  if (!parent) return;
  const th = getState().current;
  if (th !== null) {
    const form = formOf(th);
    const ids = expandForms([parent]).map((p) => p.id);
    setForm(th, afterSend(form, ids));
  }
  await commitAnswer(parent, { ans: "", label: "Chat about this", note: "" }, { note: CHAT_TEXT });
  setTimeout(() => document.getElementById("msgbox")?.focus(), 0);
}

export function denyPrompt(refuse = false) {
  const s = getState();
  const th = s.current;
  if (th === null) return;
  const list = blockersOf(s, th);
  const form = formOf(th);
  const item = list[form.idx];
  if (!item) {
    const parents = [...new Set(list.flatMap((i) => (i.form ? [i.form.parent] : [])))];
    for (const p of parents) void declineForm(th, p);
    return;
  }
  if (item.form) {
    void declineForm(th, item.form.parent);
    return;
  }
  if (item.kind === "script") return;
  if (item.kind === "permission") {
    const i = refuseIndex(item);
    if (i < 0) return;
    const next = select(form, list, i);
    const r = readyAnswers([item], next)[0];
    if (!refuse || !r) {
      setForm(th, next);
      return;
    }
    setForm(th, afterSend(next, [item.id]));
    void commitAnswer(r.item, { ans: r.choice.ans ?? "", label: r.choice.label, note: r.comment }, payloadFor(r.item, r));
    return;
  }
  setForm(th, clearAnswer(form, item.id));
  if (refuse) dismissItem(item.id);
}

async function declineForm(th: number, parentId: number) {
  const parent = getState().items.find((i) => i.id === parentId);
  if (!parent) return;
  setForm(th, afterSend(formOf(th), expandForms([parent]).map((p) => p.id)));
  await commitAnswer(parent, { ans: "", label: "Declined", note: "" }, { answers: {} });
  setTimeout(() => (document.getElementById("prompt") ?? document.getElementById("msgbox"))?.focus(), 0);
}
