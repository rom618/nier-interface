import type { PoolCap, PoolDayTopic, PoolFamily, PoolStats, PoolTopicRow } from "../api/types";

export const FAMILY_OF_ENGINE: Record<string, string> = { "claude-code": "claude", codex: "codex", agy: "antigravity" };

export const FAMILY_OF_PROVIDER: Record<string, string> = { "ccflare-claude-code": "claude", "ccflare-codex": "codex" };

export function familyFor(families: PoolFamily[], engine: string | null | undefined, provider?: string | null): PoolFamily | undefined {
  const name = engine === "pi" ? (provider ? FAMILY_OF_PROVIDER[provider] : undefined) : engine ? FAMILY_OF_ENGINE[engine] : undefined;
  return families.find((f) => f.name === name) ?? families[0];
}

export const familyLabel = (name: string) => name.charAt(0).toUpperCase() + name.slice(1);

export const pct = (p: number) => `${p.toFixed(1)}%`;

export const eurHt = (x: number) => `${x.toFixed(2)} € HT`;

export const last7Pct = (f: PoolFamily) => f.days.reduce((s, d) => s + d.account_pct, 0);

function dayTime(ms: number): string {
  return new Date(ms).toLocaleString(undefined, { weekday: "short", hour: "2-digit", minute: "2-digit" });
}

function day(ms: number): string {
  return new Date(ms).toLocaleString(undefined, { weekday: "short", day: "numeric", month: "short" });
}

export function poolLine(f: PoolFamily): string {
  const lasts = f.forecast?.dry_at ? `runs dry around ${dayTime(f.forecast.dry_at)}` : "lasts until reset";
  return `${f.serving} of ${f.total} accounts serving · ${lasts}`;
}

export function capText(c: PoolCap): string {
  return `${c.name ? `${c.name} ` : ""}${pct(c.used_pct)} used${c.resets_at ? `, resets ${day(c.resets_at)}` : ""}`;
}

export function capsLine(f: PoolFamily): string {
  return f.caps.length ? f.caps.map(capText).join(" · ") : "none";
}

export interface TipRow {
  key: string;
  b: string;
  em: string;
  span: string;
}

export function poolTipRows(f: PoolFamily): TipRow[] {
  return [
    { key: "today", b: "Today", em: `${pct(f.today_pct)} of an account · ${eurHt(f.today_eur)}`, span: "" },
    { key: "week", b: "This week (since Monday)", em: `${pct(f.week_pct)} of an account · ${eurHt(f.week_eur)}`, span: "" },
    { key: "last7", b: "Last 7 days", em: pct(last7Pct(f)), span: "" },
    { key: "pool", b: "Pool", em: poolLine(f), span: "" },
    { key: "caps", b: "Your caps", em: capsLine(f), span: "" },
  ];
}

export function forecastText(f: PoolFamily): string {
  const fc = f.forecast;
  if (!fc) return "No forecast for this pool.";
  const left = `About ${fc.left_accounts.toFixed(1)} accounts of this week are left`;
  const dry = fc.dry_at ? `, the pool runs dry around ${dayTime(fc.dry_at)}${fc.shortfall_pct ? `, ${pct(fc.shortfall_pct)} of an account short` : ""}` : ", enough until the reset";
  const banked = fc.holds_with_banked ? " thanks to banked resets" : "";
  const next = fc.next_week_needed !== null && fc.next_week_have !== null ? ` Next week needs ${fc.next_week_needed.toFixed(1)} accounts, ${fc.next_week_have.toFixed(1)} are planned.` : "";
  return `${left}${dry}${banked}.${next}`;
}

export interface FamilyTopics {
  rows: PoolTopicRow[];
  outside: { pct: number; eur: number };
  warm: number;
  conversations: number;
}

export function familyTopics(pool: PoolStats, f: PoolFamily): FamilyTopics {
  const rows = pool.topics.filter((t) => t.family === f.name).sort((a, b) => b.eur - a.eur);
  const sum = (k: "account_pct" | "eur" | "warm_eur" | "conversations") => rows.reduce((s, t) => s + t[k], 0);
  return {
    rows,
    outside: { pct: Math.max(0, f.week_pct - sum("account_pct")), eur: Math.max(0, f.week_eur - sum("eur")) },
    warm: sum("warm_eur"),
    conversations: sum("conversations"),
  };
}

export interface DaySlice {
  name: string;
  pct: number;
  eur: number;
  outside: boolean;
}

export function daySlices(dayTopics: PoolDayTopic[], family: string, day: { ts: number; account_pct: number; eur: number }): DaySlice[] {
  const topics = dayTopics.filter((d) => d.family === family && d.ts === day.ts).sort((a, b) => b.account_pct - a.account_pct || b.eur - a.eur);
  const slices: DaySlice[] = topics.map((d) => ({ name: d.name, pct: d.account_pct, eur: d.eur, outside: false }));
  const pctIn = topics.reduce((s, d) => s + d.account_pct, 0);
  const eurIn = topics.reduce((s, d) => s + d.eur, 0);
  const rest = { pct: Math.max(0, day.account_pct - pctIn), eur: Math.max(0, day.eur - eurIn) };
  if (rest.pct >= 0.05 || rest.eur >= 0.005) slices.push({ name: "Outside Nier", ...rest, outside: true });
  return slices;
}

const TIER_COLORS: Record<string, string> = { opus: "var(--m-opus)", sonnet: "var(--m-sonnet)", haiku: "var(--m-haiku)" };
const OTHER_COLORS = ["var(--code-title)", "var(--code-keyword)", "var(--code-string)", "var(--attn)"];

export function modelColors(labels: string[]): Record<string, string> {
  const others = labels.filter((l) => !TIER_COLORS[l]);
  return Object.fromEntries(labels.map((l) => [l, TIER_COLORS[l] ?? OTHER_COLORS[others.indexOf(l) % OTHER_COLORS.length]]));
}

export const modelName = (label: string) => (TIER_COLORS[label] ? familyLabel(label) : label);

export function familyModels(rows: PoolTopicRow[]): string[] {
  const seen: string[] = [];
  for (const r of rows) for (const m of r.models ?? []) if (!seen.includes(m.model)) seen.push(m.model);
  const rank = (l: string) => (l in TIER_COLORS ? Object.keys(TIER_COLORS).indexOf(l) : 3);
  return seen.sort((a, b) => rank(a) - rank(b) || a.localeCompare(b));
}
