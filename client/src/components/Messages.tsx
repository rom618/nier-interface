import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import type { Activity, ConversationEvent } from "../api/types";
import { groupEvents, visibleTools, waitingKeys } from "../logic/events";
import { CATCH_UP_TITLE, catchUpText } from "../logic/activity";
import { fmt, tok } from "../logic/format";
import { snapAfterWheel } from "../logic/scrollSnap";
import { PAGE, interrupt, loadOlder } from "../store/actions";
import { currentTopicId } from "../store/selectors";
import { useStore } from "../store/store";
import { Blocks } from "./Blocks";
import { History } from "./History";
import { HeldList } from "./HeldList";
import { RouteCards } from "./RouteCards";
import { LaposteCards } from "./LaposteCards";
import { Btn, useNow } from "./Primitives";
import { IconArrowDown } from "./Icon";

export function ActivitySlot({ activity }: { activity: Activity | null }) {
  return <div className="actslot">{activity?.running && <ActivityBlock activity={activity} />}</div>;
}

export function ActivityBlock({ activity }: { activity: Activity }) {
  const now = useNow(500);
  const detail = useStore((s) => s.detail);
  const [exp, setExp] = useState<Record<string, boolean>>({});
  const [list, setList] = useState(false);
  const elapsed = (now - activity.started) / 1000;
  const shown = visibleTools(activity.tools, detail);
  const hidden = activity.tools.length - shown.length;
  const cur = [...activity.tools].reverse().find((t) => t.running) ?? activity.tools[activity.tools.length - 1];
  const open = list || detail;
  const catching = catchUpText(activity);
  return (
    <div className="act" id="act">
      <i className="spin" />
      <span className="av" title={catching ? CATCH_UP_TITLE : undefined}>{catching ?? `${activity.verb}...`}</span>
      <span className="am">
        {fmt(elapsed)}
        {activity.tokens > 0 && `, ${tok(activity.tokens)} tokens`}
      </span>
      {catching ? (
        <span className="acur" />
      ) : cur ? (
        <button className="acur" id="actCur" title={`${cur.name} ${cur.arg}`} aria-expanded={open} onClick={() => setList((v) => !v)}>
          <span className="tnm">{cur.name}</span>
          <span className="targ">{cur.arg}</span>
        </button>
      ) : (
        <span className="acur" />
      )}
      {!catching && (
        <Btn small variant="ghost" data-act="interrupt" title="Esc" onClick={() => interrupt()}>
          Interrupt
        </Btn>
      )}
      {open && !catching && (
        <ul className="tcl">
          {hidden > 0 && <li className="tmore">{hidden} earlier step{hidden === 1 ? "" : "s"}</li>}
          {shown.map((t) => {
            const o = detail || exp[t.id];
            return (
              <li key={t.id} className={o ? "open" : ""}>
                <button className="trl" onClick={() => setExp((e) => ({ ...e, [t.id]: !e[t.id] }))}>
                  <span className="tg">{t.running ? <i className="spin" /> : <span className="okc">{"\u2713"}</span>}</span>
                  <span className="tnm">{t.name}</span>
                  <span className="targ">{t.arg}</span>
                  <span className="tres">{t.background ? "in background" : t.res}</span>
                </button>
                {o && t.out.length > 0 && <pre className="tout">{t.out.join("\n")}</pre>}
              </li>
            );
          })}
        </ul>
      )}
    </div>
  );
}

const savedScroll = new Map<number, number>();

export function Messages({ thread, events, activity }: { thread: number; events: ConversationEvent[]; activity: Activity | null }) {
  const blocks = useMemo(() => groupEvents(events, Date.now()), [events]);
  const waiting = useMemo(() => waitingKeys(blocks, activity?.running ? activity.queued : 0), [blocks, activity?.running, activity?.queued]);
  const detail = useStore((s) => s.detail);
  const topicId = useStore(currentTopicId);
  const ref = useRef<HTMLDivElement>(null);
  const stick = useRef(true);
  const lastTop = useRef(0);
  const lastThread = useRef<number | null>(null);
  const [away, setAway] = useState(false);
  const [olderState, setOlderState] = useState<Record<number, "loading" | "all">>({});
  const older = olderState[thread];
  const more = events.length >= PAGE && older !== "all";
  const earlier = async () => {
    const el = ref.current;
    if (!el || older === "loading") return;
    setOlderState((s) => ({ ...s, [thread]: "loading" }));
    const before = el.scrollHeight - el.scrollTop;
    const n = await loadOlder(thread);
    requestAnimationFrame(() => {
      el.scrollTop = el.scrollHeight - before;
      lastTop.current = el.scrollTop;
    });
    setOlderState((s) => {
      const next = { ...s };
      if (n >= 0 && n < PAGE) next[thread] = "all";
      else delete next[thread];
      return next;
    });
  };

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
    const on = (e: Event) => {
      const dist = el.scrollHeight - el.scrollTop - el.clientHeight;
      if (dist < 40) stick.current = true;
      else if (el.scrollTop < lastTop.current - 1 || !e.isTrusted) stick.current = false;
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
        {more && (
          <div className="older">
            <Btn small variant="ghost" data-act="older" disabled={older === "loading"} onClick={() => void earlier()}>
              {older === "loading" ? "Loading earlier messages" : "Earlier messages"}
            </Btn>
          </div>
        )}
        <Blocks blocks={blocks} detail={detail} waiting={waiting} threadId={thread} />
        <ActivitySlot activity={activity} />
        <HeldList thread={thread} />
        <RouteCards topic={topicId} />
        <LaposteCards topic={topicId} />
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
