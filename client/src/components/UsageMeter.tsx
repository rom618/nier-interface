import { useState } from "react";
import type { UsageAccount } from "../api/types";
import type { AccountMark } from "../logic/accounts";
import { scale } from "../logic/format";
import { IconArrowRight } from "./Icon";

const cls = (p: number) => (scale(p) === "good" ? "" : ` ${scale(p)}`);

export function barRows(a: UsageAccount) {
  const top = a.rows.filter((r) => r.l === "5h" || r.l === "7d");
  return top.length ? top : a.rows.slice(0, 2);
}

export function UsageTip({ list, x, y, note }: { list: UsageAccount[]; x: number; y: number; note?: string }) {
  return (
    <div className="utip" id="utip" style={{ left: x, top: y }}>
      {note && <div className="unote" id="utipNote">{note}</div>}
      {list.map((a) =>
        a.rows.map((r) => (
          <div className="ur" key={a.name + r.l}>
            <b>
              {list.length > 1 ? `${a.name} ` : ""}{r.l === "month" ? "billing month" : r.l}
            </b>
            <em>
              {r.p}% {r.l === "month" ? "of plan used" : "used"}
            </em>
            <span>{r.r ? `${r.l === "month" ? "renews in" : "resets in"} ${r.r}` : ""}</span>
          </div>
        )),
      )}
    </div>
  );
}

export function UsageMeter({ usage, active = null, mark }: { usage: UsageAccount[]; active?: string | null; mark?: AccountMark }) {
  const [tip, setTip] = useState<{
    list: UsageAccount[];
    x: number;
    y: number;
    note?: string;
  } | null>(null);
  const show = (el: HTMLElement, list: UsageAccount[], note?: string) => {
    const r = el.getBoundingClientRect();
    setTip({
      list,
      x: Math.max(8, Math.min(r.left, window.innerWidth - 428)),
      y: r.bottom + 6,
      note,
    });
  };
  return (
    <div className="umeter" id="umeter">
      {usage.map((a) => {
        const warm = mark?.framed === a.name;
        const nxt = mark?.next === a.name;
        const tip = [warm ? mark.frameTip : a.name === active && mark ? "cache cold" : "", nxt ? mark.nextTip : ""].filter(Boolean).join(". ") || undefined;
        return (
          <button
            key={a.name}
            className={`ua${a.name === active ? " on" : ""}${warm ? " warm" : ""}${nxt ? " nxt" : ""}`}
            aria-label={`${a.name} usage${a.name === active ? ", serving this conversation" : ""}${tip ? `, ${tip}` : ""}`}
            aria-current={a.name === active ? "true" : undefined}
            data-active={a.name === active ? "true" : "false"}
            data-warm={warm ? "true" : "false"}
            data-next={nxt ? "true" : "false"}
            onPointerEnter={(e) => show(e.currentTarget, [a], tip)}
            onPointerLeave={() => setTip(null)}
            onFocus={(e) => show(e.currentTarget, [a], tip)}
            onBlur={() => setTip(null)}
          >
            <i className="adot" aria-hidden="true" />
            {nxt && (
              <span className="anx" aria-hidden="true">
                <IconArrowRight />
              </span>
            )}
            {a.name}
            <span className="ubars">
              {barRows(a).map((r) => (
                <span className="ubr" key={r.l}>
                  <span className={`ub${cls(r.p)}`}>
                    <i style={{ width: `${r.p}%` }} />
                  </span>
                  <span className="up">{r.p}%</span>
                </span>
              ))}
            </span>
          </button>
        );
      })}
      {tip && <UsageTip {...tip} />}
    </div>
  );
}

export function UsageStrip({ usage }: { usage: UsageAccount[] }) {
  const [tip, setTip] = useState<{ x: number; y: number } | null>(null);
  return (
    <>
      <button
        className="ustrip"
        id="ustrip"
        aria-label="Usage limits"
        onClick={(e) => {
          const r = e.currentTarget.getBoundingClientRect();
          setTip({ x: 8, y: r.bottom + 6 });
          setTimeout(() => setTip(null), 4000);
        }}
      >
        {usage.flatMap((a) =>
          barRows(a).map((r) => (
            <span key={a.name + r.l} className={`ub${cls(r.p)}`}>
              <i style={{ width: `${r.p}%` }} />
            </span>
          )),
        )}
      </button>
      {tip && <UsageTip list={usage} {...tip} />}
    </>
  );
}
