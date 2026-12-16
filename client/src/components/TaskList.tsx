import { useState } from "react";
import type { TaskLine } from "../api/types";
import { sendComposer } from "../store/actions";
import { loadLocal, saveLocal } from "../store/store";
import { agentTodos } from "../logic/closed";
import { PROGRESS_STEPS, openTasks, progressSteps, progressTitle } from "../logic/tasks";
import { useCaps } from "../store/selectors";
import { useStore } from "../store/store";
import { ItemRow } from "./ItemRow";

export const DO_KEPT_PROMPT =
  "Do the to-dos you kept for yourself in this topic (the open items marked your own to-do; list them with topic_items). For each, first check its real state now (the code, the branch, Ciel, running jobs), not from memory: one already done or no longer relevant is closed at once with item-done and the reason. Make each remaining one a task and work through them one at a time, most important first, under the usual rules (plan first for a big change, commit, push, deploy and verify live). Close each item with item-done as soon as it is done and verified. Skip one that is blocked on me or on something outside, and ask me only what only I can decide, as a question item. Then reply with one short line per item, grouped as: Done, Closed as obsolete, Left (why).";
import { Ind, useNow } from "./Primitives";

const OPEN_KEY = "nier-tasks-open";

export const REVIEW_PROMPT =
  "Review your task list. For each task, check its real state now (the code, the branch, running jobs, open items), not from memory, and update it: completed only when done and verified, in_progress when you are working on it, pending when not started; its description says where it stands and what it waits for. A task that no longer applies is completed with a description saying why; drop nothing silently. Then act, do not just report: every task you can move forward yourself (nothing blocks it on me or on something outside) is started or resumed now, in this turn, under the usual rules (plan first for a big change, commit, push, deploy and verify live). Saying what is left to do is not a result. Only a task blocked on me or on an outside event may wait. Reply with one short line per task, grouped as: Done (closed now), Started or resumed now (what you did), Still running (which agent or job), Stuck (on what exactly), Needs me (exactly what I must do or decide; make each one an item too). A task left untouched without a reason under Stuck or Needs me is a mistake.";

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

function TaskRow({ line, active = false }: { line: TaskLine; active?: boolean }) {
  const mark =
    line.state === "run" ? (
      active ? (
        <Ind mark="working" />
      ) : (
        <span className="ind tkidle" title="In progress, nothing is running on it right now">
          {String.fromCharCode(0x25d0)}
        </span>
      )
    ) : line.state === "done" ? (
      <Ind mark="ok" />
    ) : (
      <span className="ind">{String.fromCharCode(0x25cb)}</span>
    );
  return (
    <li className={`tkr ${line.state}`} data-state={line.state} data-active={line.state === "run" ? String(active) : undefined} title={progressTitle(line)}>
      {mark}
      <span className="tkt">{line.text}</span>
      <ProgressBars line={line} />
    </li>
  );
}

export function TaskSection({ thread, topic }: { thread: number; topic: number }) {
  const caps = useCaps();
  const lines = useStore((s) => (caps.has("tasks") ? s.tasks[thread] : undefined)) ?? [];
  const items = useStore((s) => s.items);
  const now = useNow(30000);
  const kept = agentTodos(items, topic);
  const [open, setOpen] = useState(() => loadLocal(OPEN_KEY) !== "0");
  const active = useStore((s) => s.workers[thread] === "working" || (s.subagents[thread] ?? []).some((a) => a.state === "running"));
  if (!lines.length && !kept.length) return null;
  const todo = openTasks(lines);
  const done = lines.filter((x) => x.state === "done");
  const toggle = () => {
    saveLocal(OPEN_KEY, open ? "0" : "1");
    setOpen(!open);
  };
  return (
    <section className="tks" id="tasks" aria-label="Tasks">
      <div className="tkhr">
        <button className="tkh" id="tasksHead" aria-expanded={open} title="The requests you gave this thread (Alt T)" onClick={toggle}>
          <span className="tkch" aria-hidden="true">{String.fromCharCode(open ? 0x25be : 0x25b8)}</span>
          <span>Tasks</span>
          <span className="tkc">{todo.length}</span>
        </button>
        {lines.length > 0 && (
          <button className="tkrev" data-act="review-tasks" title="Ask the agent to check every task and say what is done, stuck or needs you" onClick={() => sendComposer(REVIEW_PROMPT, false)}>
            Review
          </button>
        )}
      </div>
      {open && todo.length > 0 && (
        <ul className="tkl" id="tasklist" aria-label="Tasks of this thread">
          {todo.map((x) => (
            <TaskRow key={x.id} line={x} active={active} />
          ))}
        </ul>
      )}
      {open && !todo.length && <p className="tkn">No open request in this conversation.</p>}
      {open && kept.length > 0 && (
        <details className="agdone tkkept">
          <summary title="What a session of this topic noted to do itself; it outlives the session and is not on your Later list">Kept by the agent ({kept.length})
            <button
              className="tkrev tkdo"
              data-act="do-kept"
              title="Ask the agent to do the to-dos it kept for itself, closing each one when done"
              onClick={(e) => {
                e.preventDefault();
                e.stopPropagation();
                sendComposer(DO_KEPT_PROMPT, false);
              }}
            >
              Do them
            </button>
          </summary>
          <ul className="rl tkkl" id="agentTodos" aria-label="The agent's own to-dos">
            {kept.map((t) => (
              <ItemRow key={t.id} item={t} now={now} />
            ))}
          </ul>
        </details>
      )}
      {open && done.length > 0 && (
        <details className="agdone tkdone">
          <summary>Done ({done.length})</summary>
          <ul className="tkl">
            {done.map((x) => (
              <TaskRow key={x.id} line={x} />
            ))}
          </ul>
        </details>
      )}
    </section>
  );
}
