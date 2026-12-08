import { describe, expect, it } from "vitest";
import type { TaskLine } from "../api/types";
import { hasOpenTask, openTasks, progressSteps, progressTitle } from "./tasks";

const t = (n: number, state: TaskLine["state"], more: Partial<TaskLine> = {}): TaskLine => ({ id: String(n), text: `task ${n}`, state, ...more });

describe("tasks", () => {
  it("UC-tasks-1: open tasks are the ones not done", () => {
    expect(hasOpenTask([t(1, "done"), t(2, "run")])).toBe(true);
    expect(hasOpenTask([t(1, "done")])).toBe(false);
    expect(hasOpenTask([])).toBe(false);
    expect(openTasks([t(1, "done"), t(2, "run"), t(3, "todo")]).map((x) => x.id)).toEqual(["2", "3"]);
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
