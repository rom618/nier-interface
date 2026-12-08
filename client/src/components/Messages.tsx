import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import type { Activity, ConversationEvent } from "../api/types";
import { groupEvents, visibleTools, waitingKeys } from "../logic/events";
import { fmt, tok } from "../logic/format";
import { snapAfterWheel } from "../logic/scrollSnap";
import { interrupt, openAgents } from "../store/actions";
import { currentTopicId, useCaps, useCurrentAgents } from "../store/selectors";
import { useStore } from "../store/store";
import { Blocks } from "./Blocks";
import { History } from "./History";
import { HeldList } from "./HeldList";
import { RouteCards } from "./RouteCards";
import { LaposteCards } from "./LaposteCards";
import { Btn } from "./Primitives";
import { IconArrowDown } from "./Icon";
import { TaskList } from "./TaskList";

export function ActivityBlock({ activity, now }: { activity: Activity; now: number }) {
  const detail = useStore((s) => s.detail);
  const [exp, setExp] = useState<Record<string, boolean>>({});
  const elapsed = (now - activity.started) / 1000;
  const shown = visibleTools(activity.tools, detail);
  const hidden = activity.tools.length - shown.length;
  return (
    <div className="act" id="act">
      <div className="ah">
        <i className="spin" />
        <span className="av">{activity.verb}...</span>
        <span className="am">
          {fmt(elapsed)}
          {activity.tokens > 0 && `, ${tok(activity.tokens)} tokens`}
        </span>
        <Btn small variant="ghost" data-act="interrupt" title="Esc" onClick={() => interrupt()}>
          Interrupt
        </Btn>
      </div>
      <ul className="tcl">
        {hidden > 0 && <li className="tmore">{hidden} earlier step{hidden === 1 ? "" : "s"}</li>}
        {shown.map((t) => {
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

export function BackgroundLine() {
  const agents = useCurrentAgents();
  const running = agents.filter((a) => a.state === "running");
  if (!running.length) return null;
  const shells = running.filter((a) => a.kind === "shell").length;
  const label = shells === running.length ? (shells === 1 ? "1 task in background" : `${shells} tasks in background`) : running.length === 1 ? "1 running in background" : `${running.length} running in background`;
  return (
    <button className="bgline" id="bgLine" onClick={() => openAgents()}>
      <i className="spin" />
      <span className="bgl">{label}</span>
      <span className="bgd">{running.map((a) => a.desc).join(", ")}</span>
    </button>
  );
}

const savedScroll = new Map<number, number>();

export function Messages({ thread, events, activity, now }: { thread: number; events: ConversationEvent[]; activity: Activity | null; now: number }) {
  const blocks = useMemo(() => groupEvents(events, Date.now()), [events]);
  const waiting = useMemo(() => waitingKeys(blocks, activity?.running ? activity.queued : 0), [blocks, activity?.running, activity?.queued]);
  const detail = useStore((s) => s.detail);
  const caps = useCaps();
  const topicId = useStore(currentTopicId);
  const ref = useRef<HTMLDivElement>(null);
  const stick = useRef(true);
  const lastTop = useRef(0);
  const lastThread = useRef<number | null>(null);
  const [away, setAway] = useState(false);

  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    if (lastThread.current !== thread && events.length) {
      const saved = savedScroll.get(thread);
      el.scrollTop = saved ?? el.scrollHeight;
      lastThread.current = thread;
      stick.current = el.scrollHeight - el.scrollTop - el.clientHeight < 40;
      lastTop.current = el.scrollTop;
      setAway(!stick.current);
      return;
    }
    if (stick.current && el.scrollTop < lastTop.current - 1 && el.scrollHeight - el.scrollTop - el.clientHeight >= 40) stick.current = false;
    if (stick.current) el.scrollTop = el.scrollHeight;
    lastTop.current = el.scrollTop;
    setAway(!stick.current && el.scrollHeight - el.scrollTop - el.clientHeight > 200);
  });

  useEffect(() => {
    const el = ref.current;
    if (!el) return;
    const on = () => {
      const dist = el.scrollHeight - el.scrollTop - el.clientHeight;
      if (dist < 40) stick.current = true;
      else if (el.scrollTop < lastTop.current - 1) stick.current = false;
      lastTop.current = el.scrollTop;
      setAway(dist > 200);
      if (lastThread.current === null) return;
      if (stick.current) savedScroll.delete(lastThread.current);
      else savedScroll.set(lastThread.current, el.scrollTop);
    };
    const up = (e: WheelEvent) => {
      if (e.deltaY < 0 && el.scrollHeight > el.clientHeight) stick.current = false;
    };
    el.addEventListener("scroll", on);
    el.addEventListener("wheel", up, { passive: true });
    const unsnap = snapAfterWheel(el);
    return () => {
      el.removeEventListener("scroll", on);
      el.removeEventListener("wheel", up);
      unsnap();
    };
  }, []);

  return (
    <div className="thread" id="thread" ref={ref}>
      <div className={`inner${detail ? " detail" : ""}`} id="inner">
        <History thread={thread} />
        <Blocks blocks={blocks} detail={detail} waiting={waiting} threadId={thread} />
        {activity?.running && <ActivityBlock activity={activity} now={now} />}
        <BackgroundLine />
        <HeldList thread={thread} />
        <RouteCards topic={topicId} />
        <LaposteCards topic={topicId} />
        {caps.has("tasks") && <TaskList thread={thread} running={!!activity?.running} />}
      </div>
      {away && (
        <button
          className="tobottom"
          id="toBottom"
          aria-label="Jump to the latest message"
          title="Jump to the latest message"
          onClick={() => {
            const el = ref.current;
            if (!el) return;
            stick.current = true;
            el.scrollTo({ top: el.scrollHeight, behavior: "smooth" });
          }}
        >
          <IconArrowDown />
        </button>
      )}
    </div>
  );
}
