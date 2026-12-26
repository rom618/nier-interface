import { describe, expect, it } from "vitest";
import type { Item, TaskLine } from "../api/types";
import { doneTasks, progressSteps, progressTitle, taskLine, topicTasks } from "./tasks";

const t = (n: number, state: TaskLine["state"], more: Partial<TaskLine> = {}): TaskLine => ({ id: String(n), text: `task ${n}`, state, ...more });
const item = (o: Partial<Item>): Item => ({ id: 1, kind: "later", text: "x", short: "x", topic_id: 1, thread_id: 1, blocking: false, created: 1, owner: "agent", ...o });

describe("tasks", () => {
  it("UC-tasks-1: the done lines are the ones under Done", () => {
    expect(doneTasks([t(1, "done"), t(2, "run"), t(3, "todo")]).map((x) => x.id)).toEqual(["1"]);
    expect(doneTasks([])).toEqual([]);
  });

  it("UC-roadmap-8: every open agent task of the topic is listed, this conversation's first", () => {
    const items = [
      item({ id: 9, thread_id: 2 }),
      item({ id: 4, thread_id: 1, task_state: "run", progress: 2, task_note: "halfway" }),
      item({ id: 3, thread_id: 1 }),
      item({ id: 5, owner: "person" }),
      item({ id: 6, topic_id: 2 }),
      item({ id: 7, closed: { line: "done", fail: false, blocking: false, log: [] } }),
    ];
    const list = topicTasks(items, 1, 1);
    expect(list.here.map((i) => i.id)).toEqual([3, 4]);
    expect(list.others.map((i) => i.id)).toEqual([9]);
    expect(list.total).toBe(3);
    expect(taskLine(list.here[1])).toMatchObject({ id: "4", state: "run", progress: 2, note: "halfway" });
    expect(taskLine(list.here[0]).state).toBe("todo");
  });

  it("UC-tasks-3: progress fills 0 to 5 bars, a done task fills all five", () => {
    expect(progressSteps(t(1, "todo"))).toBe(0);
    expect(progressSteps(t(1, "run", { progress: 3 }))).toBe(3);
    expect(progressSteps(t(1, "run", { progress: 9 }))).toBe(5);
    expect(progressSteps(t(1, "run", { progress: -1 }))).toBe(0);
    expect(progressSteps(t(1, "done", { progress: 2 }))).toBe(5);
    expect(progressSteps(t(1, "done"))).toBe(5);
  });

  it("UC-tasks-3: the tooltip gives the exact value and where the task stands", () => {
    expect(progressTitle(t(1, "run", { progress: 3, note: "branch feat/x, waiting for review" }))).toBe("3/5 \u2014 branch feat/x, waiting for review");
    expect(progressTitle(t(1, "todo"))).toBe("0/5 \u2014 to do");
    expect(progressTitle(t(1, "run", { note: "  " }))).toBe("0/5 \u2014 in progress");
    expect(progressTitle(t(1, "done"))).toBe("5/5 \u2014 done");
  });
});
