import { describe, expect, it } from "vitest";
import type { TaskLine } from "../api/types";
import { hasOpenTask, visibleTasks } from "./tasks";

const t = (n: number, state: TaskLine["state"]): TaskLine => ({ id: String(n), text: `task ${n}`, state });

describe("visibleTasks", () => {
  it("UC-tasks-1: shows every row up to five", () => {
    const lines = [t(1, "done"), t(2, "run"), t(3, "todo")];
    expect(visibleTasks(lines)).toEqual({ shown: lines, more: 0 });
  });

  it("UC-tasks-1: past five rows it hides the oldest finished ones and counts them", () => {
    const lines = [t(1, "done"), t(2, "done"), t(3, "done"), t(4, "run"), t(5, "todo"), t(6, "todo"), t(7, "todo")];
    const out = visibleTasks(lines);
    expect(out.shown.map((x) => x.id)).toEqual(["3", "4", "5", "6", "7"]);
    expect(out.more).toBe(2);
  });

  it("UC-tasks-1: open rows beyond five are cut from the end", () => {
    const lines = [1, 2, 3, 4, 5, 6, 7].map((n) => t(n, "todo"));
    const out = visibleTasks(lines);
    expect(out.shown).toHaveLength(5);
    expect(out.more).toBe(2);
  });

  it("UC-tasks-1: an idle list is shown only while a task is not done", () => {
    expect(hasOpenTask([t(1, "done"), t(2, "run")])).toBe(true);
    expect(hasOpenTask([t(1, "done")])).toBe(false);
    expect(hasOpenTask([])).toBe(false);
  });
});
