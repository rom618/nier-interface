import { useEffect, useRef, useState } from "react";
import * as api from "../api/client";
import type { ClosedItem } from "../api/types";
import { CLOSED_DAYS, closedMatches, closerLabel } from "../logic/closed";
import { ageStr, minutesSince } from "../logic/format";
import { setModal } from "../store/actions";
import { useStore } from "../store/store";
import { Empty, LinkBtn, Modal, useNow } from "./Primitives";
import { RunAgain } from "./RunAgain";

export function ClosedList({ topic, onBack, focus }: { topic?: number; onBack: () => void; focus?: number }) {
  const [rows, setRows] = useState<ClosedItem[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [q, setQ] = useState("");
  const topics = useStore((s) => s.topics);
  const now = useNow(30000);
  const list = useRef<HTMLUListElement>(null);
  const newId = useStore((s) => s.newItemId);
  const running = useStore((s) => s.items.flatMap((i) => (i.run?.state === "running" ? [i.id] : [])).join());
  const wasRunning = useRef(running);
  useEffect(() => {
    let live = true;
    setRows(null);
    setError(null);
    api.closedItems(topic).then(
      (r) => live && setRows(r),
      (e: Error) => live && setError(e.message),
    );
    return () => {
      live = false;
    };
  }, [topic]);
  useEffect(() => {
    if (wasRunning.current === running) return;
    wasRunning.current = running;
    let live = true;
    api.closedItems(topic).then(
      (r) => live && setRows(r),
      () => undefined,
    );
    return () => {
      live = false;
    };
  }, [running, topic]);
  useEffect(() => {
    if (focus !== undefined && rows) list.current?.querySelector(`[data-id="${focus}"]`)?.scrollIntoView({ block: "center" });
  }, [focus, rows]);
  const global = topic === undefined;
  const nameOf = (id: number) => topics.find((t) => t.id === id)?.name ?? "";
  const shown = (rows ?? []).filter((r) => closedMatches(r, q, global ? nameOf(r.topic_id) : ""));
  return (
    <div className="cls" id={global ? "closedAll" : "closedTopic"}>
      <div className="clh">
        <span>Closed, last {CLOSED_DAYS} days</span>
        <LinkBtn data-act="closed-back" onClick={onBack}>
          Back
        </LinkBtn>
      </div>
      <input className="clq" type="search" placeholder="Search closed items" aria-label="Search closed items" value={q} onChange={(e) => setQ(e.target.value)} />
      {error ? (
        <Empty>{error}</Empty>
      ) : rows === null ? (
        <Empty>Loading…</Empty>
      ) : !shown.length ? (
        <Empty>{rows.length ? "Nothing matches" : `Nothing closed in the last ${CLOSED_DAYS} days`}</Empty>
      ) : (
        <ul className="rl" ref={list}>
          {shown.map((r) => (
            <li key={r.id} className={`ri closed clr${r.fail ? " blk" : ""}${r.id === focus && r.id === newId ? " new" : ""}`} data-id={r.id} data-by={r.by ?? ""} title={r.text}>
              <div className="rr">
                <span className="ki">{r.fail ? <span className="bad">{"✕"}</span> : r.state === "dismissed" ? "–" : <span className="okc">{"✓"}</span>}</span>
                <span className="rtx">{r.short}</span>
                <span className="age" title={new Date(r.at).toLocaleString()}>
                  {ageStr(minutesSince(r.at, now))}
                </span>
              </div>
              <div className="cll">
                {r.line} &middot; {closerLabel(r.by)}
                {global && nameOf(r.topic_id) ? ` · ${nameOf(r.topic_id)}` : ""}
              </div>
              {r.can_run_again && (
                <div className="acts clra">
                  <RunAgain id={r.id} sudo={r.sudo} />
                </div>
              )}
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}

export function ClosedLink({ onClick, id }: { onClick: () => void; id: string }) {
  return (
    <LinkBtn className="cllink" id={id} data-act="closed-open" title={`Items closed or dismissed in the last ${CLOSED_DAYS} days, with what closing them did`} onClick={onClick}>
      Closed
    </LinkBtn>
  );
}

export function ClosedModal() {
  const focus = useStore((s) => s.closedFocus);
  const close = () => setModal(null);
  return (
    <Modal id="closedModal" onClose={close}>
      <div className="mbox">
        <ClosedList onBack={close} focus={focus ?? undefined} />
      </div>
    </Modal>
  );
}
