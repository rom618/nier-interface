import { type Item } from "../../api/types";
import { type Picks, type Pick, clearPick, planSendBlocking, rowChoices, setPick } from "../../logic/outbox";
import { findThread } from "../../logic/threads";
import * as api from "../../api/client";
import { getState, set } from "../store";
import { fail, openThread, openTopic, toast } from "./nav";
import { applyItem, commitAnswer } from "./items";
import { refresh } from "./stream";

export interface PicksSlice {
  picks: Picks;
}

export function picksInitial(): PicksSlice {
  return {
    picks: {},
  };
}

export function resultToast(item: Item) {
  const r = item.result;
  if (!r || item.closed?.fail) return;
  const name = r.name ?? "";
  const text = item.kind === "route" || item.laposte ? `Sent to ${name}` : r.created ? `Created ${name}` : r.summary;
  const thread = r.thread_id ?? null;
  const topic = r.topic_id ?? null;
  void refresh();
  const open = async () => {
    if (thread !== null) {
      if (!findThread(getState().topics, thread)) await refresh();
      await openThread(thread);
    } else if (topic !== null) {
      if (!getState().topics.some((t) => t.id === topic)) await refresh();
      openTopic(topic);
    }
  };
  toast(text, thread !== null || topic !== null ? { label: "Open", run: () => void open() } : undefined);
}

export async function pickItem(item: Item, choiceIndex: number, note: string) {
  const c = rowChoices(item)[choiceIndex];
  if (!c) return;
  const pick = { ans: c.ans, label: c.label, note, pending: true };
  set((s) => ({ picks: setPick(s.picks, item.id, pick), openItemId: null, noteOpenId: null }));
  if (item.blocking) return;
  try {
    const done = await api.answerItem(item.id, { choice: c.ans, note: note || undefined });
    applyItem(done);
    resultToast(done);
  } catch (e) {
    set((s) => ({ picks: clearPick(s.picks, item.id) }));
    toast(`Answer not saved: ${fail(e)}`);
  }
}

export async function unpick(id: number) {
  const item = getState().items.find((i) => i.id === id);
  set((s) => ({ picks: clearPick(s.picks, id) }));
  if (item && item.state === "selected") {
    try {
      applyItem(await api.undoItem(id));
    } catch (e) {
      toast(`Could not undo: ${fail(e)}`);
    }
  }
}

export async function commitPicks(sends: { item: Item; pick: Pick }[]) {
  for (const { item, pick } of sends) {
    set((s) => ({ picks: clearPick(s.picks, item.id) }));
    await commitAnswer(item, pick);
  }
}

export async function sendTopic(topic: number) {
  const s = getState();
  await commitPicks(planSendBlocking(s.items, s.picks, topic));
}

export async function sendQueued(topic: number) {
  try {
    await api.sendTopicItems(topic);
  } catch (e) {
    toast(`Could not send: ${fail(e)}`);
  }
}
