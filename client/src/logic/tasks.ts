import type { TaskLine } from "../api/types";

export const TASK_ROWS = 5;

export function visibleTasks(lines: TaskLine[], max = TASK_ROWS): { shown: TaskLine[]; more: number } {
  if (lines.length <= max) return { shown: lines, more: 0 };
  const open = lines.filter((x) => x.state !== "done").length;
  const keepDone = Math.max(0, max - open);
  let doneSeen = 0;
  const doneTotal = lines.length - open;
  const shown = lines.filter((x) => {
    if (x.state !== "done") return true;
    doneSeen++;
    return doneSeen > doneTotal - keepDone;
  });
  return { shown: shown.slice(0, max), more: lines.length - Math.min(max, shown.length) };
}

export const hasOpenTask = (lines: TaskLine[]) => lines.some((x) => x.state !== "done");
