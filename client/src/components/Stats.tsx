import { useCallback, useEffect, useState } from "react";
import { listAgentWrites, listApplied } from "../api/client";
import type { StatsAccount, WriteRow } from "../api/types";
import { scaleVar } from "../logic/format";
import { undoneIds, whenLabel, writeFailed, writeUndoId } from "../logic/sort";
import { refresh } from "../store/actions";
import { useStore } from "../store/store";
import { UndoControl } from "./Undo";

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

export function AgentWrites() {
  const [rows, setRows] = useState<WriteRow[] | null>(null);
  const [undone, setUndone] = useState<Set<number>>(new Set());
  const [error, setError] = useState("");
  const load = useCallback(() => {
    Promise.all([listAgentWrites(), listApplied(500).catch(() => [])])
      .then(([w, a]) => {
        setRows(w);
        setUndone(undoneIds(a));
      })
      .catch((e: unknown) => setError(e instanceof Error ? e.message : String(e)));
  }, []);
  useEffect(load, [load]);
  const now = Date.now();
  return (
    <div id="agentWrites">
      <div className="sech">
        <h3>Agent writes</h3>
      </div>
      {error && <p className="note bad">{error}</p>}
      {rows && !rows.length && <p className="note">No agent has changed anything.</p>}
      {rows?.map((w) => {
        const undo = writeUndoId(w, undone);
        return (
          <div className="sortr agw" key={w.id} data-write={w.id}>
            <div className="sl1">
              <span className="age">{whenLabel(w.ts, now)}</span>
              <span className="tag">{w.key_name}</span>
              <span className="tag">{w.route}</span>
              {writeFailed(w) && <span className="tag bad">{w.status}</span>}
            </div>
            <div className="why">{w.summary}</div>
            {undo !== null && (
              <UndoControl
                id={undo}
                onDone={() => {
                  load();
                  void refresh();
                }}
              />
            )}
          </div>
        );
      })}
    </div>
  );
}

export function Stats() {
  const stats = useStore((s) => s.stats);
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
          <AgentWrites />
        </div>
      </section>
    );
  }
  const m = statsMath(a);
  const c = scaleVar(a.counter);
  const outsideC = `color-mix(in srgb,${c} 45%,var(--track))`;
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
            <b>{a.counter}%</b>
            <span>of this week, Anthropic counter</span>
          </div>
          <div className="track" role="img" aria-label={`Nier ${m.nierPts.toFixed(1)} points, outside Nier ${a.outside.toFixed(1)} points`}>
            <i style={{ width: `${m.nierPts}%`, background: c }} />
            <i style={{ width: `${a.outside}%`, background: outsideC }} />
          </div>
          <div className="legend">
            <span style={{ "--c": c } as React.CSSProperties}>
              Nier {m.nierPts.toFixed(1)} pts, {m.eur(m.nierPts)} EUR
            </span>
            <span style={{ "--c": outsideC } as React.CSSProperties}>
              Outside Nier {a.outside.toFixed(1)} pts, {m.eur(a.outside)} EUR
            </span>
          </div>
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
                <div className="split" style={{ width: `${(t.points / max) * 100}%` }} role="img" aria-label={`Opus ${t.models[0]}%, Sonnet ${t.models[1]}%, Haiku ${t.models[2]}%`}>
                  <i style={{ width: `${t.models[0]}%`, background: "var(--m-opus)" }} />
                  <i style={{ width: `${t.models[1]}%`, background: "var(--m-sonnet)" }} />
                  <i style={{ width: `${t.models[2]}%`, background: "var(--m-haiku)" }} />
                </div>
              </span>
              <span className="num">{t.points.toFixed(1)}</span>
              <span className="eur">{m.eur(t.points)}</span>
              <span className="eur wm">{m.eur(t.warm_points)}</span>
            </div>
          ))}
          <div className="srow outside">
            <span className="nm">Outside Nier</span>
            <span />
            <span className="num">{a.outside.toFixed(1)}</span>
            <span className="eur">{m.eur(a.outside)}</span>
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
        <p className="note">1 point = 1% of an account's weekly limit. Per-topic points are estimates.</p>
        <AgentWrites />
      </div>
    </section>
  );
}
