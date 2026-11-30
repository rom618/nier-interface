import { type ReactNode, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import type { Activity, ConversationEvent } from "../api/types";
import { type Block, type ToolLine, groupEvents } from "../logic/events";
import { fmt, tok } from "../logic/format";
import { interrupt, undoFlow } from "../store/actions";
import { useStore } from "../store/store";
import { Btn, LinkBtn } from "./Primitives";

function ToolRow({ line, open, onToggle, detail }: { line: ToolLine; open: boolean; onToggle: () => void; detail: boolean }) {
  const r = line.result;
  const shown = open || detail;
  return (
    <li className={shown ? "open" : ""}>
      <button className="trl" onClick={onToggle}>
        <span className="tg">{r ? r.ok ? <span className="okc">{"\u2713"}</span> : <span className="bad">{"\u2715"}</span> : <i className="spin" />}</span>
        <span className="tnm">{line.call.name}</span>
        <span className="targ">{line.call.arg}</span>
        <span className="tres">{r?.res ?? ""}</span>
      </button>
      <pre className="to">{r?.out ?? ""}</pre>
    </li>
  );
}

function ToolsBlock({ tools, detail }: { tools: ToolLine[]; detail: boolean }) {
  const [openIds, setOpen] = useState<Record<string, boolean>>({});
  const agents = tools.filter((t) => t.call.agent).length;
  const cmds = tools.length - agents;
  const label = `ran ${cmds} command${cmds === 1 ? "" : "s"}${agents ? `, ${agents} sub-agents` : ""}`;
  return (
    <details className="tools" open={detail || undefined} key={String(detail)}>
      <summary>{label}</summary>
      <ul>
        {tools.map((t) => (
          <ToolRow
            key={t.call.call_id}
            line={t}
            detail={detail}
            open={!!openIds[t.call.call_id]}
            onToggle={() => setOpen((o) => ({ ...o, [t.call.call_id]: !o[t.call.call_id] }))}
          />
        ))}
      </ul>
    </details>
  );
}

function Para({ text }: { text: string }) {
  const parts: ReactNode[] = [];
  text.split(/(`[^`]+`)/g).forEach((p, i) => {
    parts.push(p.startsWith("`") && p.endsWith("`") && p.length > 2 ? <code key={i}>{p.slice(1, -1)}</code> : p);
  });
  return <p>{parts}</p>;
}

function FlowBlock({ block, thread }: { block: Extract<Block, { type: "flow" }>; thread: number }) {
  const detail = useStore((s) => s.detail);
  const st = block.state;
  if (block.fail) {
    return (
      <div className="fl" data-fid={block.itemId}>
        <div className="fh bad">
          <span className="bad">{"\u2715"}</span> {block.line} <span className="fst">{st}</span>
        </div>
        <pre className="out bad">{block.log.slice(-3).join("\n")}</pre>
      </div>
    );
  }
  if (block.log.length) {
    return (
      <div className="fl" data-fid={block.itemId}>
        <details className="logd" open={detail || undefined} key={String(detail)}>
          <summary>
            <span className="okc">{"\u2713"}</span> {block.line} <span className="fst">{st}</span>
          </summary>
          <pre>{block.log.join("\n")}</pre>
        </details>
      </div>
    );
  }
  return (
    <div className="fl" data-fid={block.itemId}>
      <div className="fh">
        <span className="okc">{"\u2713"}</span> {block.line} <span className="fst">{st}</span>
        {st === "pending" && <LinkBtn onClick={() => void undoFlow(block.itemId, thread)}>Undo</LinkBtn>}
      </div>
    </div>
  );
}

export function ActivityBlock({ activity, now }: { activity: Activity; now: number }) {
  const detail = useStore((s) => s.detail);
  const [exp, setExp] = useState<Record<string, boolean>>({});
  const elapsed = (now - activity.started) / 1000;
  return (
    <div className="act" id="act">
      <div className="ah">
        <i className="spin" />
        <span className="av">{activity.verb}...</span>
        <span className="am">
          {fmt(elapsed)}, {tok(activity.tokens)} tokens
        </span>
        <Btn small variant="ghost" data-act="interrupt" title="Esc" onClick={() => interrupt()}>
          Interrupt
        </Btn>
      </div>
      <ul className="tcl">
        {activity.tools.map((t) => {
          const open = detail || exp[t.id];
          return (
            <li key={t.id} className={open ? "open" : ""}>
              <button className="trl" onClick={() => setExp((e) => ({ ...e, [t.id]: !e[t.id] }))}>
                <span className="tg">{t.running ? <i className="spin" /> : <span className="okc">{"\u2713"}</span>}</span>
                <span className="tnm">{t.name}</span>
                <span className="targ">{t.arg}</span>
                <span className="tres">{t.background ? "in background" : t.res}</span>
              </button>
              {open && t.out.length > 0 && <pre className="tout">{t.out.join("\n")}</pre>}
            </li>
          );
        })}
      </ul>
    </div>
  );
}

export function Messages({ thread, events, activity, now }: { thread: number; events: ConversationEvent[]; activity: Activity | null; now: number }) {
  const blocks = useMemo(() => groupEvents(events, Date.now()), [events]);
  const detail = useStore((s) => s.detail);
  const ref = useRef<HTMLDivElement>(null);
  const stick = useRef(true);
  const lastThread = useRef<number | null>(null);

  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    if (lastThread.current !== thread && events.length) {
      el.scrollTop = el.scrollHeight;
      lastThread.current = thread;
      stick.current = true;
      return;
    }
    if (stick.current || el.scrollHeight - el.scrollTop - el.clientHeight < 140) el.scrollTop = el.scrollHeight;
  });

  useEffect(() => {
    const el = ref.current;
    if (!el) return;
    const on = () => {
      stick.current = el.scrollHeight - el.scrollTop - el.clientHeight < 140;
    };
    el.addEventListener("scroll", on);
    return () => el.removeEventListener("scroll", on);
  }, []);

  return (
    <div className="thread" id="thread" ref={ref}>
      <div className={`inner${detail ? " detail" : ""}`} id="inner">
        {blocks.map((b) => {
          switch (b.type) {
            case "day":
              return (
                <div className="day" key={b.key}>
                  {b.label}
                </div>
              );
            case "user":
              return (
                <div className="msg user" key={b.key} data-seq={b.seq}>
                  <div className={`bubble${b.shell ? " sh" : ""}`}>{b.shell ? `! ${b.text}` : b.text}</div>
                  {b.queued && <div className="stamp">queued, sent when the agent finishes</div>}
                </div>
              );
            case "agent":
              return (
                <div className="msg agent" key={b.key}>
                  {b.parts.map((p, i) =>
                    p.kind === "text" ? <Para key={i} text={p.text} /> : <ToolsBlock key={i} tools={p.tools} detail={detail} />,
                  )}
                </div>
              );
            case "chip":
              return (
                <div className="chip" key={b.key}>
                  {b.text} {b.link && <a href="#">{b.link}</a>}
                </div>
              );
            case "link":
              return (
                <a className="link" href="#" key={b.key}>
                  <svg viewBox="0 0 24 24">
                    <path d="M5 12l5 5 9-10" />
                  </svg>
                  <div>
                    {b.title}
                    <br />
                    <span>{b.sub}</span>
                  </div>
                </a>
              );
            case "system":
              return (
                <div className="sysline state" key={b.key}>
                  {b.text}
                </div>
              );
            case "flow":
              return <FlowBlock key={b.key} block={b} thread={thread} />;
          }
        })}
        {activity?.running && <ActivityBlock activity={activity} now={now} />}
      </div>
    </div>
  );
}
