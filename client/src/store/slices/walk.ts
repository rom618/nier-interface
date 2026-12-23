import { findThread } from "../../logic/threads";
import { type WalkState, startWalk, waitingIn, walkNext, walkTo } from "../../logic/walk";
import { currentTopicId } from "../selectors";
import { getState, set } from "../store";
import { openThread, openWaitItem } from "./nav";

export interface WalkSlice {
  walk: WalkState | null;
}

export function walkInitial(): WalkSlice {
  return {
    walk: null,
  };
}

function show(walk: WalkState) {
  const entry = walk.queue[walk.i];
  const items = getState().items;
  const item = items.find((t) => t.id === entry.item && waitingIn([t], entry)) ?? waitingIn(items, entry);
  if (item) openWaitItem(item);
  else void openThread(entry.thread);
}

export function openWalk() {
  const s = getState();
  const walk = startWalk(s.items, currentTopicId(s), s.current);
  if (!walk) return;
  set({ walk });
  show(walk);
}

export function walkStep(dir: 1 | -1) {
  const s = getState();
  if (!s.walk) return;
  const i = walkNext(s.walk, s.items, dir);
  if (i === null) return;
  const walk = walkTo(s.walk, i);
  set({ walk });
  show(walk);
}

export function walkBack() {
  const s = getState();
  const from = s.walk?.from ?? null;
  set({ walk: null });
  if (from !== null && findThread(s.topics, from)) void openThread(from);
}

export function endWalk() {
  set({ walk: null });
}
