import { useRef } from "react";
import type { Item, TaskLine } from "../api/types";
import { ageStr, minutesSince } from "../logic/format";
import { progressTitle } from "../logic/tasks";
import { letterKeys } from "../logic/keys";
import { answeredThereOnly, pickText, rowChoices } from "../logic/outbox";
import { kindTarget, scriptLabel, sourceLabel } from "../logic/topics";
import { dismissItem, openThread, openWaitItem, pickItem, removeRow, runScript, setRail, toggleOpenItem, unpick } from "../store/actions";
import { RunAgain } from "./RunAgain";
import { set, useStore } from "../store/store";
import { Chev, LinkBtn, useMobile } from "./Primitives";
import { KindIcon } from "./Icon";
import { ProposalPreview } from "./ProposalPreview";
import { ScriptText } from "./ScriptText";
import { ProgressBars, TaskMark } from "./TaskMarks";

const INLINE = ["check", "decision", "proposal", "later"];
const inlineOk = (t: Item) => INLINE.includes(t.kind) && (t.text || "").length <= 34;

function Choices({ item, onPick }: { item: Item; onPick: (i: number) => void }) {
  const ch = rowChoices(item);
  const lk = letterKeys(ch.map((c) => c.label));
  return (
    <>
      {ch.map((c, i) => (
        <button key={c.label} type="button" className="btn sm" data-act="pick" data-i={i} data-k={lk[i]} onClick={() => onPick(i)}>
          {c.label}
        </button>
      ))}
    </>
  );
}

export function ItemRow({ item, now, task }: { item: Item; now: number; task?: { line: TaskLine; active: boolean } }) {
  const picks = useStore((s) => s.picks);
  const openId = useStore((s) => s.openItemId);
  const newId = useStore((s) => s.newItemId);
  const railCur = useStore((s) => s.railCur);
  const noteOpen = useStore((s) => s.noteOpenId === item.id);
  const failNote = useStore((s) => s.itemNote[item.id]);
  const runNote = failNote || item.run_note;
  const noteRef = useRef<HTMLInputElement>(null);
  const mobile = useMobile();

  const since = minutesSince(item.created, now);
  if (item.closed) return <ClosedRow item={item} />;

  const pick = picks[item.id];
  const open = openId === item.id;
  const script = item.kind === "script";
  const label = scriptLabel(item);
  const plain = script ? `${label.name} ${label.what}`.trim() : item.text;
  const state = task?.line.state;
  const cls = ["ri", state ?? "", item.blocking ? "blk" : "", pick ? "picked" : "", open ? "open" : "", item.id === newId ? "new" : "", railCur === item.id ? "kb" : ""]
    .filter(Boolean)
    .join(" ");
  const go = () => {
    openWaitItem(item);
    if (mobile) setRail(false);
  };
  const short = inlineOk(item);
  const wait = item.blocking && !pick;
  const there = answeredThereOnly(item) && !pick;
  const target = kindTarget(item);
  const commit = (i: number) => pickItem(item, i, noteRef.current?.value.trim() ?? "");
  const toggleNote = () => {
    set((s) => ({ noteOpenId: s.noteOpenId === item.id ? null : item.id }));
    setTimeout(() => noteRef.current?.focus(), 0);
  };
  const note = noteOpen ? <input ref={noteRef} className="dnote" placeholder="Note" aria-label="Note" /> : null;

  return (
    <li className={cls} data-id={item.id} data-state={state} data-active={state === "run" ? String(task!.active) : undefined} title={task && progressTitle(task.line)}>
      <div className="rr" data-act={wait || there ? "go" : "exp"} title={wait || there ? "Open the conversation it waits in" : undefined} onClick={(e) => {
        if ((e.target as HTMLElement).closest("button,input")) return;
        if (!wait && !there) return toggleOpenItem(item.id);
        go();
      }}>
        <span className="ki" title={task ? undefined : item.kind}>
          {task ? <TaskMark line={task.line} active={task.active} /> : <KindIcon kind={item.kind} />}
        </span>
        {pick ? (
          <>
            <span className="rtx">chosen: {pickText(pick)}</span>
            <LinkBtn onClick={() => unpick(item.id)}>Undo</LinkBtn>
          </>
        ) : (
          <>
            <span className="rtx" title={plain}>
              {script ? (
                <>
                  <b>{label.name}</b> {label.what}
                </>
              ) : (
                item.text
              )}
            </span>
            {target && (
              <span className="tag" data-kind-target={target.name} title={`Accept makes the topic ${target.name} a${target.kind === "area" ? "n" : ""} ${target.kind}`}>
                {target.name} {"\u2192"} {target.kind}
              </span>
            )}
            {item.wait && <span className={item.wait.due ? "tag act" : "tag"} data-wait>{item.wait.text}</span>}
            {item.topic_closed && <span className="tag">topic closed</span>}
            {open && item.source && (
              <span className="tag from" title={`${item.source.file}:${item.source.line}`}>
                from {sourceLabel(item.source.file)}
              </span>
            )}
            {open && !item.run && !item.topic_closed && short && !item.laposte && (
              <span className="ra">
                {item.kind !== "later" && <LinkBtn onClick={toggleNote}>note</LinkBtn>}
                <Choices item={item} onPick={commit} />
                {item.kind === "later" && <LinkBtn data-act="dismiss" onClick={() => dismissItem(item.id)}>Dismiss</LinkBtn>}
              </span>
            )}
            {task && (open || state === "run") && <ProgressBars line={task.line} />}
            {task?.line.note && open && <span className="tknote">{task.line.note}</span>}
            <span className={`age${since >= 1440 ? " old" : ""}`} title={`waiting ${ageStr(since)}`}>
              {ageStr(since)}
            </span>
            {item.topic_closed ? (
              <LinkBtn onClick={() => dismissItem(item.id)}>Dismiss</LinkBtn>
            ) : there ? (
              <LinkBtn data-act="openconv" onClick={go}>
                Open
              </LinkBtn>
            ) : wait && !item.laposte ? (
              <button type="button" className="chevb" data-act="exp" aria-label={open ? "Fold" : "Answer here"} title={open ? "Fold" : "Answer here"} aria-expanded={open} onClick={() => toggleOpenItem(item.id)}>
                <Chev open={open} />
              </button>
            ) : (
              <Chev open={open} />
            )}
          </>
        )}
      </div>
      {item.run && <pre className="out"><span>{item.run.lines.slice(-4).join("\n") || "starting..."}</span></pre>}
      {runNote && <div className="fst rx">{runNote}</div>}
      {item.kind === "proposal" && open && !pick && !item.run && !item.topic_closed && <ProposalPreview item={item} />}
      {!item.run && open && !pick && !item.topic_closed && !item.laposte && (
        <Controls item={item} short={short} note={note} toggleNote={toggleNote} commit={commit} />
      )}
    </li>
  );
}

function Controls({ item, short, note, toggleNote, commit }: { item: Item; short: boolean; note: React.ReactNode; toggleNote: () => void; commit: (i: number) => void }) {
  const view = useStore((s) => s.viewScriptId === item.id);
  if (item.kind === "script") {
    return (
      <div className="rx">
        {view && <ScriptText item={item} />}
        <div className="acts">
          <LinkBtn onClick={() => set((s) => ({ viewScriptId: s.viewScriptId === item.id ? null : item.id }))}>view script</LinkBtn>
          <LinkBtn data-act="dismiss" onClick={() => dismissItem(item.id)}>Not now</LinkBtn>
          <button type="button" className="btn sm" data-act="run" data-k="r" onClick={() => void runScript(item)}>
            {item.sudo ? "Run, asks your password" : "Run"}
          </button>
        </div>
      </div>
    );
  }
  if (short) return <>{note}</>;
  if (INLINE.includes(item.kind)) {
    return (
      <div className="rx">
        <div className="acts end">
          {item.kind !== "later" && <LinkBtn onClick={toggleNote}>note</LinkBtn>}
          <Choices item={item} onPick={commit} />
          {item.kind === "later" && <LinkBtn data-act="dismiss" onClick={() => dismissItem(item.id)}>Dismiss</LinkBtn>}
        </div>
        {note}
      </div>
    );
  }
  return (
    <div className="rx">
      {item.kind === "permission" && <pre className="cmd">{item.cmd}</pre>}
      <div className="acts">
        <Choices item={item} onPick={commit} />
        <LinkBtn onClick={toggleNote}>note</LinkBtn>
      </div>
      {note}
    </div>
  );
}

function FailedScript({ item }: { item: Item }) {
  const mobile = useMobile();
  const label = scriptLabel(item);
  const code = item.run?.exit_code;
  return (
    <li className="ri closed failed blk" data-id={item.id}>
      <div className="rr">
        <span className="ki">
          <span className="bad">{"\u2715"}</span>
        </span>
        <span className="rtx" title={`${label.name} ${label.what}`.trim()}>
          <b>{label.name}</b> {label.what}
        </span>
        <span className="tag bad">{code === null || code === undefined ? "failed" : `failed (exit ${code})`}</span>
      </div>
      <pre className="out bad">{item.closed!.log.slice(-4).join("\n")}</pre>
      <div className="acts">
        <RunAgain id={item.id} sudo={!!item.sudo} />
        <LinkBtn
          data-act="openconv"
          onClick={() => {
            void openThread(item.thread_id);
            if (mobile) setRail(false);
          }}
        >
          Open conversation
        </LinkBtn>
        <LinkBtn data-act="remove" onClick={() => removeRow(item.id)}>
          Remove
        </LinkBtn>
      </div>
    </li>
  );
}

function ClosedRow({ item }: { item: Item }) {
  const f = item.closed!;
  if (f.fail && item.kind === "script") return <FailedScript item={item} />;
  return (
    <li className={`ri closed${f.fail ? " blk" : ""}`} data-id={item.id}>
      <div className="rr">
        <span className="ki">{f.fail ? <span className="bad">{"\u2715"}</span> : <span className="okc">{"\u2713"}</span>}</span>
        <span className={`rtx${f.fail ? " bad" : ""}`}>{f.line}</span>
        <span className="age">{f.fail ? "" : "sent"}</span>
      </div>
      {f.fail && <pre className="out bad">{f.log.slice(-3).join("\n")}</pre>}
    </li>
  );
}
