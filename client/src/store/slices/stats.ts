import { type StatsView } from "../../api/types";
import * as api from "../../api/client";
import { set } from "../store";

export interface StatsSlice {
  stats: StatsView | null;
  sortTab: "proposals" | "applied";
}

export function statsInitial(): StatsSlice {
  return {
    stats: null,
    sortTab: "proposals",
  };
}

export function refreshStats() {
  api.getStats().then((stats) => set({ stats })).catch(() => undefined);
}

export function showStats(on: boolean) {
  set({ view: on ? "stats" : "chat" });
  if (on) refreshStats();
}

export function showSort() {
  set({ view: "sort", modal: null, sortTab: "proposals" });
}

export function showApplied() {
  set({ view: "sort", modal: null, sortTab: "applied" });
}
