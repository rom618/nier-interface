import { type SlotsView } from "../../api/types";
import {
  type Slots,
  emptySlots,
  normalizePinned,
  firstFree,
  moveToFree,
  normalize,
  place,
  reopenIndex,
  slotOf,
  swap,
  unpin,
} from "../../logic/slots";
import * as api from "../../api/client";
import { currentTopicId } from "../selectors";
import { rt } from "../runtime";
import { getState, set } from "../store";
import { openTopic, toast } from "./nav";

export interface SlotsSlice {
  slots: Slots;
  pinned: boolean[];
}

export function slotsInitial(): SlotsSlice {
  return {
    slots: emptySlots(),
    pinned: normalizePinned([]),
  };
}

export function applySlots(v: SlotsView) {
  set({ slots: normalize(v.slots), pinned: normalizePinned(v.pinned) });
}

export async function loadSlots() {
  try {
    applySlots(await api.getSlots());
  } catch {
    return;
  }
}

async function putSlots(slots: (number | null)[]) {
  const before = getState().slots;
  set({ slots });
  try {
    applySlots(await api.putSlots(slots));
  } catch {
    set({ slots: before });
    void loadSlots();
  }
}

export function commitSlots(slots: (number | null)[]) {
  void putSlots(slots);
}

export async function pinTopic(id: number) {
  const s = getState();
  if (s.slots.includes(id)) return;
  const i = firstFree(s.slots);
  if (i < 0) return;
  const next = s.slots.slice();
  next[i] = id;
  await putSlots(next);
  try {
    applySlots(await api.pinSlot(i, true));
  } catch {
    return;
  }
}

export const moveTopic = (id: number) => commitSlots(moveToFree(getState().slots, id));

export async function closeSlot(i: number) {
  const s = getState();
  const topic = s.slots[i];
  if (topic == null) return;
  rt.closedSlots.push({ topic, index: i, pinned: !!s.pinned[i] });
  if (rt.closedSlots.length > 20) rt.closedSlots.shift();
  await unpinSlot(i);
}

export function reopenClosedSlot(): boolean {
  const s = getState();
  while (rt.closedSlots.length) {
    const c = rt.closedSlots.pop()!;
    const t = s.topics.find((x) => x.id === c.topic);
    if (!t || t.state === "archived") continue;
    const at = reopenIndex(s.slots, c.topic, c.index);
    if (at < 0) {
      toast("No free slot to reopen it in");
      rt.closedSlots.push(c);
      return true;
    }
    void (async () => {
      if (!s.slots.includes(c.topic)) {
        const next = s.slots.slice();
        next[at] = c.topic;
        await putSlots(next);
        if (c.pinned) {
          try {
            applySlots(await api.pinSlot(at, true));
          } catch {
            return openTopic(c.topic);
          }
        }
      }
      openTopic(c.topic);
    })();
    return true;
  }
  return false;
}

export async function unpinSlot(i: number) {
  try {
    if (getState().pinned[i]) applySlots(await api.pinSlot(i, false));
  } catch {
    return;
  }
  await putSlots(unpin(getState().slots, i));
}

export async function swapSlots(a: number, b: number) {
  const s = getState();
  try {
    if (s.pinned[a]) await api.pinSlot(a, false);
    if (s.pinned[b]) await api.pinSlot(b, false);
  } catch {
    return;
  }
  await putSlots(swap(s.slots, a, b));
}

export async function placeTopic(topic: number, index: number) {
  const s = getState();
  const from = slotOf(s.slots, topic);
  try {
    for (const k of [index, from]) if (k >= 0 && s.pinned[k]) await api.pinSlot(k, false);
  } catch {
    return;
  }
  if (from !== index) await putSlots(place(s.slots, topic, index));
  try {
    applySlots(await api.pinSlot(index, true));
  } catch {
    return;
  }
}

export function placeCurrent(index: number) {
  const topic = currentTopicId(getState());
  if (topic !== null) void placeTopic(topic, index);
}
