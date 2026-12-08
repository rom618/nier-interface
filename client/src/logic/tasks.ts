import type { TaskLine } from "../api/types";

export const PROGRESS_STEPS = 5;

const STATE_WORD: Record<TaskLine["state"], string> = { todo: "to do", run: "in progress", done: "done" };

export const hasOpenTask = (lines: TaskLine[]) => lines.some((x) => x.state !== "done");

export const openTasks = (lines: TaskLine[]) => lines.filter((x) => x.state !== "done");

export function progressSteps(line: TaskLine): number {
  if (line.state === "done") return PROGRESS_STEPS;
  return Math.max(0, Math.min(PROGRESS_STEPS, Math.round(line.progress ?? 0)));
}

export function progressTitle(line: TaskLine): string {
  return `${progressSteps(line)}/${PROGRESS_STEPS} \u2014 ${line.note?.trim() || STATE_WORD[line.state]}`;
}
