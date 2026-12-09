import { useEffect, useRef, useState } from "react";
import * as api from "../api/client";
import type { ConversationEvent, HistoryEntry } from "../api/types";
import { engineLabel } from "../logic/engines";
import { groupEvents } from "../logic/events";
import { HISTORY_PAGE, entryTitle, importNotice, lastId, mergePage, msgCount, rangeLabel } from "../logic/history";
import { useStore } from "../store/store";
import { Blocks } from "./Blocks";
import { Btn, Chev } from "./Primitives";

const NONE: HistoryEntry[] = [];

function Session({ entry }: { entry: HistoryEntry }) {
  const [open, setOpen] = useState(false);
  const [events, setEvents] = useState<ConversationEvent[] | null>(null);
  const [more, setMore] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const detail = useStore((s) => s.detail);
  const engines = useStore((s) => s.engines);
  const notice = importNotice(entry, Date.now());

  const loadPage = async (after: number | undefined, have: ConversationEvent[]) => {
    setBusy(true);
    setError("");
    try {
      const page = await api.transcriptEvents(entry.transcript_id, after, HISTORY_PAGE);
      setEvents(mergePage(have, page));
      setMore(page.length > 0 && page.length >= HISTORY_PAGE);
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    }
    setBusy(false);
  };

  const jumpTo = useStore((s) => (s.jump && s.jump.transcript === entry.transcript_id ? s.jump : null));
  useEffect(() => {
    if (!jumpTo) return;
    setOpen(true);
    if (notice) return;
    let alive = true;
    void (async () => {
      setBusy(true);
      setError("");
      let have: ConversationEvent[] = [];
      try {
        for (;;) {
          const page = await api.transcriptEvents(entry.transcript_id, lastId(have), HISTORY_PAGE);
          have = mergePage(have, page);
          const full = page.length > 0 && page.length >= HISTORY_PAGE;
          if (!full || jumpTo.event === null || have.some((e) => e.id === jumpTo.event)) {
            if (alive) {
              setEvents(have);
              setMore(full);
            }
            break;
          }
        }
      } catch (e) {
        if (alive) setError(e instanceof Error ? e.message : String(e));
      }
      if (!alive) return;
      setBusy(false);
      if (jumpTo.event === null) document.querySelector(`.hs[data-transcript="${entry.transcript_id}"]`)?.scrollIntoView({ block: "center" });
    })();
    return () => {
      alive = false;
    };
  }, [jumpTo, entry.transcript_id, notice]);

  const toggle = () => {
    const next = !open;
    setOpen(next);
    if (next && events === null && !notice) void loadPage(undefined, []);
  };

  return (
    <li className={`hs${jumpTo && jumpTo.event === null ? " jumped" : ""}`} data-transcript={entry.transcript_id}>
      <button className="hrow" aria-expanded={open} onClick={toggle}>
        <span className="tag">{engineLabel(engines, entry.engine)}</span>
        <span className="hd">{rangeLabel(entry)}</span>
        <span className="ht">{entryTitle(entry)}</span>
        <span className="hm">{msgCount(entry.user_msgs)}</span>
        <Chev open={open} />
      </button>
      {open && (
        <div className="hbody" data-readonly="true">
          {notice && <div className="sysline" data-import={entry.import_state}>{notice}</div>}
          {events && <Blocks blocks={groupEvents(events, Date.now())} detail={detail} />}
          {events && !events.length && !busy && !notice && <div className="sysline">No messages in this session</div>}
          {busy && <div className="sysline">Loading</div>}
          {error && <div className="sysline bad">{error}</div>}
          {more && !busy && events && (
            <Btn small data-act="more-history" onClick={() => void loadPage(lastId(events), events)}>
              Load more
            </Btn>
          )}
        </div>
      )}
    </li>
  );
}

export function History({ thread }: { thread: number }) {
  const list = useStore((s) => s.history[thread] ?? NONE);
  const jumpTranscript = useStore((s) => (s.jump?.thread === thread ? s.jump.transcript : null));
  const ref = useRef<HTMLDetailsElement>(null);
  const jumpHere = jumpTranscript !== null && list.some((e) => e.transcript_id === jumpTranscript);
  useEffect(() => {
    if (jumpHere) ref.current?.setAttribute("open", "");
  }, [jumpHere, jumpTranscript]);
  if (!list.length) return null;
  return (
    <details className="hist" id="history" ref={ref}>
      <summary>Earlier sessions ({list.length})</summary>
      <ul>
        {list.map((e) => (
          <Session key={e.transcript_id} entry={e} />
        ))}
      </ul>
    </details>
  );
}
