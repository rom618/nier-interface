import type { TaskLine } from "./types";
import { request } from "./client";

export const backgroundRunning = (thread: number) =>
  request<void>("POST", `/api/threads/${thread}/background`);

export const getTasks = (thread: number) =>
  request<TaskLine[]>("GET", `/api/threads/${thread}/tasks`);
