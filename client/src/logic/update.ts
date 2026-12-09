import type { FormState } from "./promptForm";

export const CLIENT_API = 1;
export const IDLE_RELAUNCH_MS = 30000;
export const CHECK_MS = 60000;
export const REEVALUATE_MS = 5000;

export type UpdateAction = "none" | "relaunch" | "banner";

export interface UpdateInput {
  installedNewer: boolean;
  serverApi: number | null;
  busy: boolean;
  idleMs: number;
}

export interface BusyInput {
  draft: string;
  forms: Record<number, FormState>;
  modalOpen: boolean;
  dragging: boolean;
}

export function isBusy(i: BusyInput): boolean {
  const formTouched = Object.values(i.forms).some((f) => Object.keys(f.answers).length > 0 || !!f.msg);
  return i.draft.trim() !== "" || formTouched || i.modalOpen || i.dragging;
}

export function decideUpdate(i: UpdateInput): UpdateAction {
  if (i.installedNewer) return !i.busy || i.idleMs >= IDLE_RELAUNCH_MS ? "relaunch" : "banner";
  if (i.serverApi !== null && i.serverApi !== CLIENT_API) return "banner";
  return "none";
}
