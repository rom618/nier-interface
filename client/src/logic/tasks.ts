import type { Item, TaskLine } from "../api/types";

export const PROGRESS_STEPS = 5;

const STATE_WORD: Record<TaskLine["state"], string> = { todo: "to do", run: "in progress", done: "done" };

export const doneTasks = (lines: TaskLine[]) => lines.filter((x) => x.state === "done");

export interface TopicTasks {
  now: Item[];
  more: number;
  total: number;
}

export function topicTasks(items: Item[], topic: number | null, thread: number | null): TopicTasks {
  const open = items.filter((i) => i.owner === "agent" && !i.closed && i.topic_id === topic).sort((a, b) => a.id - b.id);
  const now = open.filter((i) => i.thread_id === thread && (i.wait ? i.wait.due : !!i.task_state));
  return { now, more: open.length - now.length, total: open.length };
}

export const taskLine = (item: Item): TaskLine => ({
  id: String(item.id),
  text: item.text,
  state: item.task_state === "run" ? "run" : "todo",
  progress: item.progress,
  note: item.task_note,
});

export function progressSteps(line: TaskLine): number {
  if (line.state === "done") return PROGRESS_STEPS;
  return Math.max(0, Math.min(PROGRESS_STEPS, Math.round(line.progress ?? 0)));
}

export function progressTitle(line: TaskLine): string {
  return `${progressSteps(line)}/${PROGRESS_STEPS} \u2014 ${line.note?.trim() || STATE_WORD[line.state]}`;
}
