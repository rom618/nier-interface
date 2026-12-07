import { useState } from "react";
import type { StatsAccount } from "../api/types";
import { scaleVar } from "../logic/format";
import { useStore } from "../store/store";

export function statsMath(a: StatsAccount) {
  const rate = a.price_eur / ((100 * a.days) / 7);
  const eur = (p: number) => (p * rate).toFixed(2);
  const nierPts = a.topics.reduce((s, t) => s + t.points, 0);
  const warm = a.topics.reduce((s, t) => s + t.warm_points, 0);
  const capacity = (100 * a.days) / 7;
  const used = capacity + a.bonus - a.unused;
  const net = (a.bonus - a.unused) * rate;
  return { rate, eur, nierPts, warm, capacity, used, net };
}

export function modelShares(models: number[]): number[] {
  const sum = models.reduce((s, m) => s + m, 0);
  return models.map((m) => (sum > 0 ? Math.round((m / sum) * 100) : 0));
}

function resetText(ms: number): string {
  return new Date(ms).toLocaleString(undefined, { weekday: "short", hour: "2-digit", minute: "2-digit" });
}

function dayText(ms: number): string {
  return new Date(ms).toLocaleString(undefined, { weekday: "short", day: "numeric", month: "short" });
}

function ModelSplit({ models, width }: { models: number[]; width: number }) {
  const [o, so, h] = modelShares(models);
  return (
    <div className="split" style={{ width: `${width}%` }} role="img" aria-label={`Opus ${o}%, Sonnet ${so}%, Haiku ${h}%`}>
      <i style={{ width: `${o}%`, background: "var(--m-opus)" }} />
      <i style={{ width: `${so}%`, background: "var(--m-sonnet)" }} />
      <i style={{ width: `${h}%`, background: "var(--m-haiku)" }} />
    </div>
  );
}

export function Stats() {
  const view = useStore((s) => s.stats);
  const stats = view?.model === "accounts" ? view.accounts : [];
  const [key, setKey] = useState<string | null>(null);
  const a = stats.find((x) => x.key === key) ?? stats[0];
  if (!a) {
    return (
      <section className="view page" id="v-stats">
        <div className="pin">
          <div className="phead">
            <h2>Stats</h2>
          </div>
          <p className="note">No usage data yet.</p>
          </div>
      </section>
    );
  }
  const m = statsMath(a);
  const c = scaleVar(a.counter);
  const outsideC = `color-mix(in srgb,${c} 45%,var(--track))`;
  const otherC = `color-mix(in srgb,${c} 20%,var(--track))`;
  const cc = Math.max(0, a.outside - a.outside_other);
  const max = a.topics.length ? a.topics[0].points : 1;

  return (
    <section className="view page" id="v-stats">
      <div className="pin">
        <div className="phead">
          <h2>Stats</h2>
          <div className="seg" id="acctSeg" role="group" aria-label="Account">
            {stats.map((x) => (
              <button key={x.key} data-acct={x.key} aria-pressed={x.key === a.key} onClick={() => setKey(x.key)}>
                {x.label}
              </button>
            ))}
          </div>
        </div>
        <div id="weekCard">
          <div className="sum">
            <b>{Math.round(a.counter)}%</b>
            <span>of this week's limit used{a.week_reset_ms > 0 && `, resets ${resetText(a.week_reset_ms)}`}</span>
          </div>
          <div className="track" role="img" aria-label={`Nier ${m.nierPts.toFixed(1)} points, other agent sessions ${cc.toFixed(1)} points, not Claude Code ${a.outside_other.toFixed(1)} points`}>
            <i style={{ width: `${m.nierPts}%`, background: c }} />
            <i style={{ width: `${cc}%`, background: outsideC }} />
            <i style={{ width: `${a.outside_other}%`, background: otherC }} />
          </div>
          <div className="legend">
            <span style={{ "--c": c } as React.CSSProperties}>
              Nier {m.nierPts.toFixed(1)} pts, {m.eur(m.nierPts)} EUR
            </span>
            <span style={{ "--c": outsideC } as React.CSSProperties}>
              Claude Code outside Nier {cc.toFixed(1)} pts, {m.eur(cc)} EUR
            </span>
            <span style={{ "--c": otherC } as React.CSSProperties}>
              Not Claude Code {a.outside_other.toFixed(1)} pts, {m.eur(a.outside_other)} EUR
            </span>
          </div>
        </div>
        <div id="monthCard" className="sum month">
          <b>{Math.round((a.month_used / m.capacity) * 100)}%</b>
          <span>
            of this billing month's plan used ({a.month_used.toFixed(0)} of {m.capacity.toFixed(0)} pts){a.month_end_ms > 0 && `, renews ${dayText(a.month_end_ms)}`}
            {a.bonus > 0 && `. Early weekly resets added ${a.bonus.toFixed(0)} free pts, so it can pass 100%`}
          </span>
        </div>
        <div className="sech">
          <h3>Topics</h3>
          <div className="legend">
            <span style={{ "--c": "var(--m-opus)" } as React.CSSProperties}>Opus</span>
            <span style={{ "--c": "var(--m-sonnet)" } as React.CSSProperties}>Sonnet</span>
            <span style={{ "--c": "var(--m-haiku)" } as React.CSSProperties}>Haiku</span>
          </div>
        </div>
        <div id="topicTable">
          <div className="srow shead">
            <span>Topic</span>
            <span />
            <span className="num">pts</span>
            <span className="eur">EUR</span>
            <span className="eur wm">warm-up EUR</span>
          </div>
          {a.topics.map((t) => (
            <div className="srow" key={t.name}>
              <span className="nm">{t.name}</span>
              <span className="mod">
                <ModelSplit models={t.models} width={(t.points / max) * 100} />
              </span>
              <span className="num">{t.points.toFixed(1)}</span>
              <span className="eur">{m.eur(t.points)}</span>
              <span className="eur wm">{m.eur(t.warm_points)}</span>
            </div>
          ))}
          <div className="srow outside" id="outsideCc">
            <span className="nm" title="Claude Code and other agents through aether that no topic holds: terminal sessions, pi, scripts">Claude Code outside Nier</span>
            <span />
            <span className="num">{cc.toFixed(1)}</span>
            <span className="eur">{m.eur(cc)}</span>
            <span className="wm" />
          </div>
          <div className="srow outside" id="outsideOther">
            <span className="nm" title="Use that did not pass through aether: claude.ai, the phone and desktop apps">Not Claude Code</span>
            <span />
            <span className="num">{a.outside_other.toFixed(1)}</span>
            <span className="eur">{m.eur(a.outside_other)}</span>
            <span className="wm" />
          </div>
          <div className="srow total">
            <span className="nm">Total</span>
            <span />
            <span className="num">{(m.nierPts + a.outside).toFixed(1)}</span>
            <span className="eur">{m.eur(m.nierPts + a.outside)}</span>
            <span className="eur wm">{m.eur(m.warm)}</span>
          </div>
          <p className="note">
            Warming cost {m.warm.toFixed(1)} pts, {m.eur(m.warm)} EUR. Cold rebuilds it avoided would have cost about {(m.warm * 2.4).toFixed(1)} pts, {m.eur(m.warm * 2.4)} EUR.
          </p>
        </div>
        <details className="ledger" id="ledgerBox">
          <summary>Month ledger</summary>
          <div id="ledger">
            <div className="lh">
              {a.month_label}, {a.label}
            </div>
            <dl>
              <dt>Price</dt>
              <dd>{a.price_eur.toFixed(2)} EUR</dd>
              <dt>Capacity</dt>
              <dd>{m.capacity.toFixed(2)} pts</dd>
              <dt>Rate</dt>
              <dd>{m.rate.toFixed(4)} EUR/pt</dd>
              <dt>Used</dt>
              <dd>
                {m.used.toFixed(2)} pts, {(m.used * m.rate).toFixed(2)} EUR
              </dd>
              <dt>Points used so far</dt>
              <dd>{a.month_used.toFixed(1)} pts</dd>
              <dt>Bonus from free resets</dt>
              <dd>+{a.bonus.toFixed(2)} pts</dd>
              <dt>Unused at reset</dt>
              <dd>-{a.unused.toFixed(2)} pts</dd>
              <dt>Net</dt>
              <dd className={`net ${m.net >= 0 ? "pos" : "neg"}`}>
                <b>
                  {m.net >= 0 ? "+" : "-"}
                  {Math.abs(m.net).toFixed(2)} EUR
                </b>
              </dd>
            </dl>
          </div>
        </details>
        <p className="note">This week only (since the last reset). 1 point = 1% of an account's weekly limit. Per-topic points are estimates. The month ledger counts the billing month.</p>
      </div>
    </section>
  );
}
