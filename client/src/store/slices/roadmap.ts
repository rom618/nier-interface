import { type Roadmap } from "../../api/types";
import * as api from "../../api/client";
import { currentTopicId } from "../selectors";
import { getState, set } from "../store";
import { fail, openAt, openThread, openTopic } from "./nav";

export type RoadTopic = number | "all" | null;

export interface RoadmapSlice {
  roadmap: Roadmap | null;
  roadError: string | null;
  roadTopic: RoadTopic;
  roadSel: string | null;
}

export function roadmapInitial(): RoadmapSlice {
  return { roadmap: null, roadError: null, roadTopic: null, roadSel: null };
}

const QUIET_MS = 300;

let asked = 0;
let pending: ReturnType<typeof setTimeout> | null = null;

async function fetchRoadmap(wanted: RoadTopic): Promise<Roadmap> {
  const all = await api.getRoadmap();
  if (typeof wanted !== "number" || all.chapters.some((c) => c.topic_id === wanted)) return all;
  const own = await api.getRoadmap(wanted).catch(() => ({ chapters: [] }));
  return { chapters: [...own.chapters, ...all.chapters] };
}

export async function refreshRoadmap() {
  const seq = ++asked;
  try {
    const roadmap = await fetchRoadmap(getState().roadTopic);
    if (seq === asked) set({ roadmap, roadError: null });
  } catch (e) {
    if (seq === asked) set({ roadError: fail(e) });
  }
}

export function scheduleRoadmap() {
  if (pending !== null || getState().view !== "roadmap") return;
  pending = setTimeout(() => {
    pending = null;
    void refreshRoadmap();
  }, QUIET_MS);
}

export function showRoadmap(on: boolean) {
  if (!on) {
    set({ view: "chat" });
    return;
  }
  set({ view: "roadmap", modal: null, agPhone: false, roadTopic: currentTopicId(getState()) ?? "all", roadSel: null });
  void refreshRoadmap();
}

export function chooseChapter(roadTopic: RoadTopic) {
  set({ roadTopic, roadSel: null });
}

export function selectNode(roadSel: string) {
  set({ roadSel });
}

export function openNode(topic: number, thread: number | null, event: number | null) {
  if (thread === null) {
    set({ view: "chat" });
    openTopic(topic);
  } else if (event === null) void openThread(thread);
  else void openAt(thread, event);
}
