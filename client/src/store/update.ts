import { isDesktop } from "../api/client";
import { drafts } from "../logic/drafts";
import { CHECK_MS, REEVALUATE_MS, decideUpdate, isBusy } from "../logic/update";
import { currentThread } from "./selectors";
import { getState, set } from "./store";

let lastInput = Date.now();
let dragging = false;
let installedNewer = false;
let relaunching = false;

export async function relaunchNow() {
  if (!isDesktop()) {
    window.location.reload();
    return;
  }
  const { invoke } = await import("@tauri-apps/api/core");
  await invoke("client_relaunch");
}

function evaluate() {
  if (relaunching) return;
  const s = getState();
  const busy = isBusy({ draft: drafts.get(currentThread(s)?.thread.id ?? null), forms: s.forms, modalOpen: s.modal !== null, dragging });
  const action = decideUpdate({ installedNewer, serverApi: s.serverApi, busy, idleMs: Date.now() - lastInput });
  if (action === "relaunch") {
    relaunching = true;
    relaunchNow().catch((e) => {
      relaunching = false;
      set({ updateBanner: true });
      console.warn("relaunch failed", e);
    });
    return;
  }
  const banner = action === "banner";
  if (s.updateBanner !== banner) set({ updateBanner: banner });
}

export async function checkUpdate() {
  if (isDesktop()) {
    const { invoke } = await import("@tauri-apps/api/core");
    installedNewer = await invoke<boolean>("client_update");
  }
  evaluate();
}

export function installUpdates(): () => void {
  const touch = () => {
    lastInput = Date.now();
  };
  const dragOn = () => {
    dragging = true;
  };
  const dragOff = () => {
    dragging = false;
  };
  const inputs = ["keydown", "pointerdown", "wheel"] as const;
  const drags = [["dragenter", dragOn], ["dragover", dragOn], ["dragleave", dragOff], ["drop", dragOff], ["dragend", dragOff]] as const;
  for (const e of inputs) window.addEventListener(e, touch, true);
  for (const [e, f] of drags) window.addEventListener(e, f, true);
  const check = setInterval(() => void checkUpdate().catch((e) => console.warn("update check", e)), CHECK_MS);
  const again = setInterval(evaluate, REEVALUATE_MS);
  return () => {
    for (const e of inputs) window.removeEventListener(e, touch, true);
    for (const [e, f] of drags) window.removeEventListener(e, f, true);
    clearInterval(check);
    clearInterval(again);
  };
}
