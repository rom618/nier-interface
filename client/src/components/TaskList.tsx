import { useState } from "react";
import type { Item, TaskLine } from "../api/types";
import { sendComposer, showRoadmap } from "../store/actions";
import { loadLocal, saveLocal, useStore } from "../store/store";
import { doneTasks, progressTitle, taskLine, topicTasks } from "../logic/tasks";
import { ItemRow } from "./ItemRow";
import { useNow } from "./Primitives";
import { ProgressBars, TaskMark } from "./TaskMarks";

const OPEN_KEY = "nier-tasks-open";

export const REVIEW_PROMPT =
  "Review your task list. For each task, check its real state now (the code, the branch, running jobs, open items), not from memory, and update it: completed only when done and verified, in_progress when you are working on it, pending when not started; its description says where it stands and what it waits for. A task that no longer applies is completed with a description saying why; drop nothing silently. Then act, do not just report: every task you can move forward yourself (nothing blocks it on me or on something outside) is started or resumed now, in this turn, under the usual rules (plan first for a big change, commit, push, deploy and verify live). Saying what is left to do is not a result. Only a task blocked on me or on an outside event may wait. Reply with one short line per task, grouped as: Done (closed now), Started or resumed now (what you did), Still running (which agent or job), Stuck (on what exactly), Needs me (exactly what I must do or decide; make each one an item too). A task left untouched without a reason under Stuck or Needs me is a mistake.";

function DoneRow({ line }: { line: TaskLine }) {
  return (
    <li className="tkr done" data-state="done" title={progressTitle(line)}>
      <TaskMark line={line} active={false} />
      <span className="tkt">{line.text}</span>
      <ProgressBars line={line} />
    </li>
  );
}

function OpenTasks({ list, id, label, active }: { list: Item[]; id?: string; label: string; active: boolean }) {
  const now = useNow(30000);
  return (
    <ul className="rl tkopen" id={id} aria-label={label}>
      {list.map((t) => (
        <ItemRow key={t.id} item={t} now={now} task={{ line: taskLine(t), active }} />
      ))}
    </ul>
  );
}

function OtherTasks({ list }: { list: Item[] }) {
  const named = useStore((s) => list.some((t) => t.id === s.newItemId));
  const [open, setOpen] = useState(false);
  return (
    <details className="agdone tkothers" open={open || named} onToggle={(e) => setOpen(e.currentTarget.open)}>
      <summary>Other conversations ({list.length})</summary>
      <OpenTasks list={list} label="Tasks of the other conversations" active={false} />
    </details>
  );
}

export function TaskSection({ thread, topic }: { thread: number; topic: number }) {
  const lines = useStore((s) => s.tasks[thread]) ?? [];
  const items = useStore((s) => s.items);
  const [open, setOpen] = useState(() => loadLocal(OPEN_KEY) !== "0");
  const active = useStore((s) => s.workers[thread] === "working" || (s.bg[thread] ?? 0) > 0);
  const { here, others, total } = topicTasks(items, topic, thread);
  if (!lines.length && !total) return null;
  const done = doneTasks(lines);
  const toggle = () => {
    saveLocal(OPEN_KEY, open ? "0" : "1");
    setOpen(!open);
  };
  return (
    <section className="tks" id="tasks" aria-label="Tasks">
      <div className="tkhr">
        <button className="tkh" id="tasksHead" aria-expanded={open} title="The open tasks of this topic (Alt T)" onClick={toggle}>
          <span className="tkch" aria-hidden="true">{String.fromCharCode(open ? 0x25be : 0x25b8)}</span>
          <span>Tasks</span>
          <span className="tkc">{total}</span>
        </button>
        <button className="tkrev" data-act="roadmap" title="See the order of the tasks" onClick={() => showRoadmap(true)}>
          Road map
        </button>
        {lines.length > 0 && (
          <button className="tkrev" data-act="review-tasks" title="Ask the agent to check every task and say what is done, stuck or needs you" onClick={() => sendComposer(REVIEW_PROMPT, false)}>
            Review
          </button>
        )}
      </div>
      {open && here.length > 0 && <OpenTasks list={here} id="tasklist" label="Tasks of this conversation" active={active} />}
      {open && !here.length && <p className="tkn">No open request in this conversation.</p>}
      {open && others.length > 0 && <OtherTasks list={others} />}
      {open && done.length > 0 && (
        <details className="agdone tkdone">
          <summary>Done ({done.length})</summary>
          <ul className="tkl">
            {done.map((x) => (
              <DoneRow key={x.id} line={x} />
            ))}
          </ul>
        </details>
      )}
    </section>
  );
}
