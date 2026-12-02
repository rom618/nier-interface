import { hasOpenTask, visibleTasks } from "../logic/tasks";
import { useStore } from "../store/store";
import { Ind } from "./Primitives";

export function TaskList({ thread, running }: { thread: number; running: boolean }) {
  const lines = useStore((s) => s.tasks[thread]);
  const show = useStore((s) => s.showTasks);
  if (!show || !lines || !lines.length) return null;
  if (!running && !hasOpenTask(lines)) return null;
  const { shown, more } = visibleTasks(lines);
  return (
    <ul className="tkl" id="tasklist" aria-label="Agent checklist">
      {shown.map((x) => (
        <li key={x.id} className={`tkr ${x.state}`} data-state={x.state}>
          {x.state === "run" ? <Ind mark="working" /> : x.state === "done" ? <Ind mark="ok" /> : <span className="ind">{"\u25cb"}</span>}
          <span>{x.text}</span>
        </li>
      ))}
      {more > 0 && <li className="tmore">{more} more</li>}
    </ul>
  );
}
