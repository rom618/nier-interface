import type { TaskLine } from "./types";
import { request } from "./client";

export const getTasks = (thread: number) =>
  request<TaskLine[]>("GET", `/api/threads/${thread}/tasks`);
