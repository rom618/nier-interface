import { DEFAULT_PREFS, type Prefs, GLASS, TEXT_PX, parsePrefs } from "../../logic/prefs";
import * as api from "../../api/client";
import { getState, loadLocal, saveLocal, set } from "../store";

export interface SettingsSlice {
  theme: ThemeChoice;
  prefs: Prefs;
}

export function settingsInitial(): SettingsSlice {
  return {
    theme: "auto",
    prefs: { ...DEFAULT_PREFS },
  };
}

export type ThemeChoice = "light" | "auto" | "dark";

export function setTheme(t: ThemeChoice) {
  set({ theme: t });
  const root = document.documentElement;
  if (t === "auto") root.removeAttribute("data-theme");
  else root.setAttribute("data-theme", t);
  saveLocal("nier-theme", t);
}

export function loadTheme() {
  setTheme((loadLocal("nier-theme") as ThemeChoice) || "auto");
  const prefs = parsePrefs(loadLocal("nier-prefs"));
  applyPrefs(prefs);
  set({ prefs, detail: prefs.detailOpen });
}

function applyPrefs(p: Prefs) {
  const root = document.documentElement;
  const g = GLASS[p.glass];
  if (g) {
    root.setAttribute("data-glass", p.glass);
    root.style.setProperty("--glass-bg", `${g.bg}%`);
    root.style.setProperty("--glass-surface", `${g.surface}%`);
  } else {
    root.removeAttribute("data-glass");
    root.style.removeProperty("--glass-bg");
    root.style.removeProperty("--glass-surface");
  }
  root.style.fontSize = `${TEXT_PX[p.textSize]}px`;
  root.toggleAttribute("data-wide-chat", p.wideChat);
  if (api.isDesktop()) void import("@tauri-apps/api/core").then((m) => m.invoke("set_window_blur", { blur: p.blur })).catch(() => undefined);
}

export function setPref<K extends keyof Prefs>(key: K, value: Prefs[K]) {
  const prefs = { ...getState().prefs, [key]: value };
  set(key === "detailOpen" ? { prefs, detail: value as boolean } : { prefs });
  applyPrefs(prefs);
  saveLocal("nier-prefs", JSON.stringify(prefs));
}

export function toggleWideChat() {
  setPref("wideChat", !getState().prefs.wideChat);
}
