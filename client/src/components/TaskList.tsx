import type { TaskLine } from "../api/types";
import { PROGRESS_STEPS, openTasks, progressSteps, progressTitle } from "../logic/tasks";
import { useCaps } from "../store/selectors";
import { setPref } from "../store/actions";
import { useStore } from "../store/store";
import { Chev, Ind } from "./Primitives";

export function ProgressBars({ line }: { line: TaskLine }) {
  const filled = progressSteps(line);
  return (
    <span className="tkp" role="img" aria-label={`${filled} of ${PROGRESS_STEPS}`} data-filled={filled}>
      {Array.from({ length: PROGRESS_STEPS }, (_, i) => (
        <i key={i} className={i < filled ? "on" : undefined} />
      ))}
    </span>
  );
}

function TaskRow({ line }: { line: TaskLine }) {
  return (
    <li className={`tkr ${line.state}`} data-state={line.state} title={progressTitle(line)}>
      {line.state === "run" ? <Ind mark="working" /> : line.state === "done" ? <Ind mark="ok" /> : <span className="ind">{"\u25cb"}</span>}
      <span className="tkt">{line.text}</span>
      <ProgressBars line={line} />
    </li>
  );
}

export function TaskSection({ thread, margin = false }: { thread: number; margin?: boolean }) {
  const lines = useStore((s) => s.tasks[thread]);
  const open = useStore((s) => s.prefs.tasksOpen);
  const caps = useCaps();
  if (!caps.has("tasks") || !lines || !lines.length) return null;
  const todo = openTasks(lines);
  const done = lines.filter((x) => x.state === "done");
  return (
    <section className="tks" id={margin ? undefined : "tasks"} aria-label="Tasks">
      <button type="button" className="tkh" id={margin ? undefined : "tasksHead"} aria-expanded={open} title="The requests you gave this thread (Alt T)" onClick={() => setPref("tasksOpen", !open)}>
        <Chev open={open} />
        <span>Tasks</span>
        <span className="tkc">{todo.length}</span>
      </button>
      {open && (
        <>
          <ul className="tkl" id={margin ? undefined : "tasklist"} aria-label="Tasks of this thread">
            {todo.map((x) => (
              <TaskRow key={x.id} line={x} />
            ))}
          </ul>
          {done.length > 0 && (
            <details className="agdone tkdone">
              <summary>Done ({done.length})</summary>
              <ul className="tkl">
                {done.map((x) => (
                  <TaskRow key={x.id} line={x} />
                ))}
              </ul>
            </details>
          )}
        </>
      )}
    </section>
  );
}
