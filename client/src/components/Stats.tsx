import { type ReactNode, useEffect, useRef, useState } from "react";
import type { PoolFamily, PoolModelCost, PoolStats, StatsAccount } from "../api/types";
import { scaleVar } from "../logic/format";
import { type DaySlice, capText, daySlices, eurHt, familyLabel, familyModels, familyTopics, forecastText, last7Pct, modelColors, modelName, pct, poolLine } from "../logic/pool";
import { refreshStats } from "../store/actions";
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

function TopicRow({ name, bar, num, eur, warm }: { name: string; bar: ReactNode; num: string; eur: string; warm: string }) {
  return (
    <div className="srow">
      <span className="nm">{name}</span>
      <span className="mod">{bar}</span>
      <span className="num">{num}</span>
      <span className="eur">{eur}</span>
      <span className="eur wm">{warm}</span>
    </div>
  );
}

function Plain({ width, color }: { width: number; color: string }) {
  return (
    <div className="split" style={{ width: `${width}%` }}>
      <i style={{ width: "100%", background: color }} />
    </div>
  );
}

function Empty({ text }: { text: string }) {
  return (
    <section className="view page" id="v-stats">
      <div className="pin">
        <div className="phead">
          <h2>Stats</h2>
        </div>
        <p className="note">{text}</p>
      </div>
    </section>
  );
}

export function Stats() {
  const view = useStore((s) => s.stats);
  if (view?.model === "pool") return <PoolPage pool={view.pool} />;
  if (view?.model === "none") return <Empty text="Usage is off: Nier has no usage source (NIER_USAGE)." />;
  return <AccountsPage stats={view?.model === "accounts" ? view.accounts : []} />;
}

function AccountsPage({ stats }: { stats: StatsAccount[] }) {
  const [key, setKey] = useState<string | null>(null);
  const a = stats.find((x) => x.key === key) ?? stats[0];
  if (!a) return <Empty text="No usage data yet." />;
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
            <TopicRow key={t.name} name={t.name} bar={<ModelSplit models={t.models} width={(t.points / max) * 100} />} num={t.points.toFixed(1)} eur={m.eur(t.points)} warm={m.eur(t.warm_points)} />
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

const SHADES = [100, 62, 80, 45];
const PENDING_TRIES = 20;

function ModelBar({ models, width, colors }: { models: PoolModelCost[]; width: number; colors: Record<string, string> }) {
  const total = models.reduce((s, m) => s + m.eur, 0);
  const label = models.map((m) => `${modelName(m.model)} ${pct(m.account_pct)}, ${m.eur.toFixed(2)} €`).join("; ");
  return (
    <div className="split" style={{ width: `${width}%` }} role="img" aria-label={label} title={label}>
      {models.map((m) => (
        <i key={m.model} style={{ width: `${total > 0 ? (m.eur / total) * 100 : 0}%`, background: colors[m.model] }} />
      ))}
    </div>
  );
}

function DayBar({ slices, width }: { slices: DaySlice[]; width: number }) {
  const total = slices.reduce((s, x) => s + x.pct, 0);
  return (
    <div className="split" style={{ width: `${width}%` }}>
      {slices.map((x, i) => (
        <i
          key={x.name}
          title={`${x.name} ${pct(x.pct)}, ${x.eur.toFixed(2)} €`}
          style={{ width: `${total > 0 ? (x.pct / total) * 100 : 0}%`, background: x.outside ? "color-mix(in srgb,var(--text-muted) 40%,var(--track))" : `color-mix(in srgb,var(--accent) ${SHADES[i % SHADES.length]}%,var(--track))` }}
        />
      ))}
    </div>
  );
}

export function PoolPage({ pool }: { pool: PoolStats }) {
  const [name, setName] = useState<string | null>(null);
  const tries = useRef(0);
  useEffect(() => {
    if (!pool.pending || tries.current >= PENDING_TRIES) return;
    tries.current += 1;
    const t = setTimeout(refreshStats, 1500);
    return () => clearTimeout(t);
  }, [pool]);
  const f: PoolFamily | undefined = pool.families.find((x) => x.name === name) ?? pool.families[0];
  if (!f) return <Empty text="No usage data yet." />;
  const dayMax = Math.max(1, ...f.days.map((d) => d.account_pct));
  const t = familyTopics(pool, f);
  const topMax = Math.max(0.01, ...t.rows.map((r) => r.eur));
  const labels = familyModels(t.rows);
  const colors = modelColors(labels);
  return (
    <section className="view page" id="v-stats">
      <div className="pin">
        <div className="phead">
          <h2>Stats</h2>
          {pool.families.length > 1 && (
            <div className="seg" id="famSeg" role="group" aria-label="Engine family">
              {pool.families.map((x) => (
                <button key={x.name} data-family={x.name} aria-pressed={x.name === f.name} onClick={() => setName(x.name)}>
                  {familyLabel(x.name)}
                </button>
              ))}
            </div>
          )}
        </div>
        <div id="weekCard">
          <div className="sum">
            <b>{pct(f.week_pct)}</b>
            <span>of an account used since Monday, {eurHt(f.week_eur)}. Last 7 days {pct(last7Pct(f))}. Today {pct(f.today_pct)}, {eurHt(f.today_eur)}</span>
          </div>
        </div>
        <div id="dayTable">
          <div className="srow shead">
            <span>Last 7 days</span>
            <span />
            <span className="num">%</span>
            <span className="eur">€ HT</span>
            <span className="eur wm" />
          </div>
          {f.days.map((d) => {
            const slices = daySlices(pool.day_topics, f.name, d);
            return (
              <div className="dday" key={d.ts} data-ts={d.ts}>
                <TopicRow name={dayText(d.ts)} bar={slices.length ? <DayBar slices={slices} width={(d.account_pct / dayMax) * 100} /> : <Plain width={(d.account_pct / dayMax) * 100} color={scaleVar(d.account_pct)} />} num={d.account_pct.toFixed(1)} eur={d.eur.toFixed(2)} warm="" />
                {slices.length > 0 && (
                  <div className="srow dtopics">
                    <span />
                    <p>
                      {slices.map((x) => (
                        <span key={x.name} className={x.outside ? "dout" : undefined} title={`${x.eur.toFixed(2)} € HT`}>
                          {x.name} {pct(x.pct)}
                        </span>
                      ))}
                    </p>
                  </div>
                )}
              </div>
            );
          })}
        </div>
        <div id="poolCard" className="sum month" data-status={f.status}>
          <i className={`pdot ${f.status}`} aria-hidden="true" />
          <span>
            {poolLine(f)}. {f.why ? `${f.why[0].toUpperCase()}${f.why.slice(1)}. ` : ""}
            {forecastText(f)}
            {f.caps.length ? ` Your caps: ${f.caps.map(capText).join(", ")}.` : " No cap on you."}
          </span>
        </div>
        <div className="sech">
          <h3>Topics</h3>
          {labels.length > 0 && (
            <div className="legend" id="modelLegend">
              {labels.map((l) => (
                <span key={l} style={{ "--c": colors[l] } as React.CSSProperties}>
                  {modelName(l)}
                </span>
              ))}
            </div>
          )}
        </div>
        <p className="note" id="topicNote">
          {familyLabel(f.name)}, since Monday, {t.conversations} conversations
        </p>
        <div id="topicTable">
          <div className="srow shead">
            <span>Topic</span>
            <span />
            <span className="num">%</span>
            <span className="eur">€ HT</span>
            <span className="eur wm">warm-up €</span>
          </div>
          {t.rows.map((r) => (
            <TopicRow key={r.name} name={r.name} bar={r.models ? <ModelBar models={r.models} width={(r.eur / topMax) * 100} colors={colors} /> : <Plain width={(r.eur / topMax) * 100} color="var(--accent)" />} num={r.account_pct.toFixed(1)} eur={r.eur.toFixed(2)} warm={r.warm_eur.toFixed(2)} />
          ))}
          <div className="srow outside" id="outsideNier">
            <span className="nm" title={`This week's ${familyLabel(f.name)} use that no topic holds: terminal sessions, other tools, scripts`}>
              Outside Nier
            </span>
            <span />
            <span className="num">{t.outside.pct.toFixed(1)}</span>
            <span className="eur">{t.outside.eur.toFixed(2)}</span>
            <span className="wm" />
          </div>
          <div className="srow total">
            <span className="nm">Total</span>
            <span />
            <span className="num">{f.week_pct.toFixed(1)}</span>
            <span className="eur">{f.week_eur.toFixed(2)}</span>
            <span className="eur wm">{t.warm.toFixed(2)}</span>
          </div>
        </div>
        <p className="note">From ccflare, the company pool, for the engine family of the tab. The week starts on Monday; the day table shows the last 7 days, each day split by topic. % is a share of one account's weekly limit. Topic costs are ccflare's own figures for each topic's sessions, warm-ups included; the warm-up share is an estimate. The model bars fill in once ccflare has answered for each model.</p>
      </div>
    </section>
  );
}
