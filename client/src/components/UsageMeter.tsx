import { useState } from "react";
import type { UsageAccount } from "../api/types";
import { scale } from "../logic/format";
import { AccountMark } from "./AccountMark";

const cls = (p: number) => (scale(p) === "good" ? "" : ` ${scale(p)}`);

export function barRows(a: UsageAccount) {
  const top = a.rows.filter((r) => r.l === "5h" || r.l === "7d");
  return top.length ? top : a.rows.slice(0, 2);
}

export function UsageTip({ list, x, y }: { list: UsageAccount[]; x: number; y: number }) {
  return (
    <div className="utip" id="utip" style={{ left: x, top: y }}>
      {list.map((a) =>
        a.rows.map((r) => (
          <div key={a.name + r.l}>
            <b>
              {a.name} {r.l}
            </b>{" "}
            {r.p}%<span>{r.r}</span>
          </div>
        )),
      )}
    </div>
  );
}

export function UsageMeter({ usage }: { usage: UsageAccount[] }) {
  const [tip, setTip] = useState<{ list: UsageAccount[]; x: number; y: number } | null>(null);
  const show = (el: HTMLElement, list: UsageAccount[]) => {
    const r = el.getBoundingClientRect();
    setTip({ list, x: Math.max(8, Math.min(r.left, window.innerWidth - 268)), y: r.bottom + 6 });
  };
  return (
    <div className="umeter" id="umeter">
      {usage.map((a) => (
        <button
          key={a.name}
          className="ua"
          aria-label={`${a.name} usage`}
          onPointerEnter={(e) => show(e.currentTarget, [a])}
          onPointerLeave={() => setTip(null)}
          onFocus={(e) => show(e.currentTarget, [a])}
          onBlur={() => setTip(null)}
        >
          <AccountMark name={a.name} />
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
      ))}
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
