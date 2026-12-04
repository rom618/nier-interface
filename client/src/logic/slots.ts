export const SLOT_COUNT = 20;

export type Slots = (number | null)[];

export function emptySlots(): Slots {
  return Array.from({ length: SLOT_COUNT }, () => null);
}

export function normalize(slots: Slots): Slots {
  const out = slots.slice(0, SLOT_COUNT);
  while (out.length < SLOT_COUNT) out.push(null);
  return out;
}

export function slotOf(slots: Slots, topic: number): number {
  return slots.indexOf(topic);
}

export function firstFree(slots: Slots): number {
  return slots.indexOf(null);
}

export function ensureSlot(slots: Slots, topic: number): Slots {
  if (slotOf(slots, topic) >= 0) return slots;
  const f = firstFree(slots);
  if (f < 0) return slots;
  const next = slots.slice();
  next[f] = topic;
  return next;
}

export function pin(slots: Slots, topic: number): Slots {
  return ensureSlot(slots, topic);
}

export function unpin(slots: Slots, index: number): Slots {
  const next = slots.slice();
  next[index] = null;
  return next;
}

export function moveToFree(slots: Slots, topic: number): Slots {
  const i = slotOf(slots, topic);
  const next = slots.slice();
  if (i >= 0) next[i] = null;
  const f = next.indexOf(null);
  if (f < 0) return slots;
  next[f] = topic;
  return next;
}

export function place(slots: Slots, topic: number, index: number): Slots {
  if (index < 0 || index >= SLOT_COUNT) return slots;
  const next = slots.slice();
  const from = next.indexOf(topic);
  if (from === index) return slots;
  const displaced = next[index];
  next[index] = topic;
  if (from >= 0) next[from] = displaced;
  return next;
}

export function swap(slots: Slots, a: number, b: number): Slots {
  const next = slots.slice();
  [next[a], next[b]] = [next[b], next[a]];
  return next;
}

export function overflowCount(slots: Slots, unslotted: number): number {
  return firstFree(slots) < 0 ? unslotted : 0;
}

export function reopenIndex(slots: Slots, topic: number, index: number): number {
  if (slots.includes(topic)) return slotOf(slots, topic);
  if (index >= 0 && index < SLOT_COUNT && slots[index] === null) return index;
  return firstFree(slots);
}

export function normalizePinned(pinned: boolean[] | undefined): boolean[] {
  const out = (pinned ?? []).slice(0, SLOT_COUNT);
  while (out.length < SLOT_COUNT) out.push(false);
  return out;
}
