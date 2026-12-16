import { type Item } from "../../api/types";
import { type TriageState, advance, back, pickedCount, startTriage } from "../../logic/triage";
import { currentTopicId } from "../selectors";
import { getState, set } from "../store";
import { dismissItem, runScript } from "./items";
import { commitPicks, pickItem } from "./picks";

export interface TriageSlice {
  triage: TriageState | null;
}

export function triageInitial(): TriageSlice {
  return {
    triage: null,
  };
}

export function openTriage() {
  const s = getState();
  const tri = startTriage(s.items, currentTopicId(s));
  if (tri) set({ triage: tri, modal: "triage" });
}

export function triPick(i: number) {
  const s = getState();
  if (!s.triage) return;
  const item = s.items.find((t) => t.id === s.triage!.queue[s.triage!.i]);
  if (!item || item.kind === "script") return;
  pickItem(item, i, "");
  set((st) => ({ triage: st.triage ? advance(st.triage) : null }));
}

export function triSkip() {
  set((s) => ({ triage: s.triage ? advance(s.triage) : null }));
}

export function triBack() {
  set((s) => ({ triage: s.triage ? back(s.triage) : null }));
}

export async function triSend() {
  const s = getState();
  if (!s.triage || !pickedCount(s.triage, s.picks)) return;
  const sends = s.triage.queue
    .map((id) => s.items.find((t) => t.id === id))
    .filter((t): t is Item => !!t && !!s.picks[t.id])
    .map((item) => ({ item, pick: s.picks[item.id] }));
  set({ triage: null, modal: null });
  await commitPicks(sends);
}

export function triDismiss() {
  const s = getState();
  if (!s.triage) return;
  const id = s.triage.queue[s.triage.i];
  const item = s.items.find((t) => t.id === id);
  if (item) dismissItem(item.id);
  set((st) => ({ triage: st.triage ? advance(st.triage) : null }));
}

export async function triRun() {
  const s = getState();
  if (!s.triage) return;
  const item = s.items.find((t) => t.id === s.triage!.queue[s.triage!.i]);
  if (item) void runScript(item);
  set((st) => ({ triage: st.triage ? advance(st.triage) : null }));
}
