import { useState } from "react";
import type { PoolFamily, UsageAccount, UsageView } from "../api/types";
import type { AccountMark } from "../logic/accounts";
import { scale } from "../logic/format";
import { type TipRow, familyFor, pct, poolTipRows } from "../logic/pool";
import { IconArrowRight } from "./Icon";

const cls = (p: number) => (scale(p) === "good" ? "" : ` ${scale(p)}`);

export function barRows(a: UsageAccount) {
  const top = a.rows.filter((r) => r.l === "5h" || r.l === "7d");
  return top.length ? top : a.rows.slice(0, 2);
}

export function accountTipRows(list: UsageAccount[]): TipRow[] {
  return list.flatMap((a) =>
    a.rows.map((r) => ({
      key: a.name + r.l,
      b: `${list.length > 1 ? `${a.name} ` : ""}${r.l === "month" ? "billing month" : r.l}`,
      em: `${r.p}% ${r.l === "month" ? "of plan used" : "used"}`,
      span: r.r ? `${r.l === "month" ? "renews in" : "resets in"} ${r.r}` : "",
    })),
  );
}

export function UsageTip({ rows, x, y, note }: { rows: TipRow[]; x: number; y: number; note?: string }) {
  return (
    <div className="utip" id="utip" style={{ left: x, top: y }}>
      {note && <div className="unote" id="utipNote">{note}</div>}
      {rows.map((r) => (
        <div className="ur" key={r.key}>
          <b>{r.b}</b>
          <em>{r.em}</em>
          <span>{r.span}</span>
        </div>
      ))}
    </div>
  );
}

type Tip = { rows: TipRow[]; x: number; y: number; note?: string } | null;

function useTip() {
  const [tip, setTip] = useState<Tip>(null);
  const show = (el: HTMLElement, rows: TipRow[], note?: string) => {
    const r = el.getBoundingClientRect();
    setTip({ rows, x: Math.max(8, Math.min(r.left, window.innerWidth - 428)), y: r.bottom + 6, note });
  };
  return { tip, show, hide: () => setTip(null) };
}

function AccountsMeter({ usage, active, mark }: { usage: UsageAccount[]; active: string | null; mark?: AccountMark }) {
  const { tip, show, hide } = useTip();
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
            onPointerEnter={(e) => show(e.currentTarget, accountTipRows([a]), tip)}
            onPointerLeave={hide}
            onFocus={(e) => show(e.currentTarget, accountTipRows([a]), tip)}
            onBlur={hide}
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

const note = (f: PoolFamily) => f.why ?? undefined;

function TodayBar({ f }: { f: PoolFamily }) {
  return (
    <span className={`ub${cls(f.today_pct)}`}>
      <i style={{ width: `${Math.min(100, f.today_pct)}%` }} />
    </span>
  );
}

function PoolMeter({ family: f }: { family: PoolFamily | undefined }) {
  const { tip, show, hide } = useTip();
  return (
    <div className="umeter" id="umeter">
      {f && (
        <button
          className="ua upool"
          id="upool"
          data-family={f.name}
          data-status={f.status}
          aria-label={`Usage today ${pct(f.today_pct)} of an account, this week since Monday ${pct(f.week_pct)} of an account, pool ${f.status}${f.why ? `: ${f.why}` : ""}`}
          onPointerEnter={(e) => show(e.currentTarget, poolTipRows(f), note(f))}
          onPointerLeave={hide}
          onFocus={(e) => show(e.currentTarget, poolTipRows(f), note(f))}
          onBlur={hide}
        >
          <span className="ul">Today</span>
          <b className="uv">{pct(f.today_pct)}</b>
          <TodayBar f={f} />
          <span className="ul">Week</span>
          <b className="uv">{pct(f.week_pct)}</b>
          <i className={`pdot ${f.status}`} aria-hidden="true" />
          <span className="ul">pool</span>
        </button>
      )}
      {tip && <UsageTip {...tip} />}
    </div>
  );
}

export function UsageMeter({ usage, engine = null, provider = null, active = null, mark }: { usage: UsageView; engine?: string | null; provider?: string | null; active?: string | null; mark?: AccountMark }) {
  if (usage.model === "pool") return <PoolMeter family={familyFor(usage.families, engine, provider)} />;
  return <AccountsMeter usage={usage.model === "accounts" ? usage.accounts : []} active={active} mark={mark} />;
}

export function UsageStrip({ usage, engine = null, provider = null }: { usage: UsageView; engine?: string | null; provider?: string | null }) {
  const [tip, setTip] = useState<{ x: number; y: number } | null>(null);
  const f = usage.model === "pool" ? familyFor(usage.families, engine, provider) : undefined;
  const accounts = usage.model === "accounts" ? usage.accounts : [];
  return (
    <>
      <button
        className={`ustrip${f ? " upool" : ""}`}
        id="ustrip"
        aria-label="Usage limits"
        data-status={f?.status}
        onClick={(e) => {
          const r = e.currentTarget.getBoundingClientRect();
          setTip({ x: 8, y: r.bottom + 6 });
          setTimeout(() => setTip(null), 4000);
        }}
      >
        {f ? (
          <>
            <span className="ul">Today</span>
            <TodayBar f={f} />
            <b className="uv">{pct(f.today_pct)}</b>
            <i className={`pdot ${f.status}`} aria-hidden="true" />
          </>
        ) : (
          accounts.flatMap((a) =>
            barRows(a).map((r) => (
              <span key={a.name + r.l} className={`ub${cls(r.p)}`}>
                <i style={{ width: `${r.p}%` }} />
              </span>
            )),
          )
        )}
      </button>
      {tip && <UsageTip rows={f ? poolTipRows(f) : accountTipRows(accounts)} note={f ? note(f) : undefined} {...tip} />}
    </>
  );
}
