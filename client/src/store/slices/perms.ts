import { type PermMode } from "../../api/types";
import { findThread } from "../../logic/threads";
import * as api from "../../api/client";
import { currentThread } from "../selectors";
import { getState, set } from "../store";
import { fail, toast } from "./nav";

export const PERM_MODES: PermMode[] = ["default", "accept edits", "plan", "auto"];

export async function applyMode(thread: number, mode: PermMode) {
  const f = findThread(getState().topics, thread);
  if (!f) return;
  set((s) => ({ topics: s.topics.map((t) => (t.id === f.topic.id ? { ...t, perm_mode: mode } : t)) }));
  try {
    await api.setPermMode(thread, mode);
  } catch {
    return;
  }
}

export function cycleMode() {
  const cur = currentThread(getState());
  if (!cur) return;
  const i = PERM_MODES.indexOf(cur.topic.perm_mode);
  void applyMode(cur.thread.id, PERM_MODES[(i + 1) % PERM_MODES.length]);
}

export function chooseMode(mode: PermMode) {
  const cur = currentThread(getState());
  if (cur) void applyMode(cur.thread.id, mode);
}

export function openPerms() {
  set({ modal: "perms" });
}

export async function removeRule(topic: number, rule: number): Promise<string | null> {
  try {
    const out = await api.removePermRule(topic, rule);
    return out.applies ?? null;
  } catch (e) {
    toast(`Rule not removed: ${fail(e)}`);
    return null;
  }
}
