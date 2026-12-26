import type { TaskLine } from "../api/types";
import { PROGRESS_STEPS, progressSteps } from "../logic/tasks";
import { Ind } from "./Primitives";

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

export function TaskMark({ line, active }: { line: TaskLine; active: boolean }) {
  if (line.state === "done") return <Ind mark="ok" />;
  if (line.state === "todo") return <span className="ind">{String.fromCharCode(0x25cb)}</span>;
  if (active) return <Ind mark="working" />;
  return (
    <span className="ind tkidle" title="In progress, nothing is running on it right now">
      {String.fromCharCode(0x25d0)}
    </span>
  );
}
