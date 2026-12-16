import { type SideTab, parseSideViews, withSideView } from "../../logic/sideView";
import * as api from "../../api/client";
import { currentCaps } from "../selectors";
import { getState, loadLocal, saveLocal, set } from "../store";
import { fail } from "./nav";

export interface SideSlice {
  side: { thread: number; question: string; answer?: string; error?: string } | null;
  sideViews: Record<number, SideTab>;
}

export function sideInitial(): SideSlice {
  return {
    side: null,
    sideViews: parseSideViews(loadLocal("nier-side-view")),
  };
}

export function showSide(tab: SideTab) {
  const s = getState();
  const mobile = window.matchMedia("(max-width:767px)").matches;
  const sideViews = s.current === null ? s.sideViews : withSideView(s.sideViews, s.current, tab);
  set(mobile ? { sideViews, agPhone: true, agSel: null } : { sideViews, agSel: null });
  saveLocal("nier-side-view", JSON.stringify(sideViews));
}

export function openAgents(key?: string) {
  if (key) {
    set({ agSel: key, agPhone: false });
    return;
  }
  showSide("agents");
}

export function showTasks() {
  if (!currentCaps(getState()).has("tasks")) return;
  showSide("agents");
}

export async function askSide(thread: number, question: string) {
  set({ modal: "side", side: { thread, question } });
  try {
    const out = await api.askSide(thread, question);
    const cur = getState().side;
    if (cur && cur.question === question) set({ side: { ...cur, answer: out.answer } });
  } catch (e) {
    const cur = getState().side;
    if (cur && cur.question === question) set({ side: { ...cur, error: fail(e) } });
  }
}
