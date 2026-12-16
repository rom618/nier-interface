import { type Item, type LaposteStatus, type Topic, type ItemAnswerIn } from "../../api/types";
import { clearPick, setPick } from "../../logic/outbox";
import * as api from "../../api/client";
import { routeAnswer } from "../../logic/route";
import { answer as laposteAnswer } from "../../logic/laposte";
import { currentThread } from "../selectors";
import { getState, set } from "../store";
import { fail, toast } from "./nav";
import { applyItem } from "./items";
import { resultToast } from "./picks";

export interface LaposteSlice {
  pickTarget: PickTarget | null;
  laposte: LaposteStatus | null;
}

export function laposteInitial(): LaposteSlice {
  return {
    pickTarget: null,
    laposte: null,
  };
}

export type PickTarget = { thread: number } | { route: number; text?: string } | { laposte: number };

export function startMove() {
  const cur = currentThread(getState());
  if (!cur) return;
  set({ pickTarget: { thread: cur.thread.id }, modal: "switcher", switcherNeeds: false, assignSlot: null });
}

export function cancelPick() {
  set({ pickTarget: null, modal: null });
}

export function startRoutePick(item: Item, text?: string) {
  set({ pickTarget: { route: item.id, text }, modal: "switcher", switcherNeeds: false, assignSlot: null });
}

export async function sendRoute(item: Item, topicId?: number, text?: string) {
  set((s) => ({ picks: setPick(s.picks, item.id, { ans: "send", label: "Send", note: "", pending: true }), pickTarget: null, modal: s.pickTarget ? null : s.modal }));
  try {
    const done = await api.answerItem(item.id, routeAnswer(topicId, text));
    applyItem(done);
    resultToast(done);
  } catch (e) {
    set((s) => ({ picks: clearPick(s.picks, item.id) }));
    toast(`Not sent: ${fail(e)}`);
  }
}

export function startLapostePick(item: Item) {
  set({ pickTarget: { laposte: item.id }, modal: "switcher", switcherNeeds: false, assignSlot: null });
}

export async function answerLaposte(item: Item, body: ItemAnswerIn): Promise<boolean> {
  try {
    const done = await api.answerItem(item.id, body);
    applyItem(done);
    if (done.result) resultToast(done);
    else toast(body.choice === "later" ? `Back ${body.text ?? "in 1 h"}` : body.choice === "reply" ? "Reply sent" : (done.closed?.line ?? "Done"));
    return true;
  } catch (e) {
    toast(`Not done: ${fail(e)}`);
    return false;
  }
}

export async function dismissLaposte(item: Item) {
  try {
    applyItem(await api.dismissItem(item.id));
    toast("Dismissed");
  } catch (e) {
    toast(`Not done: ${fail(e)}`);
  }
}

export async function chooseMoveTarget(topic: Topic) {
  const pt = getState().pickTarget;
  if (!pt) return;
  if ("laposte" in pt) {
    const item = getState().items.find((i) => i.id === pt.laposte);
    set({ pickTarget: null, modal: null });
    if (item) await answerLaposte(item, laposteAnswer.send(topic.id));
    return;
  }
  if ("route" in pt) {
    const item = getState().items.find((i) => i.id === pt.route);
    if (item) await sendRoute(item, topic.id, pt.text);
    else set({ pickTarget: null, modal: null });
    return;
  }
  try {
    const out = await api.moveThread(pt.thread, topic.id, true);
    set({ move: { thread: pt.thread, topicId: topic.id, topicName: topic.name, out }, pickTarget: null, modal: "move" });
  } catch (e) {
    set({ pickTarget: null, modal: null });
    toast(`Cannot move: ${fail(e)}`);
  }
}
